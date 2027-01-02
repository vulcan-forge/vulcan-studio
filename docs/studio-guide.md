# Vulcan Studio guide

[Quick start](../README.md) · [Connections](#connections-and-discovery) · [Packages](#packages) · [Checks](#checks)

## Optional setup and troubleshooting

Follow the [Bun setup steps](../README.md#install-with-an-agent) for a native build.
Run `bun run setup:dev` from the repository root to check the toolchain,
create a missing `.env` from `.env.example` and install the locked Bun packages.
The Rust assistant expects Rust and Bun to be installed. Install OS packages
separately. It leaves system limits unchanged and reports low Linux watch limits.
Use `bun run setup:check` for checks only. The PowerShell and shell wrappers
under `scripts/setup` accept `--check` or `--launch`.

`bun run dev` previews the frontend. Native IPC, LAN discovery, and package
installation require Tauri. The packaged app is a static frontend and native Rust
executable; there is no Node.js server to install or launch.

Use `bun tauri dev --no-watch` for a desktop smoke test on Linux hosts with low
inotify limits. The UI still hot reloads; Rust changes require restarting Tauri.
To reuse a frontend already running on another port, set its exact address:

```sh
bun tauri dev --no-watch --config '{"build":{"beforeDevCommand":"","devUrl":"http://127.0.0.1:3030"}}'
```

### Fix a failed launch

```text
In my Vulcan Studio checkout, run bun run setup:check and reproduce the
startup failure. Find the first failing command and explain the cause.
Keep secrets out of logs. Ask before changing system settings or project
files. Retry the failed step and tell me whether the native app starts.
```

## Connections and discovery

The Rust process embeds the desktop agent adapters and robot registry. It starts a
private loopback relay on an available port and keeps workspace credentials in
process memory. The frontend uses Tauri IPC for API calls. WebSocket connections
use an authenticated loopback endpoint. No cloud account or external relay is
required to open the app.

Open **Agents** and select **Set up**. **Install** downloads a checksum-pinned client.
For Codex, Grok Build and Google Antigravity, select **Open** to complete provider sign-in
in your browser. Provider terms, availability, usage limits and charges apply.
For Claude Code, set `VULCAN_CLAUDE_API_KEY` in the environment used to start Desktop,
restart the app and choose **Connect**. This uses separately billed Anthropic API access.
Keep the key out of source control, browser storage and chat.

### Codex chat settings

Open the model name in the chat bar to see models reported by the installed Codex client.
Select a model, choose a supported reasoning effort and click **Apply**. **Fast mode**
starts off and appears only on supported models. Enabling it can increase plan usage.
Star the selection to use it for new chats. Studio passes these settings for each turn
without editing the Codex configuration file.

### Local models

1. Start a trusted OpenAI-compatible server on IPv4 loopback. The presets are Ollama (11434),
   LM Studio (1234), llama.cpp (8080), vLLM (8000) and SGLang (30000).
   Studio uses unauthenticated `GET /v1/models` and `POST /v1/chat/completions`.
2. Load a compatible model. For [Inkling 2 Mini](https://huggingface.co/thinkingmachines/Inkling-2-Mini),
   use a current llama.cpp build with a compatible GGUF file. Check the license
   and available memory for your specific model.
3. Open **Agents → Local model → Set up**, select the server, choose a model and click
   **Connect model**. Disconnect to change the server or model. Desktop remembers the port
   and model ID and checks availability after restart.
4. Start a chat. All connected providers can propose Studio actions. Codex and
   Claude Code also support native sensor reads. See [Agent activity](app-tools.md)
   for operator review and search.

Desktop chat with a selected native LAN robot uses your provider sign-in and does
not require a Vulcan account or spend Vulcan tasks. The chosen provider receives
the prompt and, with robot tools on, the selected robot’s current state.
A local model server may forward requests to another service.
Web and phone requests always travel through the Vulcan relay and require approval on Desktop.

For metered agent tools, select **Sign in with Vulcan** in the top-right account menu, check the matching code and approve on the website. The allowance is one robot
and 50 successful robot tasks per Vulcan account across linked remote and external clients.
Additional robots or tasks require an active subscription. Access is checked
online. The system credential manager restores your session after restarting. Linux requires an unlocked Secret Service keyring.

Web and phone requests are opt-in. Link the same account on each device, enable
web and phone requests in the account menu, then review the conversation and approve or decline
each request on this desktop. The hosted app relays that conversation and reply.
The desktop keeps the provider login local. The build uses `VULCAN_APP_ORIGIN`
(default `https://app.vulcanrobotics.ai`) and `NEXT_PUBLIC_VULCAN_SITE`
(default `https://vulcanrobotics.ai`). Configure the corresponding Vulcan app
and website access services before testing linked devices.

**Discover robots** scans the desktop LAN using the existing Sourccey discovery
protocol and combines observations with paired bridges. The sidebar shows
the selected robot and its IP. Drag the right edge to resize the sidebar,
or use the arrow keys with the divider focused. When robot controls are open,
drag the left edge of Chat to resize it independently. Double-click either
divider to reset its width. Studio saves both preferences on this computer.

Open **Controls** for live cameras, LiDAR, Images and manual driving.
**Settings** lists Calibration, QA, Teleoperator, Logs and Robot SSH.
Under **Logs**, select **Clear** to clear the displayed history. The robot
retains its logs. **Status** lists hardware and connection details. If the
robot omits audio presence, Studio reads it over verified SSH while Status
is open. This check never opens a microphone or plays a sound.

On a LAN-enabled native Sourccey, save the login in **Robot SSH**. When the
robot is ready and clear, press **Start** to enable actions and grant LAN
control of all installed parts for this session. Other clients on the LAN
can use the same grants. Use an isolated network. To grant a subset, start
the session at the kiosk. Studio uses the current grants on connection.
The default speed is **Medium** (0.9). **Disable** locks manual input.

The [Universal Robot Connector](universal-connector.md) handles Studio LAN
connections in Rust, including older protocol 3 hosts and custom ports.
Connection, camera preview and manual control work without Python or uv.
Kiosks advertising native control on the standard ports provide command
receipts. With older hosts, check feedback after sending a command.
See [Start and Stop timing](control-latency.md) for confirmation behavior and
[robot control](robot-control.md) for ownership,
hold/release and channel behavior.

Hold-to-drive base/lift controls and arm-joint steps require fresh observations and advertised
host support for protocol 3, command expiry, and stop. Each command has a deadline.
An acknowledgment confirms acceptance. Verify movement with feedback. If controls are disabled,
select **Enable**. Hold a direction to move. Releasing the button or losing
focus stops the movement. Stop ends the session. Use Start for a new session. Control
owned by another source remains view-only. Stop remains available in the
interface when observations go stale. Check the result because delivery
requires a working command connection.

### Camera performance

In **Controls**, use the pin on a camera tile to give that view more frames.
Pin it again to return to automatic allocation. With five active views the
pinned camera targets 12 FPS and the other four start at 3 FPS each. Actual rates
depend on scene changes, the connection and how fast Studio decodes each frame.
Sourccey Kiosk with the updated Universal Robot Connector can also reduce
Wi-Fi traffic and lower preview resolution during congestion. Photos still
require a fresh full-size image.

On supported Kiosks, Studio waits for a new camera sample and requests the
next one after finishing the current image. Hidden tiles stop requesting
frames. Older hosts and browser previews keep their existing timed updates.

With multiple visible feeds, Studio compares small 16 × 12 samples of the
decoded images locally, at most once every 450 ms per unpinned view. Two
seconds of little change reduces that view’s target to 2 FPS. Other active
views can use the freed capacity. A detected change returns the view to
normal allocation. Pin a camera when small or brief movements matter.
This heuristic can miss subtle motion. It never controls robot actions.

If a network delay starts to affect control or camera delivery, Studio
reduces the preview rates for that robot. It gives the high-rate camera
priority and raises rates gradually after the link recovers. Look for
**Network cap** under **Target FPS**. The cap is a request to Kiosk.
The actual display rate also depends on the camera, the scene and the
desktop. A still photo still requires an original image.

On compatible desktops, Studio draws decoded frames directly onto each
camera canvas. Other paths use a shared WebGL 2 surface, bitmap decoding
or an image element. **Renderer** identifies the active path. The operating
system and WebView choose how much of the work runs on the GPU.

A compatible Kiosk can encode one high-rate camera in H.264. Pin a view
to prioritize it. Studio prefers hardware video decoding when available.
On coded frames, **Renderer** shows **Direct · H.264** or **WebGL · H.264**.
With on-demand support, Studio requests a fresh full-size JPEG only when a
photo needs one. Older hosts continue to interleave JPEGs. If the encoder
fails, Kiosk can deliver JPEGs while it retries video automatically.
The optional raw capture mode requires a compatible Kiosk camera and
encoder. See the [connector guide](universal-connector.md#optional-h264-preview).

A tile marks its last image stale after 1.2 seconds without a successful
update. Failed live reads retry with increasing delays of about 250 ms
to 4 seconds. Recovery only concerns the camera stream. Robot controls,
approvals and ownership are unchanged.

Open **Controls → Camera performance** while a live preview is visible.
The panel samples once per second and keeps the last five intervals.
Collapsing the panel or hiding Studio stops sampling and clears the counters.
Opening it adds no camera requests. The counters stay local and hold no images.

| Metric | What it measures |
| --- | --- |
| Camera | Live includes repeated observations. Stalled means the last observation is at least 1.2 seconds old. Retrying follows a skipped or failed read. |
| Target FPS | Requested rate and priority. A temporary network cap appears below the target when Studio requests a lower rate. |
| Renderer | Direct canvas, shared WebGL, or standard image presentation. The label describes the API and cannot confirm hardware decoding. |
| Recoveries | Successful updates after one or more skips or errors since monitoring this visible tile began. |
| FPS | New images displayed per second. A stationary feed can show 0 FPS while continuing to report fresh observations. |
| KiB/s | Preview image payload received by the UI, excluding metadata. This measures the local preview transfer. The robot may send more data over Wi-Fi. |
| P95 latency | Estimated time from Kiosk capture to the first paint opportunity after Studio decodes the image. 95% of sampled new frames were at or below this time. The ± value is the largest clock alignment uncertainty in the window. A dash means no timed images were available. |
| Load | Mean transfer and decode time for displayed images. Native waits for the next frame are excluded. |
| Age | Time since the latest accepted observation, including a repeat. Older transports use the desktop bridge timestamp. |
| Repeats | Responses confirming the same image. |
| Skips | Frames the preview deliberately skipped. The preview cannot count losses earlier in the network. |
| Errors | Preview reads or decodes that failed. |

Each stage column shows its own P95 for new images. **Kiosk** covers
capture through preparation for sending. **Delivery** estimates the time
until Studio receives the body. **Queue** measures time until Rust prepares
the reply. **IPC** estimates the transfer into the webview. **Decode + draw**
ends after the renderer updates the tile. **Paint wait** ends at the next
animation frame. Stage percentiles can come from different frames, so use
the separate P95 latency column for the total.

The estimate starts at the camera driver's monotonic timestamp when one
is available. Otherwise it starts when Kiosk dequeues the frame. It ends
at the browser's first paint opportunity. It cannot measure how long the
physical display takes to show the pixels.

#### Run a five-camera benchmark

Connect to a Kiosk using the native camera link. Show all five feeds and
choose the priority camera before opening **Camera performance**. Select
**Run five-camera benchmark** once all five are live. Keep the grid visible
for 30 seconds. **Cancel benchmark**, closing the panel or hiding the
window stops the run. No extra images are requested or saved.

The results show displayed FPS, repeat counts, total successful samples,
largest capture gap, timed frames and P50, P95 and P99 latency per camera.
A gap of 1.2 seconds, an interrupted feed, transport fallback or insufficient
coverage marks the run incomplete. A stationary camera can have fresh
samples with no new paint timings. Expand **Benchmark report** to copy
the local JSON before leaving the panel. Select **Return to live** to
resume the rolling view. For hardware comparisons repeat with the same
priority, lighting, motion and network conditions.

To compare configurations, keep the same cameras visible and use a scene with
continuous movement. Wait five seconds before reading the table. The developer
benchmark below measures only the cost of recording and summarizing 25,000
synthetic updates across five feeds. It reports the median of nine runs.

```powershell
$env:VULCAN_BENCH_PREVIEW = "1"
bun test tests/frontend/preview-metrics.test.ts
Remove-Item Env:VULCAN_BENCH_PREVIEW
```

To check JPEG buffer reuse, run the two Rust benchmarks separately. Each
feeds 500 batches of five changing JPEG payloads through the native receiver,
cache and binary reply builder. The test checks that the first two frames per
camera allocate storage and the remaining 2,490 reuse it. The large case uses
256 KiB per frame, the upper limit for a retained spare. Neither test measures
camera capture, network transport or display time.

```sh
bun run test:robot-bridge benchmark_jpeg_reuse_small -- --ignored --nocapture
bun run test:robot-bridge benchmark_jpeg_reuse_large -- --ignored --nocapture
```

Run `bun run test:camera-renderer` to check color, orientation, resizing, skips,
context loss and fallback in Chromium. This test can exercise the WebGL path
on a software renderer. For customer hardware, check the active graphics
driver and compare capture-to-display estimates in the same scene.

### Teleoperator

Connect a LAN robot and open **Settings → Teleoperator**.
**Manual** mode works without an account or API key. Use the drive pad and
choose **Preview** if you want to see your local camera.

For optional gesture recognition, select **AI gestures** and enter an OpenAI API
key with access to `gpt-6.3-astra`. The native process verifies the model and holds
the key in memory until **Disconnect AI** or app exit. Chat settings stay unchanged.

1. Select a front-facing computer camera and choose **Preview**. Frame one person
   with both hands and the torso visible. Preview is local and mirrored.
2. Edit **Wheel gestures** or clear the field for arms only. Enable **Record locally**
   before starting to save the operator's image, observations and commands.
3. Choose **Start teleoperator**. While running, the app sends unmirrored snapshots
   and gesture instructions to OpenAI with `store: false`. API charges apply.
   Hold each pose until a prediction arrives. The model selects one step per
   prediction. Each arm step changes shoulder lift, elbow flex or gripper by one
   normalized unit. Wheel commands use speed 0.1 for 150 ms.
4. **Stop teleoperator** ends the session. **Stop robot** also sends the host stop.
   Losing focus, closing the panel, stale feedback or camera loss disarms control.
   Sessions end after five minutes. Keep the robot clear of people and obstacles
   and keep the hardware stop accessible. Gesture recognition can make mistakes.

Studio stores settings, robot configuration and model downloads under
`~/.cache/vulcan-studio`. Files in older runtime folders remain untouched.

### Local datasets

The desktop Rust writer exports offline in groups of 32 rows. Studio writes one local
LeRobot v3 episode under `~/.cache/huggingface/lerobot/vulcan-studio/camera-*`.
Studio targets 30 FPS independently of the 4 Hz gesture loop. The default
source is the operator webcam. To record all five robot cameras instead, use
**Teleoperator → AI gestures → Record locally → Use five robot cameras**.
The local webcam still supplies gestures. The five robot views stay on the
native LAN recording path. This option requires an active native desktop
session, all five healthy cameras and Kiosk support for dataset streaming
and shared motor snapshot timestamps. An unsupported session stops
without substituting webcam samples.

Recording requests original JPEGs at capture cadence. It can use more
bandwidth than preview. Each row holds all five views, matched by host
time with at most 30 ms between the earliest and latest capture. This is
software alignment. Sensors are not hardware-triggered. The
`capture_ms.<camera>` columns use the host monotonic clock. Front left
defines the episode timeline. Incomplete sets are discarded. The timing
report includes maximum and P95 capture skew. Studio selects the closest
available Kiosk state snapshot within 50 ms of the group midpoint. Rows
without a match are dropped. `motor_snapshot_ms` timestamps the host
snapshot, which can contain cached sensor readings. `motor_skew_ms` is
signed relative to the midpoint. Actions describe the latest gesture command.
Under sustained congestion compatible hosts reduce the send rate toward
15 or 10 FPS and recover in stages. Image resolution stays unchanged.

**Add H.264 review videos** optionally makes one local MP4 per view after
capture using FFmpeg and ffprobe on PATH. This requires temporary disk space
for another JPEG copy. The complete set goes into `review/` when a supported
hardware encoder succeeds. Check `meta/capture_timing.json` for
`review_encoder` or JPEG-only fallback. MP4 frame numbers correspond to
dataset rows at nominal 30 FPS. Use the original Parquet JPEGs and timestamps
for training and gap analysis.
Slow cameras, encoding or storage can reduce the actual rate. Studio skips
missed frames. Both `timestamp` and `elapsed_seconds` preserve the camera
timeline from the first recorded frame, including gaps. Tools that require
uniform frame intervals may need resampling before training.
Open `meta/capture_timing.json` for measured FPS, duration, the count of
intervals longer than 50 ms and the 95th percentile and longest intervals.
`feedback_age_seconds` measures robot feedback age at ingestion. Native links
use the latest observation, while compatibility links reuse the last control
sample. Each sent target appears on the next recorded frame. Hold frames
use stationary base values and observed joint positions.
Studio buffers up to 16 samples for a temporary disk file, then finalizes
the episode on stop or normal exit.
Force-quitting can lose unfinished data. No dataset is published to the Hub.

### Agent access

Built-in chat receives a temporary read-only MCP credential limited to
12 calls per turn. It can list bridges, discover robots and read status
and logs. The credential is revoked on completion or cancellation. A turn
with successful tool use counts once. Standalone API and MCP calls targeting
a robot count individually. Manual controls and safety actions stay separate.

New agent tokens default to **Full tool access** (`workspace:control`). This covers
robot execution and native package, model, SLAM, connection and update services.
Explicit **Read only** (`robots:read`) tokens retain read-only scope. Full tool
access cannot create/revoke credentials or pair devices.
Robot IDs are resolved inside the authenticated workspace, and tools cannot supply
an arbitrary execution endpoint, shell command, or executable. Robot connections can
create scoped pairing codes and agent tokens; use the local API address shown in
that dialog. Pairings are currently held in memory. The optional bridge command is run from a
Vulcan web-app source checkout on the same desktop; the loopback relay is not
exposed to other computers.

See [App tools, API and MCP](app-tools.md) for the complete integration contract.

## Packages

Open **Settings → Packages**. The versioned catalog at
[packages/catalog.json](../packages/catalog.json) defines package slots and supported
platforms.

- **Whisper Base** provides optional local CPU dictation on Windows x64.
- **Sourccey SLAM:** connect its existing local service, open the map viewer, and
  let owner chat read tracking and map status. The SLAM runtime is managed separately.

Robot Harness is built into Desktop, rather than installed as a package. Its LLM tools summarize robot context, capture exact camera frames, attach suggested points/boxes, and preview routes using the connected SLAM service. Open the Robot Harness section in the robot drawer, or ask a tool-capable model to use it. It never dispatches movement. See [Robot Harness](robot-harness.md).

See [packages/README.md](../packages/README.md) for the extension contract. Unimplemented
packages cannot be installed. Closing the package dialog does not interrupt an
active install; reopening it restores progress.

### Robot audio and dictation

Speaker output and microphone level checks use a verified SSH connection
to the robot's loopback event service on TCP 5557. The account must allow
SSH forwarding to that destination. No public audio port is needed.

On a confirmed Windows dictation request, Studio sends the matching Rust
watchdog over verified SSH to a private temporary directory on the Linux
robot (ARM64 or x86-64). The robot needs an executable temporary directory.
The watchdog checks the event identity and requests Stop on a dropped
connection or two seconds without a request. The shell removes the helper
on exit. Studio processes audio in memory and sends the resulting WAV to
local Whisper. If Stop is unconfirmed, check the robot's microphone status.

### Model downloads

Studio streams model files from Hugging Face in Rust. It pins a revision,
checks each file digest and replaces individual files after verification.
The downloader uses the official service and its own partial files. Python
Hub mirrors, Xet acceleration and old Python partial downloads are not used.

## Simulator controls and development

Drive with WASD or the arrow keys. Z and X turn, Q and E move the lift, and Space stops motion.
Use **Home** for the floor plan, **Follow** for a closer view, or **Eyes** for the robot camera.
**Map** works without WebGL. Reset clears simulator missions and returns to one robot.

The simulator approximates planar motion and body clearance. It does not model forces,
arm contact or hardware timing. See [motion and routing](../src/app/simulator/)
and [agent actions](studio-actions.md). Run `bun test tests/frontend/simulator.test.ts` for motion checks.

The normal build uses the committed `public/sourccey-v11.glb` model. To regenerate
the reduced V1.1 visuals from the original joint hierarchy, use NumPy, SciPy and fast-simplification and run
`python scripts/build/simulator_model.py path/to/V1.1/robot/urdf/Sourccey.urdf`.

## Checks

```sh
bun run lint
bun x tsc --noEmit
bun run build
bun run test
bun run test:setup
bun run test:release
bun run test:workspace-ui
bun run test:camera-renderer
bun run test:robot-bridge
bun run test:recording
bun run test:rust
```

The release publication tests require Python 3. The workspace UI suite uses the built static frontend with mocked native boundaries;
it does not install packages or use a provider key. Install Playwright Chromium or
set `CHROME_PATH` to your browser executable before running browser checks. Rust tests cover the embedded
relay, provider adapters, execution arguments/scopes, package allowlist, checked
process termination, and existing desktop services. The bridge and recording suites resolve
the [pinned SDK](rust-architecture.md) through Cargo. The recording suite
checks the SDK writer, VR adapter and Studio export code. The bridge suite
exercises a local simulated host, including observations, camera bytes, stale-link rejection,
legacy compatibility, command expiry, joint steps, and stopping. Hardware-specific
camera and teleoperation behavior still need validation on a robot.

On Linux, `bun run test:desktop-ui` checks the real compiled Tauri webview and
native IPC, including hydration, package listing, AI connection status, the
authenticated robot WebSocket, dialogs, and LAN discovery. First compile the app
with `bun tauri dev` and keep its frontend server running, then start the matching
`webkit2gtk-driver` test tool in a separate terminal:

```sh
TAURI_WEBVIEW_AUTOMATION=true WebKitWebDriver --host=127.0.0.1 --port=4447
bun run test:desktop-ui
```

`WEBDRIVER_URL` and `TAURI_APP_PATH` override the driver address and compiled
binary. This suite opens its own native window, saves a screenshot to the system
temporary directory, and closes the test window. It does not install optional
packages or send movement commands.

Run `bun run test:recording` to verify the headset protocol and round-trip a
camera recording through the native Rust Parquet writer and reader.

Build individually on each native OS with `bun run build:windows`,
`bun run build:macos`, or `bun run build:linux`. Add `--check` for signing
preflight. Local Windows builds can use SafeNet EV signing. `bun tauri build` selects the same
flow. Frontend exports are reused only after input and output verification;
compiler caches are retained. See [desktop releases](desktop-releases.md)
for tag automation, Windows signing options, signing secrets and update-feed
migration. The **Settings → Updates** dialog shows release notes and download
progress, verifies signatures and requires robot operations to stop before
installation/restart. Generated output, Python environments, datasets, recordings,
installers, and secrets must remain untracked.

Run checks locally during development. The [release workflow](desktop-releases.md)
builds numbered release candidates separately from the stable update feed.
Studio checks for updates automatically and
shows **Review update** when one is available.

## Vulcan Plus

Link the same Vulcan account in the account menu and on each device. Upgrade and manage billing through **Account → Vulcan plan** on the website. Returning to the desktop refreshes usage. Sessions expire after 90 days of inactivity or when revoked under **Account → Devices**. The app checks official CLI login status on startup. Only provider names and the per-device sharing preference are saved in the webview. The subscription survives sign-out. Phone chat can share its task reservation with a paired desktop on the same account. Deploy the matching Vulcan app service first. See `vulcan-app/docs/subscriptions.md`.
