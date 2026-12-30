"""Observation-only hosts have no motor feedback until explicitly enabled."""
import json
import time

import pytest
import zmq

from test_transport import Host, Worker, local_ip, proto


class SimulatedEndpoint:
    profile = dict(version=1, boot="first", device="bench", revision="r1", parts=["base"])

    def __init__(self):
        self.ip = local_ip()
        self.context = zmq.Context()
        self.commands = self.context.socket(zmq.PULL)
        self.observations = self.context.socket(zmq.PUSH)
        self.command_port = self.commands.bind_to_random_port(f"tcp://{self.ip}")
        self.observation_port = self.observations.bind_to_random_port(f"tcp://{self.ip}")

    def close(self):
        self.context.destroy(linger=0)

    def publish(self, **override):
        data = {"schema_version": 1, "host_time_ms": time.time_ns() // 1_000_000,
                "control": {"actions_enabled": False},
                "capabilities": {"connector": self.profile, "stop_motion": True,
                                 "command_expiry": True, "base_ready": True}}
        data.update(override)
        msg = proto.SourcceyRobotState(protocol_version=3, telemetry_json=json.dumps(data))
        assert self.observations.poll(2000, zmq.POLLOUT)
        self.observations.send(msg.SerializeToString(), zmq.NOBLOCK)


@pytest.fixture
def observation_only():
    host, worker = SimulatedEndpoint(), Worker()
    try:
        worker.request("restore", ipAddress=host.ip, commandPort=host.command_port,
                       observationPort=host.observation_port, deviceId="bench")
        yield host, worker
    finally:
        worker.close()
        host.close()


@pytest.mark.parametrize("enabled", [True, False])
def test_profiled_telemetry_is_view_only_without_motor_feedback(observation_only, enabled):
    host, worker = observation_only
    for _ in range(20):
        host.publish(control={"actions_enabled": enabled})
        time.sleep(.01)
        status = worker.request("status")["data"]["connections"][0]
        if status["status"] == "connected":
            break
    assert status["status"] == "connected"
    assert status["observationsFresh"] and not status["commandsEnabled"]
    assert status["observation"]["state"] == {}
    assert not worker.request("control", ipAddress=host.ip, control=dict(
        operation="drive", direction="forward", controllerId="bench", sequence=1))["ok"]
    assert not host.commands.poll(50)


@pytest.mark.parametrize("change", [
    {"host_time_ms": None}, {"host_time_ms": True}, {"host_time_ms": -1},
    {"capabilities": {}}, {"capabilities": {"connector": {}}},
    {"capabilities": {"connector": dict(SimulatedEndpoint.profile, device="other")}},
    {"schema_version": 2}, {"control": None},
])
def test_empty_or_malformed_telemetry_cannot_connect(observation_only, change):
    host, worker = observation_only
    host.publish(**change)
    for _ in range(50):
        time.sleep(.01)
        status = worker.request("status")["data"]["connections"][0]
        if status["invalidPackets"]:
            break
    assert status["invalidPackets"] and not status["observationsFresh"]
    assert not status["commandsEnabled"] and not host.commands.poll(0)


def test_ipc_burst_does_not_lose_requests_or_extend_drive_lease():
    host, worker = Host(), Worker()
    try:
        assert worker.connect(host)["ok"]
        assert worker.request("control", ipAddress=host.ip, control=dict(
            operation="drive", direction="forward", durationMs=150,
            controllerId="bench", sequence=1))["ok"]
        for batch in range(8):
            ids = [f"{batch}-{i}" for i in range(32)]
            worker.process.stdin.write("".join(
                json.dumps({"op": "status", "id": key}) + "\n" for key in ids))
            worker.process.stdin.flush()
            assert [worker.responses.get(timeout=2)["id"] for _ in ids] == ids
        time.sleep(.35)
        status = worker.request("status")["data"]["connections"][0]
        assert not status["control"]["active"]
        assert host.actions and host.actions[-1].base_target_velocity.x_vel == 0
    finally:
        worker.close()
        host.close()
