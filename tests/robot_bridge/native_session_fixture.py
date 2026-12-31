"""Loopback only. Exercise the real libzmq PUSH and protocol-3 bindings."""
from pathlib import Path
import json
import sys
import time
import zmq

sys.path.insert(0, str(Path(__file__).resolve().parents[2] /
                      "scripts/robot_bridge/robot-protocol"))
from sourccey_pb2 import SourcceyRobotState


def main():
    ctx = zmq.Context()
    source = ctx.socket(zmq.PUSH)
    source.setsockopt(zmq.LINGER, 0)
    source.setsockopt(zmq.SNDHWM, 2)
    source.setsockopt(zmq.SNDTIMEO, 3000)
    port = source.bind_to_random_port("tcp://127.0.0.1")
    print(port, flush=True)
    profile = dict(version=1, device="test-01", boot="test-boot",
                   revision="sourccey-v1-p3-mirrored", parts=["base", "lift"])
    telemetry = dict(schema_version=1, capabilities=dict(
        connector=profile, native_control_v1=True, base_ready=True, lift_ready=True,
        stop_motion=True, command_expiry=True), control=dict(
        actions_enabled=True, studio_parts=["base"]), lidar={"scan": [1, 2, 3]},
        cameras={"front_left": {"healthy": True}})
    frame = SourcceyRobotState(protocol_version=3)
    frame.base_position.z_pos = 1.25
    frame.base_velocity.theta_vel = -0.25
    frame.cameras.add(name="front_left", image_data=b"\xff\xd8" + b"x"*24576 + b"\xff\xd9")
    try:
        for _ in range(250):
            telemetry["host_time_ms"] = time.time_ns() // 1_000_000
            frame.telemetry_json = json.dumps(telemetry)
            source.send(frame.SerializeToString())
            time.sleep(.03)
    finally:
        source.close()
        ctx.term()


if __name__ == "__main__":
    main()
