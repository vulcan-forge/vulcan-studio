# Universal Robot Connector v1

The [Vulcan SDK client](https://github.com/vulcan-forge/vulcan-sdk/tree/main/crates/vulcan-client)
connects Studio to protocol 3 hosts. The optional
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
readiness separately on each observation. The [Studio TypeScript adapters](../packages/sdk) export
`validateProfile` and `robotAccess`. The kiosk vendors connector.ts verbatim to support offline builds.

## Control lifecycle

1. Studio validates a profile on the first observation and caches the
   binding. Each sample narrows the available operations with readiness and
   control.studio_parts. Camera payloads stay out of control requests.
2. On LAN-enabled native Sourccey, human-initiated Start in Studio uses
   pinned SSH to verify kiosk readiness and request all installed parts for
   the current boot and session. An empty grant on an idle host triggers
   this readiness check. An empty grant on a running host stays read-only.
   Studio enables fresh manual input once the SDK reports granted parts
   ready. Stop before changing grants. The kiosk can grant a subset. Other
   LAN peers can use these grants, so use an isolated LAN.
3. Each profiled motion command carries the colon-joined device, boot and
   revision, a new 16-byte command ID and the existing 300 ms deadline. The
   host rejects foreign or duplicate motion and independently checks claims,
   expiry and access. Emergency stop remains independent. A send result does
   not prove acceptance or physical completion.

Old protocol 3 hosts without a profile retain their existing behavior. They
do not gain these identity and grant checks. Profiled shared kiosk sessions
require bound LAN commands. A legacy client cannot acquire such a lease.

## Native LAN control and observations

On the default LAN ports, Studio reads bounded, single-part protocol 3
observations from the existing ZeroMQ PUSH endpoint on TCP 5556. The Rust
reader uses ZMTP 3.0 NULL and rejects oversized messages before reserving
payload memory. With `capabilities.native_control_v1`, the current profile
binds a separate TCP 5560 connection. This requires LAN and LAN control
enabled on Kiosk. No new tool, permission or control grant is implied.
The owner thread on Kiosk still checks each operation. Time spent waiting
for its reply is measured on the desktop.

A fresh observation after handshake is required. A 750 ms sample gap, lost
command connection or expired receipt retires the session. Reconnect uses
a new epoch and fresh feedback, with a retry delay from 200 ms to 3 s.
A changed identity requires manual reconnection. Commands are never
replayed. On standard ports the first observation selects the transport.
When the host lacks native control, the Rust compatibility adapter retains
that socket and verifies the initial profile. A failed probe ends the attempt.
Custom ports use the Rust ZMTP adapter directly. A failed native command
cannot change transports. Neither path launches a Python process.

## Native camera stream

On the standard 5555/5556 LAN ports the Kiosk can advertise
`telemetry.capabilities.native_camera_v1` alongside the existing verified
profile. Studio opens TCP 5559 on the same private IPv4 address. There is
one camera connection per robot. No tool or webview supplies a socket
endpoint. Use the same trusted LAN as protocol 3. The connector binding
detects mismatches and restarts but does not authenticate a network peer.

The desktop sends a bounded ASCII line with the negotiated binding,
rates, a strictly increasing decimal nonce and a newline. For example

    device:boot:revision preview front_left:12,wrist_left:3 1
    device:boot:revision preview - 2

A dash requests no JPEGs. Studio renews every 750 ms, and a read after idle
wakes the sender immediately. Hidden tiles stop renewing individual rates.
The host acknowledges each nonce with an empty batch. On handoff it sets
`telemetry.native_camera_active` on the ordinary observation channel.
Camera bytes now go to Rust alone. The control and observation
channels stay on their negotiated transport. A disconnected or expired stream returns to protocol 3. A changed
binding, epoch, or unhealthy sensor invalidates the corresponding frames.

The native sender omits unrequested cameras. Legacy subscriptions target
at least three original frames per second per requested camera. When the
host advertises both `adaptive: true` and `onDemand: true`, Studio opts
into a single rate budget per camera with `photos=0`. For a pending still
it sends a decimal bitmask after the quality suffix.

    device:boot:revision preview front_left:12,wrist_left:3 avc=0 adaptive=1 photos=1 7

Bits 0 through 4 select front left, front bottom, front right, wrist left
and wrist right. Only subscribed cameras can be selected. The next full
capture for a selected camera includes the JPEG body even on an exact
repeat. Kiosk clears that bit after delivery. Studio coalesces pending
reads per camera for up to 1.2 seconds, reuses an eligible fresh original
and wakes a hidden camera independently. Legacy subscriptions, ordinary
protocol 3 observations and relay readers continue to work independently.

Studio includes `stagesMs` in native binary preview metadata. The three
values are capture to Kiosk send preparation, estimated body delivery
and local queue time in milliseconds. The viewer adds estimated IPC,
decode and draw, and paint wait when diagnostics are open. See the
[benchmark instructions](studio-guide.md#run-a-five-camera-benchmark).

On updated Kiosks, each requested camera wakes the native publisher on
capture. The LAN observation path renews a 500 ms presence lease. Each
feed has its own rate budget and only its newest pending capture is kept.
When several images are ready together, higher requested FPS goes first.
Ties keep their original order. An image already being written is never
interrupted. Studio validates the full directory before reading bodies,
then publishes each validated image immediately, even if another body is
still arriving. This also works with older senders in their original order.

If a 1.2-second native read times out and no healthy requested camera has
a recent image, Studio retires that camera connection. It waits for the
host to confirm the return to ordinary observations before using fallback
images. The native retry cooldown is five seconds. A healthy sibling keeps
the shared connection open while the affected tile retries.

Each batch starts with a four-byte big-endian header length (1 to 4096),
then UTF-8 JSON and the JPEG bytes in listed order. The header carries
`binding`, `nonce`, `receivedMs`, `sentMs` and `frames`. Each of up to five
unique built-in camera names has `name`, `capturedMs`, `preview` and `bytes`
(4 to 1 MiB). Only a full-size JPEG can replace the snapshot slot.
Reduced previews retain the original capture time. No motor action or
permission grant is accepted on this connection.

Timestamps use a common monotonic clock on the Kiosk. Studio subtracts
host processing from each acknowledgement round trip and estimates the
clock offset using half the remaining delay, favoring recent low-delay
samples. It includes two milliseconds for timestamp rounding in its
uncertainty estimate. Frames that might be 500 ms old are rejected.
The desktop retains only the latest sample plus a fresh original per
camera. Capture IDs and image IDs are separate so repeated bytes can
refresh an observation without another image decode.

### Congestion feedback

Studio uses existing camera renewals, batch delivery and native control
receipts on each robot connection. It subtracts reported host processing
time from round trips. A slow command can reduce camera demand even when
camera delivery looks healthy. The control task records its peak delay in
an atomic counter and the existing health report consumes it. The camera
task adjusts the subscription on TCP 5559. No extra control messages or
periodic probes are sent.

A delayed sample reduces the budget. A severe delay can apply the lowest
budget immediately. Recovery requires clean camera acknowledgments, with
at least two seconds between increases. The original display targets
stay intact. Quiet or hidden tiles receive no extra demand. An active
H.264 feed retains an 8 FPS minimum requested rate to avoid encoder restarts.
Under moderate network pressure a single JPEG feed requesting at least
12 FPS can retain 12 FPS if its latest reduced frame is under 250 ms old
and at most 12 KiB. A pending photo, active video encoder, severe delay
or control slowdown disables this allowance. Following a control slowdown
it stays disabled until the normal budget returns.
The optional binary preview field `networkFps` reports the lower requested
rate. It is absent at normal rates. The Kiosk can still send original JPEGs
for snapshots and apply its own bandwidth controls.

### Adaptive previews and JPEG repeats

After a Kiosk advertises `adaptive: true`, Studio can append a quality
request after the optional AVC selection and before the nonce.

    device:boot:revision preview front_left:12,wrist_left:3 avc=0 adaptive=1 7

| Profile | Preview resolution | H.264 target | H.264 maximum |
| --- | --- | --- | --- |
| 0 | 320 × 240 | 400 kbit/s | 600 kbit/s |
| 1 | 240 × 180 | 240 kbit/s | 360 kbit/s |
| 2 | 160 × 120 | 120 kbit/s | 180 kbit/s |

Studio uses the existing delay levels and recovery windows. Kiosk can
select a smaller profile under local send pressure. The settings apply
to supplemental previews. Original JPEGs for photos keep their resolution.
A profile change launches a replacement off the socket thread with
a three-second cooldown. The old profile continues until the replacement
process launches. The new chain starts with a keyframe. Failed encoders
fall back to JPEG with retries on renewals after 1, 2, 4, 8 and then 16
seconds. A failed raw path retries with MJPEG for that connection. On an active first subscription, Studio can
request the advertised capabilities immediately after the first reply.

The same opt-in allows a full JPEG identical to the preceding original on
that camera to carry `bytes: 0` and `repeatMs` identifying the previous
capture. The new capture still has its own timestamp. Studio requires an
exact reference to the cached original and checks freshness as usual. A
missing reference is skipped until a full image arrives. Kiosk resends
the full body at least once per second when identical samples continue
to arrive at regular intervals. Miniatures and coded video cannot be
repeat references. Older peers exchange ordinary payloads.

### Optional H.264 preview

On port 5559 a Kiosk configured for hardware encoding returns `h264: true`
in its camera acknowledgements. The first request always uses the JPEG
protocol. Only after that acknowledgement and a successful WebCodecs
capability check may Studio append `avc=N` before the nonce, for example

    device:boot:revision preview front_left:12,wrist_left:3 avc=0 7

N is the zero-based camera index in front left, front bottom, front right,
wrist left, wrist right order. Studio chooses one eligible feed with the
highest requested rate, at least 8 FPS. Removing the suffix revokes the
request. A Kiosk without the optional encoder and clients without the
decoder use ordinary JPEGs.

On a Kiosk with a validated hardware encoder and a camera supporting
320 × 240 packed YUYV, `SOURCCEY_H264_RAW_CAMERA=front_left` selects
one raw input for `SOURCCEY_H264_ENCODER`. Use the installed camera name.
Raw capture increases USB traffic. Leave it unset on unverified hardware.
The encoder can consume raw pixels directly, skipping an intermediate
JPEG decode. Studio uses the same protocol in either mode.

For JPEG input the Kiosk supplies planar YUV 4:2:0 to FFmpeg. On verified
Linux hardware, the optional host setting `SOURCCEY_H264_DMABUF=1` allows
a packed YUYV feed to share dequeued camera storage with the encoder worker.
This skips the copy into a Rust frame buffer. FFmpeg still reads from a pipe.
The default remains copied capture. Studio needs no additional settings.

With on-demand stills the entire preview budget is available for H.264.
Legacy subscriptions keep three original JPEG slots per second. Every encoded entry has
`preview: true`, the original capture time and a `previousMs` field.
Zero marks a self-contained Annex B IDR with SPS and PPS. Otherwise
`previousMs` names the preceding coded capture, even if a JPEG came
between. Units are limited to 256 KiB. Studio skips broken prediction
chains until the next IDR. If decoding stalls or fails, Studio requests
JPEGs and retries an available decoder after a delay that doubles from
one to 16 seconds. A decoded frame resets the delay.
The desktop IPC representation uses decimal strings for both capture IDs
and previous references. Snapshots and external tools never receive video.

### Test the native path

Compile the Kiosk fixture in its robot directory with
`cargo test --locked --test native_camera --no-run`. Set
`KIOSK_CAMERA_FIXTURE` to the resulting test executable. From Studio run

```sh
bun run test:robot-bridge kiosk_native_camera_loopback -- --ignored --nocapture
```

For an optional codec integration test, build the debug Kiosk fixture
with FFmpeg on PATH, set `KIOSK_AVC_FIXTURE=1` for the same Studio command
and use an FFmpeg build with libx264. This substitutes a synthetic
software encoder on the test host. Run `bun run test:camera-renderer`
to exercise browser decoding, missing references and IDR recovery when
the browser supports H.264 encoding and decoding.

This opt-in test uses a random loopback port, five synthetic sources and
the Rust camera client. The reported capture-to-reply time excludes
hardware capture, Wi-Fi and rendering. Use Camera performance for the
live desktop measurement.

To measure command acknowledgments during camera playback, also compile
the Kiosk control fixture with
`cargo test --locked --test native_control --no-run`. Set `KIOSK_CONTROL_FIXTURE` to its executable and
`KIOSK_CONTROL_LOAD=1`. Keep the camera fixture environment above.
Run both simulated clients concurrently from Studio.

```sh
bun run test:robot-bridge -- --ignored --nocapture --test-threads=2 kiosk_native_camera_loopback kiosk_native_control_loopback
```

The 120 alternating drive and release samples measure socket write through
receipt, with separate mock Kiosk processes on the same computer. The
measurement excludes user input, rendering, real motor work and LAN delays.
The tests report quantiles without enforcing a machine-specific speed target.

One Windows debug build produced the following loopback measurements.
All 360 requests received acknowledgment. Each row is a single run.

| Simulated workload | Command p50 (ms) | Command p95 (ms) | Command p99 (ms) | Priority feed capture to Rust reply p95 (ms) |
| --- | ---: | ---: | ---: | ---: |
| Control only | 0.369 | 0.463 | 0.483 | n/a |
| Five JPEG feeds | 0.390 | 0.516 | 0.553 | 1.3 |
| Five feeds with H.264 on one and a separate protocol 3 fixture | 0.316 | 0.440 | 0.455 | 9.7 |

The last run used libx264 in software for 26 of the 36 priority frames.
The other ten were JPEGs. These are small local samples with different
workloads. They do not establish a codec advantage or a production latency
target. Before enabling a hardware encoder, compare bandwidth, CPU, frame
age, command latency and recovery on the intended Kiosk and network.

#### Direct input and congestion checks

The standard Studio Rust suite includes
`lag_reduces_the_wire_rates_then_restores_original_demand`. The loopback
peer delays one acknowledgment by 95 ms and checks subsequent subscription
requests and binary replies. In a local test, requested rates changed from
15/5/5/5/5 to 10/4/4/4/4 FPS and then returned to the original values.
The Kiosk still controls its actual encoder and publication cadence.

For the direct input fixture, set both `KIOSK_AVC_FIXTURE=1` and
`SOURCCEY_H264_RAW_CAMERA=front_left`. Remove the latter to compare
JPEG input and remove both to measure plain JPEG. For faster host codec
code while retaining the debug-only software encoder, build the Kiosk
camera test executable in its robot directory with

```sh
cargo test --locked --test native_camera --no-run --config profile.test.package.sourccey-host.opt-level=3 --config profile.test.package.jpeg-encoder.opt-level=3 --config profile.test.package.zune-jpeg.opt-level=3 --config profile.test.package.zune-core.opt-level=3
```

Before on-demand stills, the following tests used five streams, 120 commands and
the protocol 3 fixture running at the same time on Windows. Each run
returned all 120 acknowledgments and 36 priority frames in three seconds.
Both video runs delivered 26 H.264 frames and ten JPEGs on that feed.

| Priority feed | Command round trip p95 (ms) | Capture to Rust reply p95 (ms) |
| --- | ---: | ---: |
| JPEG | 0.391 | 0.8 |
| JPEG into software H.264 | 0.382 | 1.6 |
| Packed YUYV into software H.264 | 0.411 | 2.5 |

These synthetic sources use alternating solid colors and in-memory frames.
Raw mode also produces original JPEGs for snapshots. The test excludes
camera capture, USB, physical hardware encoding, Wi-Fi and display time.
Retain MJPEG capture unless a measurement on the target equipment supports
switching. To benchmark the browser separately, set `CAMERA_RENDER_BENCH=1`
and run `bun run test:camera-renderer`. It measures JPEG decode through
submission to the browser, excluding display refresh.

Run `bun run test:robot-bridge` for the Rust loopback suite. It uses ephemeral
ports and independent protocol 3 test types. The [Kiosk source check](../tests/kiosk-compat/README.md)
also exercises the actual host action decoder, connector and observation encoder.

## Legacy LAN preview rates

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

## Connector performance

Use the [Studio benchmark guide](studio-performance.md) to measure local
dispatch overhead. To time SDK discovery and command lookup, run the
following tests from the Studio checkout.

```sh
bun run test:robot-bridge benchmark_first_candidate -- --ignored --nocapture
bun run test:rust --bin VulcanStudio benchmark_dispatch_lookup -- --ignored --nocapture
```

## Historical Python worker measurements

The remaining measurements describe earlier builds before the Rust migration.

Studio now publishes LAN candidates during the scan and keeps listening for
late replies. The kiosk reads optional package metadata in the background.
The earlier worker polled the ZeroMQ monitors, observation sockets and a coalesced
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

In a separate run of `benchmark_connector.py`, all 100 cold and 100 warm
connections succeeded (p95 187.947 and 30.888 ms). All 40,000 paced drive
and release pairs passed across both protocols and frame sizes. Profile
worker response p95 was 0.322 ms with tiny frames and 0.314 ms with 512 KiB
frames. The latter was slower than the historical 0.229 ms below. These
separate runs do not demonstrate a consistent drive dispatch improvement.

## Original connector baseline and limits

The retired simulator used a separate Python worker. Cold includes worker
process launch. Warm reopens sockets using the running worker. Both wait
for fresh telemetry. Neither includes discovery, installation, model time
or painting the UI.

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
