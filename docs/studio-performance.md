# Studio performance checks

The Windows baseline was commit `96a8970`. These measurements cover the standalone workspace and two isolated request paths. They exclude the installer, native process launch, Wi-Fi, robot firmware and camera decoding.

| Workspace at / | Baseline | After |
| --- | ---: | ---: |
| Decoded static response bytes | 2,999,771 | 1,141,335 |
| JavaScript bytes | 912,596 | 812,929 |
| Image bytes | 1,807,164 | 53,306 |
| DOM elements after load | 366 | 288 |
| Median first contentful paint | 96 ms | 84 ms |

The workspace now shares a 256-pixel mark, leaves account and settings providers on routes that use them, and mounts agent dialogs only when visible or reviewing a job. Background approval checks remain active. The byte counts measure assets requested by the page. Original high-resolution files still exist in the export.

## Reproduce on Windows

Run from the repository root with Bun, Node, the Rust desktop prerequisites and Edge installed. Set CHROME_PATH to the browser executable for a different Chromium installation.

```powershell
bun run build:frontend
node tests/workspace/benchmark-startup.mjs
$env:VULCAN_BENCH_TRANSPORT = '1'
bun test tests/frontend/robot-transport.test.ts
Remove-Item Env:VULCAN_BENCH_TRANSPORT
cargo test --locked --manifest-path src-tauri/Cargo.toml benchmark_desktop_read -- --ignored --nocapture
```

The startup script serves the static export through Playwright routing, stubs API requests and disables live sockets. It discards one warm-up and reports medians across seven fresh Edge contexts. For a baseline, copy the startup script to the earlier checkout and build it with the same toolchain. A separate run during development also measured 96 ms after the asset changes. Repeat on an idle machine before interpreting small paint timing differences.

## Request handling

- In Bun, 500 mocked 256 KiB replies took 67.16 ms to stringify, wrap and decode versus 1.16 ms through the updated workspaceFetch. The existing direct robotTool path took 0.51 ms. The mock supplies an already decoded object, excluding Tauri IPC.
- In the Rust test profile, 500 observation requests for a missing robot took 249.39 ms over a reused local HTTP client versus 13.94 ms through the in-process registry. Both paths returned identical errors. This measures dispatch overhead on a small error payload. It cannot predict successful sensor or motor latency.
- The desktop creates its own registry workspace directly. The HTTP endpoint uses the same creation function. Status and observation reads use the camera path's existing request size and authorization checks. Control, renewals, watchdogs and stop timing are unchanged.

## Next measurements

1. Time signed release builds from process launch to the first interactive workspace on each OS. Record cold and warm launches separately, along with idle CPU and working set.
2. Replay the same recorded camera stream at one and multiple camera counts. Profile JPEG base64 encoding in the SDK’s `vulcan-client/src/native_camera.rs`, IPC, decode and presentation. Compare p95 frame age and dropped frames before changing transport. The current Rust frame clones share storage through Arc.
3. Compare pre-migration and SDK builds with the same robot simulator and recorded telemetry. Collect median and p95 request times alongside release and stop acknowledgement times. Keep the existing control deadlines fixed.
