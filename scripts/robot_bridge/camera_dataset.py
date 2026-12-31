"""Convert one bounded desktop session into a local LeRobot v3 episode."""
import base64
import io
import json
import sys
from itertools import chain
from pathlib import Path

import numpy as np
from PIL import Image
import pyarrow as pa
import pyarrow.parquet as pq


def sample(frame, names):
    state = [frame["state"][name] for name in names]
    action = dict(zip(names, state))
    for key in ("x.vel", "y.vel", "theta.vel"):
        if key in action:
            action[key] = 0.0
    sent = frame["sent"]
    if sent.get("operation") == "servo":
        action[sent["joint"]] = sent["target"]
    elif sent.get("operation") == "drive":
        key, sign = {"forward": ("x.vel", 1), "backward": ("x.vel", -1),
                     "turn_left": ("theta.vel", 1), "turn_right": ("theta.vel", -1)}[sent["direction"]]
        action[key] = sign * frame["speed"]
    if action.keys() != set(names):
        raise ValueError("Missing robot feedback for recorded action")
    jpeg = base64.b64decode(frame["jpeg"], validate=True)
    with Image.open(io.BytesIO(jpeg)) as image:
        if image.size != (480, 360):
            raise ValueError("Unexpected camera dimensions")
        rgb = np.asarray(image.convert("RGB"))
    return {
        "task": "Mirror the camera operator",
        "jpeg": jpeg,
        "observation.images.operator": rgb,
        "observation.state": np.asarray(state, dtype=np.float32),
        "action": np.asarray([action[name] for name in names], dtype=np.float32),
        "elapsed_seconds": np.asarray([frame["elapsed"]], dtype=np.float32),
    }


def save(frames, root):
    frames = iter(frames)
    first_frame = next(frames, None)
    if first_frame is None:
        raise ValueError("Empty episode")
    names = sorted(first_frame["state"])
    vector = {"dtype": "float32", "shape": (len(names),), "names": names}
    camera = "observation.images.operator"
    features = {"observation.state": vector, "action": vector,
                "elapsed_seconds": {"dtype": "float32", "shape": (1,), "names": ["seconds"]},
                camera: {"dtype": "image", "shape": (360, 480, 3),
                         "names": ["height", "width", "channels"]}}
    columns = {key: [] for key in features}
    # Keep JPEG bytes intact. Accumulate channel moments one image at a time.
    minimum, maximum = np.ones(3), np.zeros(3)
    sums, squares = np.zeros(3), np.zeros(3)
    for frame in chain((first_frame,), frames):
        if not names or set(frame["state"]) != set(names):
            raise ValueError("Robot feedback changed during recording")
        row = sample(frame, names)
        pixels = row[camera][::4, ::4].reshape(-1, 3).astype(np.float64) / 255
        minimum = np.minimum(minimum, pixels.min(axis=0))
        maximum = np.maximum(maximum, pixels.max(axis=0))
        sums += pixels.mean(axis=0)
        squares += (pixels * pixels).mean(axis=0)
        columns[camera].append({"bytes": row["jpeg"], "path": None})
        for key in ("observation.state", "action", "elapsed_seconds"):
            columns[key].append(row[key])

    count = len(columns[camera])
    task = row["task"]
    mean = sums / count
    stats = {camera: {key: value.reshape(3, 1, 1).tolist() for key, value in {
        "min": minimum, "max": maximum, "mean": mean,
        "std": np.sqrt(np.maximum(0, squares / count - mean ** 2)),
    }.items()}}
    stats[camera]["count"] = [count]
    table = {camera: pa.array(columns.pop(camera), type=pa.struct([
        ("bytes", pa.binary()), ("path", pa.string())]))}
    schema = {camera: {"_type": "Image"}}
    indices = np.arange(count, dtype=np.int64)
    columns.update(index=indices, frame_index=indices, task_index=np.zeros_like(indices),
                   episode_index=np.zeros_like(indices), timestamp=indices.astype(np.float32) / 4)
    for key, values in columns.items():
        data = np.asarray(values)
        if not np.isfinite(data).all():
            raise ValueError("Non-finite recording value")
        dtype = str(data.dtype)
        scalar = data.ndim == 1 or key == "elapsed_seconds"
        features.setdefault(key, {"dtype": dtype, "shape": [1], "names": None})
        feature = {"_type": "Value", "dtype": dtype}
        if scalar:
            table[key] = pa.array(data.reshape(-1))
            schema[key] = feature
        else:
            table[key] = pa.FixedSizeListArray.from_arrays(pa.array(data.ravel()), data.shape[1])
            schema[key] = {"_type": "Sequence", "length": data.shape[1], "feature": feature}
        stats[key] = {op: np.atleast_1d(getattr(data, op)(axis=0)).tolist()
                      for op in ("mean", "std", "min", "max")}
        stats[key]["count"] = [count]

    path = "chunk-{chunk_index:03d}/file-{file_index:03d}.parquet"
    first = path.format(chunk_index=0, file_index=0)
    meta = root / "meta"
    root.mkdir(parents=True, exist_ok=False)
    (root / "data" / first).parent.mkdir(parents=True)
    (meta / "episodes" / first).parent.mkdir(parents=True)
    data = pa.table(table).replace_schema_metadata({
        "huggingface": json.dumps({"info": {"features": schema}})})
    pq.write_table(data, root / "data" / first, compression="snappy")
    # pandas.read_parquet uses this index to look up the task by its text.
    tasks = pa.table({"task_index": [0], "task": [task]}).replace_schema_metadata({
        "pandas": json.dumps({"index_columns": ["task"], "column_indexes": [], "columns": [
            {"name": key, "field_name": key, "pandas_type": kind, "numpy_type": dtype, "metadata": None}
            for key, kind, dtype in [("task_index", "int64", "int64"), ("task", "unicode", "object")]
        ]})})
    pq.write_table(tasks, meta / "tasks.parquet")
    episode = {"episode_index": 0, "tasks": [task], "length": count,
               "data/chunk_index": 0, "data/file_index": 0, "dataset_from_index": 0,
               "dataset_to_index": count, "meta/episodes/chunk_index": 0, "meta/episodes/file_index": 0}
    episode.update({f"stats/{key}/{op}": value for key, measures in stats.items()
                    for op, value in measures.items()})
    pq.write_table(pa.Table.from_pylist([episode]), meta / "episodes" / first)
    info = {"codebase_version": "v3.0", "robot_type": "sourccey", "fps": 4,
            "total_episodes": 1, "total_tasks": 1, "total_frames": count,
            "chunks_size": 1000, "data_files_size_in_mb": 100, "video_files_size_in_mb": 200,
            "splits": {"train": "0:1"}, "data_path": "data/" + path, "video_path": None,
            "features": features}
    (meta / "stats.json").write_text(json.dumps(stats, allow_nan=False), encoding="utf8")
    (meta / "info.json").write_text(json.dumps(info), encoding="utf8")


if __name__ == "__main__":
    save(map(json.loads, sys.stdin), Path(sys.argv[1]))
