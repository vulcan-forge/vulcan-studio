"""Local simulation only. No address arguments, hardware or external driver."""
from math import ceil
import platform
import queue
from time import perf_counter, sleep
from test_transport import Host, Worker

PROFILE = dict(version=1, device="bench", boot="first", revision="r1", parts=["base"])


def report(label, times, failures):
    times.sort()
    print(label, len(times), "successes", failures, "failures",
          *(f"p{p}={1000*times[ceil(len(times)*p/100)-1]:.3f}ms" for p in (95, 99) if times), flush=True)


def connections(host, cold):
    times, failures = [], 0
    worker = None
    try:
        for _ in range(100):
            start = perf_counter()
            if worker is None:
                worker = Worker()
            response = worker.connect(host)
            elapsed = perf_counter() - start
            if response.get("data", {}).get("connection", {}).get("observationsFresh"):
                times.append(elapsed)
            else:
                failures += 1
            if cold:
                worker.close()
                worker = None
            else:
                worker.request("disconnect", ipAddress=host.ip)
    finally:
        if worker:
            worker.close()
    report("cold" if cold else "warm", times, failures)


def dispatch(host, profile, frame_bytes):
    host.profile, host.frame_bytes = profile, frame_bytes
    host.receipts = queue.Queue()
    worker = Worker()
    times, failures, roundtrips = [], 0, []
    try:
        assert worker.connect(host)["ok"]
        # Each request crosses the actual JSON pipe and worker. Release after
        # each drive so renewals are not coalesced by the 50 ms lease timer.
        for n in range(10000):
            sleep(.001)  # Let the bounded transport drain the preceding release.
            command = dict(operation="drive", direction="forward", speed=.2, durationMs=350,
                           controllerId="bench", sequence=2*n)
            start = perf_counter()
            reply = worker.request("control", ipAddress=host.ip, control=command)
            elapsed = perf_counter() - start
            if not reply["ok"]:
                failures += 1
                continue
            received = host.receipts.get(timeout=1)
            trip = perf_counter() - start
            while received.base_target_velocity.x_vel == 0:
                # An overloaded send may itself produce a safety release.
                received = host.receipts.get(timeout=1)
                trip = perf_counter() - start
            if profile:
                assert received.connector_binding == "bench:first:r1" and len(received.command_id) == 16
            released = worker.request("control", ipAddress=host.ip, control=dict(
                operation="release", controllerId="bench", sequence=2*n+1))
            # A slow consumer can observe legitimate lease renewals before release.
            while host.receipts.get(timeout=1).base_target_velocity.x_vel != 0:
                pass
            if released["ok"] and received.expires_at_unix_ms > 0:
                times.append(elapsed)
                roundtrips.append(trip)
            else:
                failures += 1
    finally:
        worker.close()
    report("simulated receipt", roundtrips, failures)
    report(("profile" if profile else "legacy") + f" frame={frame_bytes}", times, failures)


if __name__ == "__main__":
    print(platform.platform(), platform.processor())
    host = Host()
    try:
        host.profile = PROFILE
        connections(host, True)
        connections(host, False)
        for size in (0, 512*1024):
            for profile in (None, PROFILE):
                dispatch(host, profile, size)
    finally:
        host.close()
