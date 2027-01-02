"""Run with python scripts/test/test-teleop-slam.py [--watch]. No camera, API key or robot required.

Exercise Vulcan's actual command encoder and lease expiry with scripted inputs.
Only a local simulated protocol 3 host receives motor packets. Only synthetic observations
go to the new SLAM instance. The MCP client never requests movement.
"""

import argparse
import json
import math
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
from urllib.request import build_opener, ProxyHandler, Request

desktop = Path(__file__).resolve().parents[2]
slam = Path(os.environ.get("SOURCCEY_SLAM_ROOT", desktop.parent / "sourccey-slam"))


def request(connector, **fields):
    print(json.dumps(fields), file=connector.stdin, flush=True)
    reply = json.loads(connector.stdout.readline())
    if not reply["ok"]:
        raise RuntimeError(reply["error"])
    return reply["actions"]


# Synthetic room based on sourccey-slam/examples/survey.rs. Metres, scanner
# zero along +X, CCW yaw in radians, clockwise LiDAR bearings in degrees.
walls = [
    (-3, -2, 4, -2),
    (4, -2, 4, 4),
    (4, 4, -3, 4),
    (-3, 4, -3, -2),
    (-2.2, 0.3, -2.2, 1.6),
    (2.6, 1.4, 4, 1.4),
    (0.2, 3.2, 1.6, 3.2),
    (-1, -1.2, -1, -2),
]


def scan(x, y, yaw):
    points = []
    for k in range(500):
        angle = yaw - math.radians(k * 0.72)
        c, s = math.cos(angle), math.sin(angle)
        best = 12.0
        for a, b, u, v in walls:
            den = c * (v - b) - s * (u - a)
            if abs(den) < 1e-8:
                continue
            distance = ((a - x) * (v - b) - (b - y) * (u - a)) / den
            t = ((a - x) * s - (b - y) * c) / den
            if 0 < distance < best and 0 <= t <= 1:
                best = distance
        points.append([k * 0.72, best, 180])
    return points


class VirtualRobot:
    def __init__(self):
        self.x = self.y = self.yaw = self.speed = self.turn = 0.0
        self.state = {"left_shoulder_lift.pos": 0.0, "right_elbow_flex.pos": 0.0}

    def receive(self, action):
        self.speed = action.get("x.vel", self.speed)
        self.turn = action.get("theta.vel", self.turn)
        for key in self.state:
            self.state[key] = action.get(key, self.state[key])

    def step(self, dt):
        self.x += math.cos(self.yaw) * self.speed * dt
        self.y += math.sin(self.yaw) * self.speed * dt
        self.yaw += self.turn * dt


def exercise(url, mcp, watch, connector):
    http = build_opener(ProxyHandler({}))

    def observe(path, data):
        req = Request(
            url + "/api/" + path,
            json.dumps(data).encode(),
            {"Content-Type": "application/json"},
        )
        with http.open(req, timeout=4) as res:
            return json.load(res)

    def rpc(method, params):
        query = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
        print(json.dumps(query), file=mcp.stdin, flush=True)
        reply = json.loads(mcp.stdout.readline())
        if "error" in reply or reply["result"].get("isError"):
            raise RuntimeError(reply)
        return reply["result"]

    def tool(name):
        result = rpc("tools/call", {"name": name, "arguments": {}})
        return result.get("structuredContent") or json.loads(
            result["content"][0]["text"]
        )

    rpc(
        "initialize",
        {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "virtual-operator-test", "version": "1"},
        },
    )
    robot = VirtualRobot()
    tick = 0
    def sample(advance=100):
        nonlocal tick
        tick += advance
        stamp = {"source": "synthetic-vulcan-teleop", "time_ms": 10000 + tick}
        if tick > 100:
            observe("joints", dict(stamp, state=robot.state))
        result = observe(
            "scan", dict(stamp, points=scan(robot.x, robot.y, robot.yaw), cloud=[])
        )
        assert result["tracking"] == "tracking", result
        if watch:
            time.sleep(0.1)

    sample()
    for _ in range(60 if watch else 3):
        sample()
    for i, direction in enumerate(["forward"] * 24 + ["turn_left"] * 12):
        cmd = {
            "operation": "drive",
            "direction": direction,
            "speed": 0.1,
            "durationMs": 150,
        }
        if i % 3 == 0:
            cmd = {
                "operation": "servo",
                "side": "left",
                "joint": "shoulder_lift",
                "delta": 1,
            }
        elif i % 3 == 1:
            cmd = {
                "operation": "servo",
                "side": "right",
                "joint": "elbow_flex",
                "delta": 1,
            }
        for action in request(connector, control=dict(cmd, controllerId="simulated-camera", sequence=i)):
            robot.receive(action)
        for _ in range(2):
            for _ in range(10):
                time.sleep(.01)
                for action in request(connector):
                    robot.receive(action)
                robot.step(0.01)
                tick += 10
            sample(0)
        assert robot.speed == robot.turn == 0, "Drive pulse failed to expire"

    scene = tool("slam_scene")
    pose = scene["global_scanner_pose_m_rad"]
    assert scene["source"] == "synthetic-vulcan-teleop" and not scene["actions"]["live"]
    assert pose is not None and not scene["actions"]["mcp_can_move"], scene["tracking"]
    error = math.hypot(pose["x"] - robot.x, pose["y"] - robot.y)
    yaw_error = abs(pose["yaw"] - robot.yaw)
    print(
        "Simulated scanner truth (m, m, rad):",
        *(round(v, 4) for v in (robot.x, robot.y, robot.yaw)),
    )
    print("SLAM via MCP:", pose, "position error (m):", round(error, 4))
    assert error < 0.04 and yaw_error < 0.025
    state = tool("slam_status")["joints"]["state"]
    assert state == robot.state and list(state.values()) == [12.0, 12.0], state
    print("Simulated joint feedback via MCP:", state)
    if watch:
        for _ in range(100):
            sample()
    time.sleep(0.65)
    assert tool("slam_scene")["global_scanner_pose_m_rad"] is None
    print("PASS: virtual base, both arm samples, pulse expiry, stale pose withheld.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--watch", action="store_true", help="Pace scans for the optional 3D viewer"
    )
    args = parser.parse_args()
    exe = (
        slam
        / "target/release"
        / ("sourccey-slam.exe" if os.name == "nt" else "sourccey-slam")
    )
    subprocess.run(["node", "scripts/test/robot-tests.js", "--fixture"], cwd=desktop, check=True)
    opts = dict(
        cwd=slam,
        text=True,
        stdout=subprocess.PIPE,
        encoding="utf8",
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
    )
    with tempfile.TemporaryDirectory(prefix="vulcan-virtual-") as directory:
        server = subprocess.Popen([exe, "--port", "0", "--session", directory], **opts)
        try:
            line = server.stdout.readline()
            match = re.search(r"http://127\.0\.0\.1:(\d+)", line)
            if not match:
                raise RuntimeError("Isolated SLAM session did not start: " + line)
            print("Synthetic session only:", match[0], flush=True)
            mcp = subprocess.Popen(
                ["node", "tools/mcp.mjs"],
                stdin=subprocess.PIPE,
                env=dict(os.environ, SLAM_PORT=match[1]),
                **opts,
            )
            try:
                fixture = desktop / "src-tauri/target/sdk-tests/debug/examples" / (
                    "fixture.exe" if os.name == "nt" else "fixture"
                )
                with subprocess.Popen([fixture], stdin=subprocess.PIPE, **opts) as connector:
                    exercise(match[0], mcp, args.watch, connector)
            finally:
                mcp.terminate()
                mcp.wait()
        finally:
            server.terminate()
            server.wait()


if __name__ == "__main__":
    main()
