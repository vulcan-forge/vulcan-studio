# Vulcan Studio TypeScript adapters

Declare what your robot supports and read its latest Studio observation.
This MIT TypeScript source package runs in a browser or desktop app with
no runtime dependencies. Import from your checkout with a TS bundler.

The [Vulcan SDK client](https://github.com/vulcan-forge/vulcan-sdk/tree/main/crates/vulcan-client)
owns Studio's LAN sessions. It handles
protocol 3 observations, video, commands and connection recovery. TypeScript
describes supported hardware and presents live data to the UI.

## Add an adapter

For hardware already providing the Studio discovery and observation format,
register an adapter once at app startup. The model must match the value the
device advertises. Names are trimmed and compared case-insensitively.

```ts
import { defineAdapter, studioAdapters } from "./packages/sdk"

const rover = defineAdapter({
  id: "acme-rover",
  models: ["Acme Rover 2", "Acme Rover 2 Pro"],
  capabilities: ["movement", "cameras", "battery", "acme:ranging"],
  cameras: ["front"],
})

const unregister = studioAdapters.register(rover)
// Call unregister() when unloading this integration.
```

Declare only supported capabilities. The standard names are `movement`,
`manipulation`, `cameras`, `navigation`, `audio`, `sensors`, `battery`
and `diagnostics`. Prefix vendor extensions with a namespace such as
`acme:ranging`. Leave out `cameras` and its list for a camera-free robot.
Registration rejects duplicate IDs and overlapping models. Unknown models
return `undefined`. Use `new AdapterRegistry()` for an isolated registry.

## Read a robot

```ts
import { studioAdapters, type Robot, type RobotSample } from "./packages/sdk"

function summarize(robot: Robot, sample: RobotSample | null) {
  const adapter = studioAdapters.resolve(robot)
  if (!adapter) return
  const status = adapter.getStatus(robot, sample)
  return { capabilities: adapter.capabilities, status }
}
```

Sourccey is included. The desktop bridge reports its model as `sourccey`.
Status reads the current snapshot in memory without polling. Pass the latest
sample on each read. An absent or mismatched sample produces a disconnected
status. Stale readings hide battery percentage and available cameras.
Capability declarations describe hardware support. They never confer a
permission, guarantee current availability or establish motor readiness.

For an approved individual view, call
`await adapter.getCamera?.(robot, "front_left", authorizedRead, signal)`.
The caller must verify the grant for the chosen robot and camera, supply
a session-bound `CameraReader` and cancel on selection or permission changes.
The standard adapter requests one `get_robot_camera` frame and rejects stale
or mismatched replies. Results contain a JPEG in base64 and Unix milliseconds.
Avoid embedding image data in telemetry streams or logs.

## Support a different wire format

Implement [RobotAdapter](adapters.ts) to normalize a trusted integration’s
status and frames, or implement a transport in the Rust client and use
`defineAdapter`. Registration alone does not install a driver or add hardware
commands. Discovery, connection, control ownership, motion, stops and camera
permissions stay with the host. Never execute code supplied by a device.
For native tools see [Studio's API and MCP guide](../../docs/app-tools.md).

## Parse discovery and telemetry

```ts
import { parseEvent } from "./packages/sdk"

const event = parseEvent(message.data)
if (event?.type === "discovered") {
  for (const robot of event.robots ?? []) console.log(robot.id, robot.name)
}
```

For protocol 3 hosts, use `validateProfile` to check the installed parts
and `robotAccess` to overlay current readiness and ownership. See the
[connector contract and simulator](../../docs/universal-connector.md).

Supply a JSON string. Malformed JSON and malformed discovery or telemetry
records return null. Handle only event types you recognize. Use null for
unavailable battery, latency, temperature or signal readings.

Run `bun test tests/frontend/sdk*.test.ts` from Studio to check the contract.

[MIT](LICENSE). Vulcan trademarks remain with their owners.
