# Desktop packages

The versioned [catalog](catalog.json) defines the IDs, supported platforms and
native drivers shown in **Settings → Packages** and returned by `list_packages`.
Only bundled drivers can run. Robot discovery, observations, camera streaming,
manual control, camera teleoperation and dataset export work independently of
the optional packages.

[Sourccey SLAM](slam/README.md) can run as a managed Windows x64 package or
connect to a local service. Live mapping requires operator consent.
[Robot Harness](../docs/robot-harness.md) ships with Studio.

New drivers must validate platform support and artifacts, report installation
status and errors, and keep downloaded files outside the checkout.

## Whisper Base dictation

The optional Windows x64 CPU package is available from the microphone in the chat composer and from Packages. The package ID is `whisper-base`. Use **Test sample** to transcribe synthetic English speech without opening a microphone or contacting a provider. **Remove** deletes the local engine and model. First installation requires about 150 MiB of downloads.

The native driver in `src-tauri/src/packages/whisper.rs` pins the whisper.cpp CPU archive and the Whisper Base English model by SHA-256. The file allowlist, MIT notices and synthetic sample are in `src-tauri/src/packages/whisper/`. Keep archive hashes and all extracted binary hashes in sync on upgrades. The model and executable are optional and stored outside the checkout.

**Record** opens the selected robot's enabled microphone over trusted SSH and its private schema-4 audio endpoint. The robot needs continuous listening support. Wait for **Listening**, speak, and choose **Done** within 20 seconds. The foreground composer owns the request. The native command is unavailable through MCP, generic tools and web relays. A microphone level grant does not start dictation.

Desktop and the remote helper exchange heartbeats while recording. Ordinary disconnects, focus loss, cancellation and missing heartbeats end the request. The helper requests Stop in its cleanup path. If the host itself fails to acknowledge Stop, check the microphone activity in kiosk Audio settings and disable it there. The underlying host may retain up to 6.4 seconds in its bounded RAM buffer after Stop. Desktop passes the WAV via stdin, keeps the result in an editable draft and does not save an audio file. Only sending a draft submits text through the selected chat.

For testing, run `python -B tests/workspace/test_dictation.py`, the workspace browser suite, and from src-tauri run `cargo test --bin VulcanStudio whisper_end_to_end -- --ignored` on Windows x64 to test the real package in a disposable directory.
