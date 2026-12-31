# Control Studio from an agent

The desktop app registers Studio actions automatically on the built-in MCP
server and the authenticated HTTP tool API. Both use the same permissions,
argument validation and dispatch. Use **Settings → Robot connections → Agent
access** to authorize an external client. See [connection setup](app-tools.md).
No additional server, browser extension or per-tool configuration is needed.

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

The desktop owner's live preview carries the JPEG as binary data. The
registry still returns base64 for tool calls, still photos and approved
snapshots. The binary channel is unavailable to agents and uses the same
camera schema, connected robot and freshness checks.

Visible previews start at a target of 4 FPS and adjust to transfer and decode
time, image size and repeated frames. Each feed can reach 15 FPS. The grid
shares a target of 24 FPS and 6 MiB/s of preview payload. In Controls,
pinning one of five visible cameras gives it a target of 12 FPS and the
others 3 FPS each. With Controls open, the equivalent `studio_controls`
arguments are `{"action":"camera","panel":"drive","camera":"front_left"}`.
Use `"camera":"all"` to restore equal shares. Omitting `panel` opens the
cameras-only view. Hidden tiles stop requesting previews.

The bridge drains queued observations before answering live preview reads.
Desktop previews screen out regressing timestamps and frames aged 500 ms
or more before decode and again before display. The Camera performance panel
reports local traffic and display timing. See [Studio guide](studio-guide.md#camera-performance).

On default LAN ports, Sourccey Kiosk advertises `capabilities.preview_v1` when
its dedicated preview socket (TCP 5558) is available. The Universal Robot
Connector binds rate requests to the verified device, boot and revision.
The desktop sends at most one request per second. Hidden feeds fall back to
the full-size baseline. Without renewal the host returns to normal after two
seconds. Preview requests never use the action socket. Older hosts and custom
ports retain local pacing only. This is a single-viewer mode for a trusted
LAN. Do not attach a separate legacy recorder to that observation socket.

The host staggers originals at a target of 5 FPS per camera. Under bandwidth
pressure that target becomes 4 FPS, with extra previews at 75% size per axis
and JPEG quality up to 32, or 50% and quality up to 24. Only these extra LAN
images may be resized. The bridge retains the latest full image with its own
500 ms expiry for photos and tool reads. Reads needing originals suspend rate
renewals. The relay and sensor capture settings are unchanged.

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
Telemetry streams, camera frames and motor renewals stay on their original
transports. No browser polling is added by the command channel.
