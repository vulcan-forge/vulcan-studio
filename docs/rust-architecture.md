# Studio and the Vulcan SDK

Studio builds a static Next.js workspace with Bun and TypeScript. The Tauri
process calls the [Vulcan SDK](https://github.com/vulcan-forge/vulcan-sdk)
directly in Rust. No extra service or Python worker runs on the desktop
for robot control.

## Where to make changes

| Responsibility | Owner |
| --- | --- |
| Normalize capabilities and present fresh telemetry | [Studio TypeScript adapters](../packages/sdk) |
| Validate agent access, scope requests and enforce approvals | [Studio registry](../src-tauri/src/workspace/registry.rs) |
| Coordinate desktop connections across robots | [Studio workspace](../src-tauri/src/workspace/mod.rs) using `vulcan_sdk::client::Connector` |
| Discover hosts, decode protocol 3, manage sessions, commands and camera streams | [SDK client](https://github.com/vulcan-forge/vulcan-sdk/tree/main/crates/vulcan-client) |
| Select capture frames and prepare optional review video | [Studio camera teleoperation](../src-tauri/src/workspace/camera_teleop) |
| Write LeRobot v3 Parquet data, metadata, image statistics and timestamps | [SDK recording](https://github.com/vulcan-forge/vulcan-sdk/tree/main/crates/vulcan-recording) |
| Verify local actuator grants, command expiry and physical stops | Robot host |

The [Studio manifest](../src-tauri/Cargo.toml) enables only `client` and
`recording`. The SDK also exposes shared types through `vulcan_sdk::types`.
Cargo resolves the exact Git revision in [Cargo.lock](../src-tauri/Cargo.lock).
The desktop build excludes robot drivers, VR recording and AI training.
The recording tests exercise the SDK’s optional VR adapter separately.

## Adding a robot

Start with the [connector protocol](universal-connector.md). Reuse existing
discovery and wire formats when possible. Add shared protocol support in
the SDK and represent the new hardware in the Studio TypeScript adapters.
Keep the robot host responsible for hardware access and calibration.
A reported capability, a current readiness signal and a permission grant
are separate requirements. The host must validate every command, including
commands that passed Studio’s checks.

Keep PyTorch and LeRobot training in an external project. The SDK provides
an [optional Python worker](https://github.com/vulcan-forge/vulcan-sdk/tree/main/bindings/python-ai).
A prediction is a proposed action subject to the same permission, target
and freshness checks as any other request.

## Upgrading the SDK

1. Set `rev` in the Studio manifest to the reviewed SDK commit. Run
   `cargo check --manifest-path src-tauri/Cargo.toml` and review the lockfile
   diff. Commit both files together.
2. Run `bun run test:robot-bridge` and `bun run test:recording`. These suites
   use Cargo metadata to find the SDK revision linked by Studio, even if
   a separate local SDK checkout exists.
3. Run the [host compatibility checks](../tests/kiosk-compat/README.md)
   and [Studio checks](studio-guide.md#checks). Test real camera bandwidth,
   loss of connectivity and stop behavior under supervision before deployment.

The first build requires network access to populate Cargo’s cache. For an
optional offline dataset check, use a LeRobot environment to run
`python scripts/test/check-lerobot.py`. See [release procedures](desktop-releases.md)
for the separate Python publication tooling.
