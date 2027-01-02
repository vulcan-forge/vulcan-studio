# Check Studio against a local Kiosk checkout

Studio loads the compatibility runner from the Vulcan SDK revision selected by Cargo. It compares the SDK client with a trusted local Sourccey Kiosk checkout without opening a robot connection. Run these commands from Studio’s repository root. The first command can download the SDK and its build dependencies.

```powershell
bun run test:robot-bridge
$env:KIOSK_ROOT = 'C:\Projects\Vulcan\sourccey-kiosk'
node tests/kiosk-compat/check.mjs
```

On macOS or Linux, run `bun run test:robot-bridge` and then use the following command.

```sh
KIOSK_ROOT=/path/to/sourccey-kiosk node tests/kiosk-compat/check.mjs
```

The runner prints Git revisions when available and hashes the working files so local edits are visible. It copies the SDK, shared core, test sources and selected Kiosk files into a new temporary directory. The temporary crate includes the host's original action decoder, observation encoder, connector and parts list. It omits unrelated host modules, enables JSON raw values for the encoder and adds the Rust test module. The temporary crate starts with the SDK lockfile and runs with `cargo test --offline`. The script removes the copy and build directory on exit. Only run it against trusted source because the tests compile and execute local Rust code.

The three tests exercise the following contracts.

- The unbound protocol-3 decoder accepts all 12 joint updates, feedback flags, base, lift and stop. It rejects truncation and invalid deadlines.
- Both SDK encoders produce bound commands accepted by the Kiosk LAN connector. The connector enforces the 300 ms deadline, rejects repeated IDs and foreign boot identities, and preserves independent stop handling.
- Kiosk observations decode into the expected Studio motor fields and exact camera bytes for every combination of complete groups and interleaving flags. A missing joint suppresses the incomplete group. A heartbeat supplies no motor feedback.

This check covers wire compatibility and connector admission. Socket behavior, time synchronization, hardware permissions, movement and performance require separate tests.
