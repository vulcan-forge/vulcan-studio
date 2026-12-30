"""Local-only timing of verified first readings and observation wakeups.

Run with the robot-bridge test dependencies. Supply an older checkout root
as the optional first argument to run that worker before the current one.
"""
import json
import sys
from pathlib import Path
from time import perf_counter, sleep, time

import test_transport
import zmq
from benchmark_connector import PROFILE, report
from test_observation_wake import SimulatedEndpoint
from test_transport import Host, ROOT, Worker, proto


def run(root):
    test_transport.ROOT = root
    print("Worker", root, flush=True)
    worker, stream = Worker(), Host()
    stream.profile = PROFILE
    try:
        assert worker.connect(stream)["ok"]
        worker.request("disconnect", ipAddress=stream.ip)
        connections = []
        for _ in range(100):
            start = perf_counter()
            response = worker.connect(stream)
            elapsed = perf_counter() - start
            assert response["data"]["connection"]["observationsFresh"]
            connections.append(elapsed)
            worker.request("disconnect", ipAddress=stream.ip)
        report("warm connection", connections, 0)
    finally:
        stream.close()
        worker.close()

    host, worker = SimulatedEndpoint(), Worker()
    try:
        for size in (0, 512*1024):
            samples = []
            for index in range(100):
                request = dict(op="connect", id="bench", deviceId="bench", ipAddress=host.ip,
                               commandPort=host.command_port, observationPort=host.observation_port)
                worker.process.stdin.write(json.dumps(request)+"\n")
                worker.process.stdin.flush()
                assert host.observations.poll(3000, zmq.POLLOUT), (index, worker.process.poll())
                # Let both handshakes settle, then vary arrival phase.
                # No other IPC can wake the worker during this trial.
                sleep(.04 + .001*(index % 17))
                msg = proto.SourcceyRobotState(protocol_version=3)
                msg.base_position.z_pos = index
                if size:
                    msg.cameras.add(name="front", image_data=b"\xff\xd8"+bytes(size)+b"\xff\xd9")
                msg.telemetry_json = json.dumps({
                    "schema_version": 1, "control": {"actions_enabled": False},
                    "capabilities": {"connector": PROFILE}, "host_time_ms": int(time()*1000)})
                packet = msg.SerializeToString()
                start = perf_counter()
                host.observations.send(packet)
                response = worker.responses.get(timeout=2)
                elapsed = perf_counter() - start
                state = response["data"]["connection"]
                assert state["observationsFresh"] and state["observation"]["state"]["z.pos"] == index
                samples.append(elapsed)
                worker.request("disconnect", ipAddress=host.ip)
                for _ in range(100):
                    if not host.observations.poll(0, zmq.POLLOUT):
                        break
                    sleep(.001)
                else:
                    raise RuntimeError("Simulator socket did not disconnect")
            report(f"first packet send to worker reply, payload={size}", samples, 0)
    finally:
        host.close()
        worker.close()


if __name__ == "__main__":
    if len(sys.argv) > 1:
        run(Path(sys.argv[1]).resolve())
    run(ROOT)
