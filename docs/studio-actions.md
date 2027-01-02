# Control Studio from an agent

The desktop app registers Studio actions automatically on the built-in MCP
server and the authenticated HTTP tool API. Both use the same permissions,
argument validation and dispatch. Use **Settings → Robot connections → Agent
access** to authorize an external client. See [connection setup](app-tools.md).
No additional server, browser extension or per-tool configuration is needed.

## Chat controls

Open **Settings → Tools** to manage robot tools for the active chat. They
default to on for a connected robot. Camera, audio and motion permissions
still have separate checks. The plus button attaches one UTF-8 text or code
file of up to 4,000 characters. Studio sends the attachment only on submission
and disables robot tools for that turn.

On a LAN-enabled native Sourccey, configure **Settings → Robot SSH** once.
When the robot is idle, Studio checks its identity, startup readiness and LAN
setting through the verified SSH connection. **Start** requests motor actions
and access to all installed parts for this session. Other clients on the same
LAN may be able to control those parts. Use a trusted, isolated network.
To share fewer parts, start at the kiosk with an explicit selection.
Studio respects existing sessions. Stop, faults and loss of fresh observations
still interrupt control. Agents cannot grant access or start motors through chat.

The sidebar shows the selected IP. Drag the edge to resize it or double-click
to reset. **Controls** includes live cameras, LiDAR and Images. **Settings**
contains Calibration, QA, Teleoperator, Logs and Robot SSH. **Status** can
read speaker and microphone presence through the saved SSH connection if
telemetry omits either. This read never records, plays audio or changes permissions.

Microphone selection and recording are human-controlled. With a robot connected,
the robot icon defaults to conversation. The microphone icon uses the computer
for draft-only dictation. Neither input starts recording on connection. The
computer recording is limited to 20 seconds and transcribed locally with Whisper.

## Pick the right client

- **Connected desktop chat.** Codex and Claude Code receive temporary tools
  when robot tools are enabled. With a verified, selected local robot, a
  turn can create a mission and assign work to that robot in the same turn.
  The assignment is a plan. Check the Missions panel for the record. A
  camera-only turn stays camera-only. Other connectors retain their existing
  structured requests.
- **External desktop client.** Start with `robots:read`. This includes the
  active view, robot inventory, fleet membership and simulator status. Use
  `workspace:control` only for a trusted operator. It can edit missions,
  control the simulator and call existing privileged physical tools.
  This token is powerful. Revoke it when finished.
- **Standalone web preview.** The simulator and task board run locally.
  Browser tabs do not host a remote-control server. The private hosted
  Vulcan App has its own relay and access controls.

## Try two robots without hardware

Open **Try Sourccey simulator**. Click **+ Robot** to add a second unit.
Select a robot and use **Go to…** to pick a room. Switch robots and give the
other one a different destination. **Missions** opens the session board.
The virtual fleet is called **Simulation**. The home supports four units.
A blocked route can be retried after clearing its path. **Stop all** cancels
navigation and manual holds. Resetting the home clears simulated assignments.

For an authorized external agent, try this prompt.

> Open the home simulator. Create a mission called Room check. Use two
> simulated robots. Assign the first to the Office and the second to the
> Bedroom. Send each through the doors, then check their reported rooms and
> state. Mark each task complete only after its robot arrives. Tell me about
> any blocked route. Do not operate physical hardware.

### Example tool sequence

Use `tools/list` or `GET /api/v1/tools` to discover the caller's schema.
Each example object below is the body for `POST /api/v1/tools/call` or
the `params` of an MCP `tools/call`. Use the actual returned IDs. Begin on
a fresh home with one virtual robot. The virtual coordinates use meters.

```jsonl
{"name":"simulation_spawn_robot","arguments":{"room":"Kitchen"}}
{"name":"robots_list","arguments":{}}
{"name":"missions_create","arguments":{"title":"Room check"}}
{"name":"missions_delegate","arguments":{"mission_id":"<id>","robot_id":"sim-1","task":"Visit Office","capability":"navigation"}}
{"name":"missions_delegate","arguments":{"mission_id":"<id>","robot_id":"sim-2","task":"Visit Bedroom","capability":"navigation"}}
{"name":"simulation_navigate","arguments":{"robot_id":"sim-1","room":"Office"}}
{"name":"simulation_navigate","arguments":{"robot_id":"sim-2","room":"Bedroom"}}
{"name":"simulation_get_status","arguments":{}}
```

Wait for the expected room and an idle state. If blocked, report it and
leave the task open. After verifying arrival, use `missions_complete_task`
with `mission_id`, `task_id` and an optional `result`. A result is an
agent or operator report. The simulator does not inspect camera content.

## Tool coverage

| Goal | Tools |
| --- | --- |
| Active view and SDK inventory | `studio_get_status`, `robots_list` |
| Robot discovery and observations | `discover_robots`, `get_robot_status`, `get_robot_capabilities`, `get_robot_observations`, `get_robot_camera` |
| Planning and reporting | `missions_create`, `missions_list`, `missions_get`, `missions_delegate`, `missions_complete_task` |
| Plan lifecycle | `missions_pause`, `missions_resume`, `missions_cancel` |
| Fleet membership, assignment and stop | `fleet_get_status`, `fleet_assign_task`, `fleet_stop` |
| Simulator | `studio_open_simulator`, `simulation_load_environment`, `simulation_get_status`, `simulation_spawn_robot`, `simulation_select_robot`, `simulation_navigate`, `simulation_stop`, `simulation_reset` |
| Existing desktop services | [Panels, settings, packages, models, teleoperation, speech, SLAM, datasets and updates](app-tools.md) |

For a full camera snapshot, omit `if_frame_id`. For a live desktop preview,
start `get_robot_camera` with `if_frame_id` set to `"initial"` and pass back
the last displayed `frameId` for that robot and camera. A fresh, identical
image can return `unchanged: true` with a new observation time and no JPEG.
Discard the ID on errors or when the image is no longer available. This
optimization does not apply to image-only grants or saved snapshots.

The desktop owner’s live preview carries JPEG or H.264 as binary data. The
registry still returns base64 for tool calls, still photos and approved
snapshots. The binary channel is unavailable to agents and uses the same
camera schema, connected robot and freshness checks. A single live
viewer advancing through H.264 samples can take ownership of the receive
buffer for its binary reply. Shared frames stay immutable. Full-size
JPEGs remain available for still photos and approved snapshots.

Desktop drive, release, stop and joint operations use the authenticated
registry directly from native IPC. The same schemas, target checks and
permissions apply as on the HTTP path. The [Control latency panel](robot-control.md#control-latency)
is local to the operator. Agents cannot generate test motion or poll this
panel through diagnostics. A control receipt measures an acknowledgment
and does not establish physical movement.

Visible previews start at a target of 4 FPS and adjust to transfer and decode
time, image size and repeated frames. Each feed can reach 15 FPS. The grid
shares a target of 24 FPS and 6 MiB/s of preview payload. In Controls,
pinning one of five visible cameras gives it a target of 12 FPS and the
others 3 FPS each. With Controls open, the equivalent `studio_controls`
arguments are `{"action":"camera","panel":"drive","camera":"front_left"}`.
Use `"camera":"all"` to restore automatic allocation. Omitting `panel` opens the
cameras-only view. When multiple tiles are visible, quiet unpinned views
can drop to 2 FPS to free capacity for active views. Hidden tiles stop
requesting previews. This changes preview scheduling only.

On the native camera link, Studio compares JPEGs on a common 20 × 15
grayscale grid in a Rust background task. The grid covers the same scene
at 320 × 240, 240 × 180 and 160 × 120. It samples at most once
every 450 ms per feed while multiple cameras are requested. Exact repeats
reuse the prior result. After two seconds without a significant change,
the tile can yield bandwidth. The webview skips pixel readback when this
native signal is present. Legacy streams retain local canvas sampling.
These hints affect preview pacing only. Agents receive no new image access.

With a compatible Kiosk, Rust receives camera data over TCP 5559.
The existing observation channel still supplies identity, motor state and
camera health. Each visible tile has one pending read. For timed native
frames Studio can start waiting after 40% of the frame period to absorb
capture jitter. Local decode and byte limits still apply. The read waits
for a newer capture and returns the latest available sample. A new sample with identical
pixels can advance the clock without sending a second JPEG to the webview.
After demand expires, the native connection stays open with JPEGs paused.
A still request can wake the stream independently of the camera grid.
On compatible Kiosks, approved reads can share a fresh original or one
pending full-size JPEG request. The request preserves the operator's
video priority and existing camera, session and freshness checks.
The 30-second five-camera benchmark and stage percentiles are local
viewer diagnostics. They depend on visible tiles and webview paint
callbacks, so tools cannot start them or read their reports. The viewer
can cancel the run or close the panel. No image grant is created.

Studio uses existing acknowledgment timings to reduce the requested
preview rates for a congested robot. Compatible Kiosks can also reduce
[preview resolution and video bitrate](universal-connector.md#adaptive-previews-and-jpeg-repeats)
and omit repeated JPEG bodies on the LAN. This changes no control deadlines,
permissions or photo requirements. The Camera performance panel reports
per-feed network caps, local traffic, rendering path, decode timing and
estimated capture-to-display latency. Tile health, renderer and retry
counts stay in the local view. Agents can read sensor health through
`get_robot_observations` but cannot inspect a viewer’s pixels or drive
its decoder or retry loop through the diagnostics panel. See the [Studio guide](studio-guide.md#camera-performance).
The desktop rejects expired frames and checks freshness again after decode.
The full-size image has its own 500 ms lifetime. Only full-size frames can
satisfy photos, tool reads and approved snapshots. The cloud relay is unchanged.

The [Universal Robot Connector](universal-connector.md#native-camera-stream)
negotiates the native path on default LAN ports. Older hosts and custom ports
retain protocol 3 observations and the existing timed preview requests.
Kiosks advertising only `preview_v1` can still accept rate hints on TCP 5558.
If neither option is available, Studio adjusts local pacing only.
Use one viewer on a trusted LAN. Do not attach an independent legacy recorder
to the same observation socket.

The simulator must be open for virtual actions. If using `studio_open_simulator`,
disconnect physical robots first and check `studio_get_status` after navigation.
Only the built-in `home` environment can be loaded. The desktop and simulator
have separate, in-memory boards with up to 32 missions and 64 tasks each.
Assignments require connected targets and any requested declared capability.
A fleet assignment validates every member before recording any tasks.

**Pausing or cancelling a plan does not stop motion.** Use `fleet_stop`
with the fleet name or the appropriate robot stop control. A physical fleet
stop requests stops from each member and reports unconfirmed attempts.
Always verify physical state independently. Retain access to hardware stops.
A timeout leaves the outcome uncertain. Read state before retrying.

## Add a tool

1. Read [AGENTS.md](../AGENTS.md). Use the [adapter SDK](../packages/sdk)
   to declare hardware features. Use an existing primitive when one fits.
2. For view-owned actions, edit [the catalog](../src/workspace/agent-tools.json).
   Each tool has one unique underscore name, a view (`workspace`, `simulator`,
   `both`), access (`read` or `control`), description and argument names.
   Fields are bounded strings or enums. Native Rust builds schemas once.
3. Add a typed handler to [studio-actions.ts](../src/workspace/lib/studio-actions.ts)
   and call the same underlying operation from the UI. Keep native services
   and control loops in Rust or their device drivers. Authorize at execution.
4. Exercise the new handler in `tests/frontend/studio-actions.test.ts`.
   Test rejected arguments and wrong targets as well as the success case.
   The test compares exercised tools against the whole catalog.
   Add any UI integration checks to `tests/workspace/agent-surface.test.mjs`.
   Changes to turn grants require separate registry tests.

The native channel has bounded pending requests, expiring IDs and separate
capacity for stop requests. It carries commands and compact replies.
For supported Kiosks, the Rust session owns telemetry, the dedicated
command socket and motor renewals. Camera traffic uses a separate connection.
The desktop control shortcut still verifies the window, target, authorization
and operation limits before dispatch. No browser polling is added.
