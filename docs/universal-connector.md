# Universal Robot Connector v1

This first adapter uses the existing protocol 3 ZeroMQ transport. The optional
`telemetry.capabilities.connector` object describes installed parts. For example,
a stationary arm can publish

```json
{"version":1,"device":"bench-01","boot":"170a","revision":"arm-v1","parts":["left"]}
```

Use the same device ID as LAN discovery. Generate a fresh boot ID when starting
the host. Change revision when the physical mapping changes. All three IDs
accept 1–96 ASCII letters, digits, underscores and hyphens. A new boot, a changed
profile, an identity mismatch or a downgrade within a session requires an
explicit disconnect and reconnection. IDs detect mismatches but do not
authenticate a network peer. Use a trusted LAN and the existing pairing flow.

| Installed slot | Live evidence | Existing command |
| --- | --- | --- |
| base | base_ready | drive_robot, planar or turn direction, speed fraction 0.05–1 |
| lift | lift_ready and fresh z.pos | drive_robot, up or down |
| left, right | arms[side].ready, normalized joint units and fresh position | step_robot_joint, normalized −100 to 100, gripper 0 to 100 |

Use the protocol 3 joint names and coordinate conventions. Unsupported
coordinates or joints require a driver-side mapping before use. Cameras come
from the live camera stream. A rover can declare just base, and an empty
parts array is observation only. Hosts cannot supply tools or code. Send live
readiness separately on each observation. The SDK exports validateProfile and
robotAccess. The kiosk vendors connector.ts verbatim to support offline builds.

## Control lifecycle

1. The worker validates a profile on the first observation and caches the
   binding. Each sample narrows the available operations with readiness and
   control.studio_parts. Camera payloads stay out of control requests.
2. On a profiled Sourccey kiosk, select the parts in Robot before Start Robot.
   No selection leaves Studio observing. Select Enable in Studio for manual
   input. The review flow still applies to proposals. Stop and start again
   to change grants. A reconnect requires fresh input and local Enable.
3. Each profiled motion command carries the colon-joined device, boot and
   revision, a new 16-byte command ID and the existing 300 ms deadline. The
   host rejects foreign or duplicate motion and independently checks claims,
   expiry and access. Emergency stop remains independent. A send result does
   not prove acceptance or physical completion.

Old protocol 3 hosts without a profile retain their existing behavior. They
do not gain these identity and grant checks. Profiled shared kiosk sessions
require bound LAN commands. A legacy client cannot acquire such a lease.

## Optional LAN preview rates

The Kiosk host advertises `preview_v1: true` alongside `connector` in
`telemetry.capabilities`. The connector profile remains unchanged. On the
default LAN ports, Studio sends the negotiated binding and camera rates on
a separate ZeroMQ PUSH socket to TCP 5558, at most once per second. The
matching Kiosk PULL socket accepts a single ASCII frame of at most 416 bytes.

    device:boot:revision preview front_left:12,wrist_left:3
    device:boot:revision preview -

Use the current device, boot and revision. A dash requests the baseline
only. The native host ignores invalid rates, unknown names and stale
bindings. The request expires after two seconds. No message on this
channel can change motor permissions. Hosts without this capability keep
the normal observation stream. See [camera behavior](studio-actions.md)
for adaptive quality and snapshot semantics.

## Performance measurements

Studio now publishes LAN candidates during the scan and keeps listening for
late replies. The kiosk reads optional package metadata in the background.
The worker polls the ZeroMQ monitors, observation sockets and a coalesced
request wakeup together. The watchdog still runs on timeout. The native
dispatcher indexes immutable tool definitions once and revalidates arguments,
access, ownership and freshness on each request.

The following paired measurements used Windows 11 x64, AMD Family 26 Model 68.
All times are milliseconds. Each row measures a different interval. Speedups
cannot be multiplied or interpreted as physical robot speed.

| Interval | Samples per path | Previous p95 / p99 | New p95 / p99 | p95 ratio |
| --- | ---: | ---: | ---: | ---: |
| Discovery start to first candidate callback | 100 | 759.693 / 762.311 | 5.846 / 5.907 | 130× |
| Native tool lookup and drive argument validation | 10,000 | 0.2655 / 0.2958 | 0.0021 / 0.0037 | 126× |
| First state packet sent to fresh worker reply | 100 | 15.603 / 16.022 | 0.786 / 0.911 | 19.9× |
| Same interval with 512 KiB camera payload | 100 | 16.042 / 16.455 | 1.219 / 1.461 | 13.2× |
| Warm connect request to fresh worker reply | 100 | 45.684 / 46.740 | 30.997 / 31.075 | 1.47× |

All listed trials completed. Discovery compares the first parsed reply with
the former scan completion point in each loopback scan. The responder waits
5 ms and answers all three probes. Neither timestamp includes rendering.
The native benchmark alternates the original and indexed lookup using the
same valid request after 100 warmups. It uses a GNU Rust test build with
debug symbols off and the library built as rlib. It excludes IPC and
transport. The packet benchmarks start after socket handshakes and use the
parent process performance clock. Warm connect includes the wait for the
next simulator publication, which limits the overall gain. Synthetic camera
bytes exercise transport and extraction only.

To reproduce from Studio, run the following with the bridge test dependencies
installed and a separate checkout of the original connector at a2076c4.

```sh
bun run test:rust --bin VulcanStudio benchmark_first_candidate -- --ignored --nocapture
bun run test:rust --bin VulcanStudio benchmark_dispatch_lookup -- --ignored --nocapture
python tests/robot_bridge/benchmark_wake.py /path/to/original-studio
```

In a separate run of `benchmark_connector.py`, all 100 cold and 100 warm
connections succeeded (p95 187.947 and 30.888 ms). All 40,000 paced drive
and release pairs passed across both protocols and frame sizes. Profile
worker response p95 was 0.322 ms with tiny frames and 0.314 ms with 512 KiB
frames. The latter was slower than the historical 0.229 ms below. These
separate runs do not demonstrate a consistent drive dispatch improvement.

## Original connector baseline and limits

Run `bun run test`, `bun run test:robot-bridge` and the native workspace
tests. With the bridge test dependencies installed, run
`python tests/robot_bridge/benchmark_connector.py`. It starts a simulator
on this machine and uses no real devices. Keep the simulator on an isolated
test network. Cold includes worker process launch. Warm reopens sockets using
the running worker. Both wait for fresh telemetry. Neither includes discovery,
installation, model time or painting the UI.

Windows 11 x64, AMD Family 26 Model 68, local simulation. Values in ms.

| Measurement | Successful / attempted | p95 | p99 |
| --- | ---: | ---: | ---: |
| Cold connection | 100 / 100 | 204.329 | 207.743 |
| Warm connection | 100 / 100 | 46.026 | 61.774 |
| Legacy worker response, tiny frame | 10000 / 10000 | 0.257 | 0.340 |
| Profile worker response, tiny frame | 10000 / 10000 | 0.346 | 0.478 |
| Profile simulator receipt, tiny frame | 10000 / 10000 | 0.424 | 0.566 |
| Legacy worker response, 512 KiB frames | 10000 / 10000 | 0.258 | 0.335 |
| Profile worker response, 512 KiB frames | 10000 / 10000 | 0.229 | 0.313 |
| Profile simulator receipt, 512 KiB frames | 10000 / 10000 | 0.390 | 0.619 |

The benchmark uses serialized drive and release requests, waits for each
simulated receipt and pauses 1 ms before the next pair. Frame cadence is
approximately 15 ms. Frames are synthetic byte payloads. The simulator parses
protobuf but does not run the physical controller. An earlier unpaced flood
with a slow reader failed 6,462 of 10,000 profiled submissions with tiny frames
and 6,465 with large frames. The bounded transport rejects overload. Never
retry queued motion. These measurements do not establish a hardware SLA.

Still to validate separately are discovery to first UI paint, actual native
end-to-end overhead, wired and Wi-Fi acknowledgements, real video saturation,
packet loss, an independent driver and supervised physical stop behavior.
USB and serial adapters, arbitrary joint layouts and authenticated device
attestation are outside this first adapter.
