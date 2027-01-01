"""Passive protocol 3 camera check. Run with Studio disconnected.

uv run --with pyzmq --with "protobuf>=6.31" python benchmark_capture.py ROBOT_IP

The observation socket distributes packets among readers. Never run during a
control or recording session. No commands are sent and no images are saved.

Negotiated FPS comes from the host's driver readback. Dequeues include
invalid frames, while retained frames have passed validation and sampling.
Rates use local elapsed time, so network jitter affects short measurements.
Age percentiles sample the latest host telemetry at observation cadence.
They exclude network, decode and display time. Older hosts leave unsupported
fields null. A null driver age can also mean no monotonic timestamp.
"""

import argparse
import ipaddress
import json
import math
from pathlib import Path
import sys
import time


def p95(values):
    values = sorted(x for x in values if x is not None)
    return round(values[math.ceil(.95 * len(values)) - 1], 2) if values else None


def summarize(rows):
    if len(rows) < 2:
        raise ValueError("Insufficient observations")
    elapsed = rows[-1][0] - rows[0][0]
    if elapsed <= 0:
        raise ValueError("Observation clock did not advance")
    result = {"observations_per_s": round((len(rows) - 1) / elapsed, 2)}
    names = sorted(rows[0][1])
    if not names or any(sorted(cameras) != names for _, cameras in rows):
        raise ValueError("Missing or changing camera inventory")
    for name in names:
        states = [cameras[name] for _, cameras in rows]
        first, last = states[0], states[-1]

        def delta(key):
            if any(state.get(key) is None for state in states):
                return None
            if any(b[key] < a[key] for a, b in zip(states, states[1:])):
                raise ValueError(f"{name} restarted during measurement")
            return last[key] - first[key]

        count = delta("dequeued")
        interval = last.get("interval")
        result[name] = {
            "healthy": all(s["healthy"] for s in states),
            "negotiated_fps": round(interval[1] / interval[0], 2) if interval else None,
            "exposure_auto_priority": last.get("exposure_auto_priority"),
            "dequeued_per_s": round(count / elapsed, 2) if count is not None else None,
            "retained_per_s": round(delta("sequence") / elapsed, 2),
            "sampled_driver_age_p95_ms": p95(s.get("driver_age_ms") for s in states),
            "snapshot_age_p95_ms": p95(s["age_s"] * 1000 for s in states if s["age_s"] is not None),
            **{key: delta(key) for key in ("driver_gaps", "invalid", "superseded")},
        }
    return result


def measure(address, seconds):
    import zmq
    sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts/robot_bridge/robot-protocol"))
    import sourccey_pb2

    rows = []
    with zmq.Context() as ctx, ctx.socket(zmq.PULL) as sock:
        sock.linger = 0
        sock.rcvhwm = 2
        sock.setsockopt(zmq.MAXMSGSIZE, 8 * 1024 * 1024)
        sock.connect(f"tcp://{address}:5556")
        start = time.monotonic()
        while time.monotonic() - start < seconds + 1:
            if not sock.poll(300, zmq.POLLIN):
                continue
            msg = sourccey_pb2.SourcceyRobotState.FromString(sock.recv())
            data = json.loads(msg.telemetry_json)
            if (msg.protocol_version != 3 or data["control"]["actions_enabled"] is not False
                    or data.get("native_camera_active")):
                raise RuntimeError("Requires an idle protocol 3 robot")
            now = time.monotonic()
            if now - start >= 1:
                rows.append((now, data["cameras"]))
    return summarize(rows)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ip", type=ipaddress.IPv4Address)
    parser.add_argument("--seconds", type=int, choices=range(2, 121), metavar="2..120", default=12)
    args = parser.parse_args()
    print(json.dumps(measure(args.ip, args.seconds), indent=2))
