# Start and Stop timing

Studio shows a state change when fresh robot telemetry confirms it. A request,
a network receipt and a physical wheel stopping are three different events.
Sourccey's wheel velocity reports the command and has no encoder feedback.

## What was measured

These results came from a local Windows development build. The robot was
queried only for read-only status. All motion tests used local simulations. The individual measurements use different boundaries and should
not be added together.

| Measurement | Result | Scope |
| --- | --- | --- |
| Credential lookup, one sample | 1.7 ms | Windows credential store |
| New pinned SSH login, one sample | 302 ms | Physical Sourccey on the LAN |
| Four status reads on that login | 38–71 ms each | SSH channel, local kiosk socket, JSON response |
| 500 registry reads | 295 ms over HTTP, 22 ms direct | Local dispatch benchmark using a missing robot |
| 120 SDK drive and release round trips | p50 0.280 ms, p95 0.372 ms | Loopback, simulated host |
| SDK Stop receipt, one sample | 0.123 ms | Loopback, simulated host |
| 24 simulated Starts | p50 83.5 ms, p95 87.0 ms, max 87.2 ms | Click to enabled drive button |
| 24 simulated Stops | p50 82.9 ms, p95 86.3 ms, max 101.8 ms | Click to available Start button |

The browser fixture publishes each transition after 55 ms, delays the Start
reply for 900 ms and checks for exactly one Start and one Stop per cycle.
The timing includes frame scheduling. SSH, physical motors and the firmware
movement guard are outside this fixture.

## Critical path

1. When an idle native robot has no grants, Studio checks the saved SSH host
   identity, current connector and kiosk session. One verified connection can
   be reused for up to 32 seconds since last use. The match includes robot,
   IP, username, host key and link epoch. The credential store is checked
   again on Start. Credentials and authorization decisions are not cached
   by this optimization.
2. Start rechecks fresh LAN observations, ownership, competing operations,
   kiosk readiness and the reviewed session before issuing one request.
   A cold login and serial-bus verification can still take time. The host
   verifies arm settings, positions and holding goals before applying torque.
3. Stop cancels a matching pending Start and submits the priority SDK Stop
   concurrently with teleoperator cleanup. The SDK drops queued motion on
   Stop. An already transmitted request cannot be recalled. The host halts
   the base and lift and holds the arms. Stop does not release arm torque.
4. While a transition is pending, Studio reads compact cached SDK observations
   directly through authenticated native dispatch. It first checks after
   25 ms, then waits 35 ms between reads, backing off to 100 and 350 ms.
   The extra reads end on confirmation or after 10 seconds. Normal polling
   continues independently. There is no automatic retry of a motor command.
5. The touchscreen uses 35 ms checks during the first 800 ms of a transition.
   The host retains its 500 ms post-start guard against old motion commands.
   Stop remains eligible throughout that guard. An enabled UI therefore does
   not guarantee that the very first motion will be accepted.

## Wheel direction

Forward is positive body X in Studio, the SDK client and the kiosk pad.
The Sourccey host selects longitudinal inversion in the SDK base driver
once for both live driving and QA. Backward is negative body X. Changing
Studio's button labels or exchanging the SDK commands would independently
reverse the direction again. Existing robot firmware needs the host update.

## Reproduce without a physical robot

From Studio, build the frontend and run the mocked workspace benchmark.
The test uses the same simulated browser fixture as the longer UI suite.

```powershell
bun run build:frontend
$env:STUDIO_CONTROL_BENCH="1"
try { bun run test:workspace-ui } finally { Remove-Item Env:STUDIO_CONTROL_BENCH }
cargo test --locked --manifest-path src-tauri/Cargo.toml --bin VulcanStudio benchmark_desktop_read -- --ignored --nocapture
```

From the kiosk checkout, run the Rust controller and wheel regression tests.

```sh
cargo test --locked --manifest-path robot/Cargo.toml --lib
cargo test --locked --manifest-path robot/Cargo.toml --test native_control --test control_budget -- --nocapture
```

For a hardware acceptance run, record cold and warm Start separately.
Compare button time, SDK receipt, first fresh state change and independently
observed wheel response. Verify both directions on a supported QA stand
before floor driving. The three-second physical delay has not been reproduced
by these software-only tests.
