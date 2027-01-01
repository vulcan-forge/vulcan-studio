"""Offline round trip using the LeRobot v3 format and no hardware."""
import io
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import pyarrow.parquet as pq
from PIL import Image

from scripts.robot_bridge.camera_dataset import save


class CameraEpisode(unittest.TestCase):
    def test_synchronized_robot_capture(self):
        from scripts.robot_bridge.camera_dataset import read_frames, RIG
        payloads = []
        for i in range(5):
            buf = io.BytesIO()
            Image.new("RGB", (320, 240), (i * 40, 120, 100)).save(buf, format="JPEG")
            payloads.append(buf.getvalue())
        stream = io.BytesIO()
        for ms in (0, 33, 100):
            header = dict(bytes=list(map(len, payloads)), state={"x.vel": 0.0}, elapsed=ms / 1000,
                          age=.02, sent={}, speed=0., captured_ms=[1000 + ms + i * 5 for i in range(5)])
            stream.write(json.dumps(header).encode() + b"\n" + b"".join(payloads))
        stream.seek(0)
        frames = list(read_frames(stream))
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "robot"
            save(frames, root)
            table = pq.read_table(next((root / "data").rglob("*.parquet")))
            self.assertEqual(table.num_rows, 3)
            for i, view in enumerate(RIG):
                self.assertEqual(table["observation.images." + view][1].as_py()["bytes"], payloads[i])
                self.assertEqual(table["capture_ms." + view][1].as_py(), 1033 + i * 5)
            timing = json.loads((root / "meta/capture_timing.json").read_text())
            self.assertEqual(timing["max_skew_ms"], 20)
            self.assertEqual(timing["intervals_over_50ms"], 1)
            frames[1]["captured_ms"][-1] += 11
            with self.assertRaises(ValueError):
                save(frames, Path(directory) / "invalid")

    def test_round_trip(self):
        buffer = io.BytesIO()
        Image.new("RGB", (480, 360), "blue").save(buffer, format="JPEG")
        jpeg = buffer.getvalue()
        commands = [
            {},
            {"operation": "servo", "joint": "left_elbow_flex.pos", "target": 2.0},
            {"operation": "drive", "direction": "forward"},
            {},
        ]
        frames = [
            {"state": {"left_elbow_flex.pos": 1.0, "x.vel": 0.0},
             "sent": sent, "speed": 0.1, "jpeg": jpeg, "elapsed": i * 0.25, "age": 0.02}
            for i, sent in enumerate(commands)
        ]
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
            staging = Path(folder) / "vulcan-recording" / ".test.partial"
            root = Path(folder) / "vulcan-studio" / "test"
            # Same framed JPEG stream and inline script as Studio.
            writer = Path(__file__).resolve().parents[2] / "scripts/robot_bridge/camera_dataset.py"
            subprocess.run(
                [sys.executable, "-B", "-c", writer.read_text(encoding="utf8"), str(staging)],
                input=b"".join(json.dumps({**frame, "jpeg": None, "bytes": len(jpeg)}).encode() + b"\n" + jpeg
                               for frame in frames),
                check=True, timeout=60,
            )
            root.parent.mkdir()
            staging.rename(root)
            info = json.loads((root / "meta/info.json").read_text())
            self.assertEqual(info["codebase_version"], "v3.0")
            self.assertEqual(info["fps"], 30)
            timing = json.loads((root / "meta/capture_timing.json").read_text())
            self.assertEqual(timing["measured_fps"], 4)
            self.assertEqual(timing["intervals_over_50ms"], 3)
            self.assertEqual(timing["max_interval_ms"], 250)
            self.assertEqual(info["total_frames"], 4)
            self.assertEqual(info["total_episodes"], 1)
            rows = pq.read_table(next((root / "data").rglob("*.parquet"))).to_pylist()
            self.assertEqual(rows[1]["action"], [2.0, 0.0])
            self.assertAlmostEqual(rows[2]["action"][1], 0.1)
            self.assertEqual(rows[3]["action"], [1.0, 0.0])
            self.assertEqual(rows[0]["observation.images.operator"]["bytes"], buffer.getvalue())
            self.assertEqual(rows[3]["timestamp"], 0.75)
            self.assertEqual(rows[3]["frame_index"], 3)
            self.assertEqual(info["features"]["action"]["names"], ["left_elbow_flex.pos", "x.vel"])
            tasks = pq.read_table(root / "meta/tasks.parquet").to_pandas()
            self.assertEqual(tasks.loc["Mirror the camera operator"].task_index, 0)
            episode = pq.read_table(next((root / "meta/episodes").rglob("*.parquet"))).to_pylist()[0]
            self.assertEqual(episode["dataset_to_index"], 4)
            self.assertEqual(episode["stats/action/count"], [4])
            self.assertEqual(json.loads((root / "meta/stats.json").read_text())["action"]["max"][0], 2)
            self.assertAlmostEqual(rows[1]["feedback_age_seconds"], 0.02)
            with self.assertRaises(ValueError):
                save([frames[0], frames[0]], staging)
            save([{**frames[0], "elapsed": i / 30} for i in range(130)], staging)
            parquet = pq.ParquetFile(next((staging / "data").rglob("*.parquet")))
            self.assertEqual(parquet.num_row_groups, 3)
            self.assertEqual(parquet.metadata.num_rows, 130)
            self.assertAlmostEqual(parquet.read()["timestamp"][90].as_py(), 3)
            parquet.close()
            timing = json.loads((staging / "meta/capture_timing.json").read_text())
            self.assertAlmostEqual(timing["measured_fps"], 30, places=5)
            self.assertEqual(timing["intervals_over_50ms"], 0)
            staging = Path(folder) / "invalid"
            frames[1]["state"] = {}
            with self.assertRaises(ValueError):
                save(frames, staging)
            self.assertFalse(staging.exists())


if __name__ == "__main__":
    unittest.main()
