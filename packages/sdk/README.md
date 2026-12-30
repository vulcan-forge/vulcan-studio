# Vulcan Studio SDK

This source package exposes the same discovery and telemetry types and event
parser used by Studio. Import it from a TypeScript project with a TS bundler.
It has no runtime dependencies. It does not authorize commands or grant
access to Vulcan services.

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

[MIT](LICENSE). Vulcan trademarks remain with their owners.
