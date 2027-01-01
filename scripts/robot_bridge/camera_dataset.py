"""Convert one bounded desktop session into a local LeRobot v3 episode."""
import io
import json
import sys
from tempfile import TemporaryDirectory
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
    sent = frame["sent"] or {}
    if sent.get("operation") == "servo":
        action[sent["joint"]] = sent["target"]
    elif sent.get("operation") == "drive":
        key, sign = {"forward": ("x.vel", 1), "backward": ("x.vel", -1),
                     "turn_left": ("theta.vel", 1), "turn_right": ("theta.vel", -1)}[sent["direction"]]
        action[key] = sign * frame["speed"]
    if action.keys() != set(names):
        raise ValueError("Missing robot feedback for recorded action")
    return {
        "task": "Mirror the camera operator",
        "observation.state": np.asarray(state, dtype=np.float32),
        "action": np.asarray([action[name] for name in names], dtype=np.float32),
        "elapsed_seconds": np.float32(frame["elapsed"]),
        "feedback_age_seconds": np.float32(frame["age"]),
    }


RIG = ("front_left", "front_bottom", "front_right", "wrist_left", "wrist_right")
FPS = 30
BATCH_SIZE = 64


def read_frames(stream):
    while line := stream.readline():
        frame = json.loads(line)
        sizes = frame["bytes"]
        robot = isinstance(sizes, list)
        if robot and len(sizes) != 5:
            raise ValueError("Incomplete camera set")
        images = []
        for size in sizes if robot else [sizes]:
            if not isinstance(size, int) or not 0 < size <= (1048576 if robot else 90000):
                raise ValueError("Unexpected camera frame size")
            data = stream.read(size)
            if len(data) != size:
                raise ValueError("Truncated camera frame")
            images.append(data)
        frame["jpeg"] = images if robot else images[0]
        yield frame


def save(frames, root):
    root.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=root.parent) as folder:
        temp = Path(folder) / "episode"
        write_episode(frames, temp)
        temp.rename(root)


def write_episode(frames, root):
    frames = iter(frames)
    first_frame = next(frames, None)
    if first_frame is None:
        raise ValueError("Empty episode")
    names = sorted(first_frame["state"])
    vector = {"dtype": "float32", "shape": (len(names),), "names": names}
    robot = isinstance(first_frame["jpeg"], list)
    views = RIG if robot else ("operator",)
    cameras = ["observation.images." + v for v in views]
    width, height = (320, 240) if robot else (480, 360)
    features = {"observation.state": vector, "action": vector,
                "elapsed_seconds": {"dtype": "float32", "shape": (1,), "names": ["seconds"]},
                "feedback_age_seconds": {"dtype": "float32", "shape": (1,), "names": ["seconds"]}}
    for view, camera in zip(views, cameras):
        features[camera] = {"dtype": "image", "shape": (height, width, 3),
                            "names": ["height", "width", "channels"]}
        if robot:
            features["capture_ms." + view] = {"dtype": "int64", "shape": [1], "names": None}
    skews = []
    previous = None
    path = "chunk-{chunk_index:03d}/file-{file_index:03d}.parquet"
    first = path.format(chunk_index=0, file_index=0)
    meta = root / "meta"
    root.mkdir(parents=True, exist_ok=False)
    (root / "data" / first).parent.mkdir(parents=True)
    (meta / "episodes" / first).parent.mkdir(parents=True)
    for key in ("index", "frame_index", "task_index", "episode_index", "timestamp"):
        features[key] = {"dtype": "float32" if key == "timestamp" else "int64", "shape": [1], "names": None}
    schema = {c: {"_type": "Image"} for c in cameras}
    types = {c: pa.struct([("bytes", pa.binary()), ("path", pa.string())]) for c in cameras}
    columns = {}
    for key, feature in features.items():
        if key in cameras:
            continue
        dtype = feature["dtype"]
        scalar = {"_type": "Value", "dtype": dtype}
        if key in ("action", "observation.state"):
            types[key] = pa.list_(pa.float32(), len(names))
            schema[key] = {"_type": "Sequence", "length": len(names), "feature": scalar}
        else:
            types[key] = pa.from_numpy_dtype(dtype)
            schema[key] = scalar
        columns[key] = []
    arrow_schema = pa.schema(types, metadata={"huggingface": json.dumps({"info": {"features": schema}})})
    # Keep only a row group of JPEG bytes in RAM. Numeric samples stay small
    # and retain the same episode statistics as a single-table export.
    shape = (len(cameras), 3)
    minimum, maximum = np.ones(shape), np.zeros(shape)
    sums, squares = np.zeros(shape), np.zeros(shape)
    batch = []
    with pq.ParquetWriter(root / "data" / first, arrow_schema, compression="snappy") as writer:
        for index, frame in enumerate(chain((first_frame,), frames)):
            if not names or set(frame["state"]) != set(names):
                raise ValueError("Robot feedback changed during recording")
            row = sample(frame, names)
            elapsed = row["elapsed_seconds"]
            if index and elapsed <= columns["timestamp"][-1]:
                raise ValueError("Non-monotonic camera time")
            row.update(index=index, frame_index=index, episode_index=0, task_index=0, timestamp=elapsed)
            images = frame["jpeg"] if robot else [frame["jpeg"]]
            if robot:
                stamps = frame["captured_ms"]
                if (len(stamps) != 5 or len(images) != 5 or max(stamps) - min(stamps) > 30
                        or any(type(t) is not int or t < 0 for t in stamps)
                        or (previous and any(t <= old for t, old in zip(stamps, previous)))):
                    raise ValueError("Invalid camera synchronization")
                previous = stamps
                skews.append(max(stamps) - min(stamps))
                row.update({"capture_ms." + v: t for v, t in zip(views, stamps)})
            for i, (camera, data) in enumerate(zip(cameras, images)):
                with Image.open(io.BytesIO(data)) as image:
                    if image.format != "JPEG" or image.size != (width, height):
                        raise ValueError("Unexpected camera dimensions or codec")
                    image.draft("RGB", (width // 4, height // 4))
                    pixels = np.asarray(image.convert("RGB")).reshape(-1, 3).astype(np.float64) / 255
                minimum[i] = np.minimum(minimum[i], pixels.min(axis=0))
                maximum[i] = np.maximum(maximum[i], pixels.max(axis=0))
                sums[i] += pixels.mean(axis=0)
                squares[i] += (pixels * pixels).mean(axis=0)
                row[camera] = {"bytes": data, "path": None}
            for key, column in columns.items():
                column.append(row[key])
            batch.append({key: row[key] for key in features})
            if len(batch) == BATCH_SIZE:
                writer.write_table(pa.Table.from_pylist(batch, schema=arrow_schema))
                batch.clear()
        if batch:
            writer.write_table(pa.Table.from_pylist(batch, schema=arrow_schema))

    count = len(columns["index"])
    task = row["task"]
    mean = sums / count
    stats = {}
    for i, camera in enumerate(cameras):
        stats[camera] = {key: value[i].reshape(3, 1, 1).tolist() for key, value in {
            "min": minimum, "max": maximum, "mean": mean,
            "std": np.sqrt(np.maximum(0, squares / count - mean ** 2)),
        }.items()}
        stats[camera]["count"] = [count]
    for key, values in columns.items():
        data = np.asarray(values)
        if not np.isfinite(data).all():
            raise ValueError("Non-finite recording value")
        stats[key] = {op: np.atleast_1d(getattr(data, op)(axis=0)).tolist()
                      for op in ("mean", "std", "min", "max")}
        stats[key]["count"] = [count]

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
    # Preserve nominal LeRobot sampling metadata while making real cadence
    # visible to training pipelines. A gap spans more than 1.5 frame periods.
    gaps = np.diff(np.asarray(columns["timestamp"], dtype=np.float64))
    timing = {"target_fps": FPS,
              "measured_fps": float(len(gaps) / gaps.sum()) if len(gaps) else None,
              "duration_seconds": float(gaps.sum()),
              "intervals_over_50ms": int(np.count_nonzero(gaps > 1.5 / FPS + 0.00005)),
              "max_interval_ms": float(gaps.max() * 1000) if len(gaps) else None,
              "p95_interval_ms": float(np.percentile(gaps, 95) * 1000) if len(gaps) else None}
    if robot:
        timing.update(max_skew_ms=max(skews), p95_skew_ms=float(np.percentile(skews, 95)))
    (meta / "capture_timing.json").write_text(json.dumps(timing, allow_nan=False), encoding="utf8")
    info = {"codebase_version": "v3.0", "robot_type": "sourccey", "fps": FPS,
            "total_episodes": 1, "total_tasks": 1, "total_frames": count,
            "chunks_size": 1000, "data_files_size_in_mb": 100, "video_files_size_in_mb": 200,
            "splits": {"train": "0:1"}, "data_path": "data/" + path, "video_path": None,
            "features": features}
    (meta / "stats.json").write_text(json.dumps(stats, allow_nan=False), encoding="utf8")
    (meta / "info.json").write_text(json.dumps(info), encoding="utf8")


if __name__ == "__main__":
    save(read_frames(sys.stdin.buffer), Path(sys.argv[1]))
