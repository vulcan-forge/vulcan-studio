"""No devices or network access needed for preview scheduling tests."""
import sys
from pathlib import Path

import pytest
import zmq

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts/robot_bridge"))
from preview_demand import PreviewDemand


class PreviewSocket:
    def __init__(self):
        self.sent = []
        self.closed = False
        self.busy = False

    def socket(self, kind):
        assert kind == zmq.PUSH
        return self

    def setsockopt(self, option, value):
        assert option in (zmq.IMMEDIATE, zmq.SNDHWM)

    def connect(self, endpoint):
        assert endpoint == "tcp://127.0.0.1:5558"

    def send(self, data, flags):
        assert flags == zmq.NOBLOCK
        if self.busy:
            raise zmq.Again()
        self.sent.append(data)

    def close(self, linger):
        assert linger == 0
        self.closed = True


@pytest.fixture
def session():
    return dict(ip="127.0.0.1", command_port=5555, observation_port=5556, needs_sample=False,
                observation_ready=True, binding="robot:boot:v1",
                observation={"telemetry": {"capabilities": {"preview_v1": True}}})


def test_rates_are_bounded_coalesced_and_expire(session):
    channel = PreviewSocket()
    demand = PreviewDemand(channel)
    demand.note("front_left", 5, 0)
    demand.note("front_left", 12, 0)
    demand.note("wrist_left", 3, 0)
    for name, fps in (("other", 1), ("front_bottom", True), ("front_right", 16), ("wrist_right", 0)):
        demand.note(name, fps, 0)
    for t in (0, .1, .2, .5, 1.2, 2.3):
        demand.service(session, t)
    assert channel.sent == [b"robot:boot:v1 preview front_left:12,wrist_left:3"]*2 + [b"robot:boot:v1 preview -"]
    session["binding"] = "robot:another:v1"
    demand.service(session, 2.4)
    assert channel.closed and not demand.demand


@pytest.mark.parametrize("update", [dict(observation={}), dict(command_port=5554), dict(observation_port=5557),
                                    dict(observation_ready=False), dict(needs_sample=True),
                                    dict(binding=None), dict(profile_fault=True)])
def test_unsupported_or_unready_host_never_connects(session, update):
    demand = PreviewDemand(None)
    demand.note("front_left", 15, 0)
    demand.service({**session, **update}, 0)
    assert demand.socket is None and not demand.demand


def test_busy_socket_suspends_hints_without_waiting(session):
    channel = PreviewSocket()
    channel.busy = True
    demand = PreviewDemand(channel)
    demand.note("front_left", 15, 0)
    for t in (0, .1, 1.2):
        demand.service(session, t)
    demand.note("front_left", 12, 1.3)
    demand.service(session, 1.3)
    assert channel.closed and not channel.sent and demand.socket is None
