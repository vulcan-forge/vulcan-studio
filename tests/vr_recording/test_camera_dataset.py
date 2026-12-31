"""Offline round trip using the LeRobot v3 format and no hardware."""
import base64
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
    def test_round_trip(self):
        buffer = io.BytesIO()
        Image.new("RGB", (480, 360), "blue").save(buffer, format="JPEG")
        jpeg = base64.b64encode(buffer.getvalue()).decode()
        commands = [
            {},
            {"operation": "servo", "joint": "left_elbow_flex.pos", "target": 2.0},
            {"operation": "drive", "direction": "forward"},
            {},
        ]
        frames = [
            {"state": {"left_elbow_flex.pos": 1.0, "x.vel": 0.0},
             "sent": sent, "speed": 0.1, "jpeg": jpeg, "elapsed": i * 0.25}
            for i, sent in enumerate(commands)
        ]
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
            staging = Path(folder) / "vulcan-recording" / ".test.partial"
            root = Path(folder) / "vulcan-studio" / "test"
            # Use the same newline-delimited input and inline script as Studio.
            writer = Path(__file__).resolve().parents[2] / "scripts/robot_bridge/camera_dataset.py"
            subprocess.run(
                [sys.executable, "-B", "-c", writer.read_text(encoding="utf8"), str(staging)],
                input="".join(json.dumps(frame) + "\n" for frame in frames),
                text=True, check=True, timeout=60,
            )
            root.parent.mkdir()
            staging.rename(root)
            info = json.loads((root / "meta/info.json").read_text())
            self.assertEqual(info["codebase_version"], "v3.0")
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
            frames[1]["state"] = {}
            with self.assertRaises(ValueError):
                save(frames, staging)
            self.assertFalse(staging.exists())


if __name__ == "__main__":
    unittest.main()
