"""Optional offline interoperability check. Run with your LeRobot environment."""
import os
from pathlib import Path
import subprocess
import tempfile


def main():
    os.environ.update(HF_HUB_OFFLINE="1", HF_DATASETS_OFFLINE="1", HF_HUB_DISABLE_TELEMETRY="1")
    root = Path(__file__).resolve().parents[2]
    with tempfile.TemporaryDirectory(prefix="studio-lerobot-") as temporary:
        subprocess.run([
            "cargo", "test", "--locked", "--manifest-path", "src-tauri/Cargo.toml",
            "--bin", "VulcanStudio", "export_lerobot_fixtures", "--", "--ignored",
        ], cwd=root, env=dict(os.environ, STUDIO_FIXTURE_DIR=temporary), check=True)
        os.environ["HF_HOME"] = str(Path(temporary) / "cache")
        from lerobot.datasets.lerobot_dataset import LeRobotDataset

        for name, cameras in [("desktop", 1), ("robot", 5)]:
            dataset = LeRobotDataset("local/" + name, root=Path(temporary) / name,
                                     download_videos=False)
            assert len(dataset) == 33 and dataset.num_episodes == 1
            assert len(dataset.meta.camera_keys) == cameras
            for index in (0, 16, 32):
                frame = dataset[index]
                assert int(frame["index"]) == index
                assert sorted(frame["observation.state"].tolist()) == [1.0, 2.0]
                assert frame["action"].numel() > 0
                for key in dataset.meta.camera_keys:
                    assert frame[key].shape[0] == 3
            print(f"PASS {name}: {len(dataset)} rows, camera count {cameras}")


if __name__ == "__main__":
    main()
