"""Measure local camera worker round trips with the robot-bridge test dependencies.

Run this file directly. Timings include the worker pipe and Python JSON reader,
not camera capture, the network to a real robot or webview display.
"""
import base64
import json
from statistics import median
from time import perf_counter, sleep

from test_transport import Host, Worker


def run():
    host, worker = Host(), Worker()
    try:
        host.frame_bytes = 256 * 1024 - 4
        assert worker.connect(host)["ok"]

        def read(**kwargs):
            start = perf_counter()
            reply = worker.request("camera", ipAddress=host.ip, camera="front", **kwargs)
            elapsed = (perf_counter() - start) * 1000
            assert reply["ok"], reply
            return elapsed, reply["data"]

        def wait_for_image():
            # Exclude simulated producer delay and let slow hosts catch up.
            for _ in range(100):
                sleep(.02)
                _, sample = read()
                if base64.b64decode(sample["jpegBase64"])[2:-2] == host.frame_byte * host.frame_bytes:
                    return
            raise AssertionError("Timed out waiting for the simulated image")

        wait_for_image()
        _, first = read(ifFrameId="initial")
        current = first["frameId"]
        times = {"snapshot": [], "binary": [], "unchanged": []}
        sizes = {}
        for i in range(50):
            host.frame_byte = bytes([i+1])
            wait_for_image()
            for name in (["snapshot", "binary"] if i % 2 else ["binary", "snapshot"]) + ["unchanged"]:
                elapsed, data = read(**({} if name == "snapshot" else {"ifFrameId": current, "binary": True}))
                raw = data.pop("jpeg", b"")
                if name == "binary":
                    assert data["frameId"] != current and raw[2:-2] == host.frame_byte * host.frame_bytes
                    current = data["frameId"]
                elif name == "unchanged":
                    assert data["unchanged"] and "jpegBase64" not in data and not raw
                times[name].append(elapsed)
                sizes[name] = len(raw) + len(json.dumps(data, separators=(",", ":")))
        for name, samples in times.items():
            print(f"{name}: median {median(samples):.3f} ms, {sizes[name]} payload bytes")
    finally:
        worker.close()
        host.close()


if __name__ == "__main__":
    run()
