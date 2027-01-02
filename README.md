# Vulcan Studio

**Control Sourccey with your AI agent, from one robot to a fleet.**

Bring your own agent subscription or connect a local model. Your agent can read sensors, inspect camera feeds, and run authorized commands on Sourccey. Use the [Universal Robot Connector](docs/universal-connector.md) to control multiple robots from one desktop workspace.

[Install with an agent](#install-with-an-agent) · [Try the simulator](#try-the-simulator) · [Connect an agent](#connect-an-agent) · [Developer guide](#developer-guide) · [MIT license](LICENSE)

![Vulcan Studio showing Sourccey’s device status beside a chat that flags the offline right gripper](docs/images/agent-workspace.png)

*Example conversation with simulated telemetry. The agent identifies the offline gripper without moving Sourccey.*

## Install with an agent

**Developer preview for Windows, macOS, and Linux.** Desktop installers are in progress. You can run Studio from source today. Paste this prompt into a coding agent that can use your terminal.

```text
Help me run Vulcan Studio from source on this computer.
Use https://github.com/vulcan-forge/vulcan-studio.git. Reuse my checkout
if one exists, or clone the default branch. Read AGENTS.md and the README
in that checkout. Check my OS and build tools, then follow “Manual setup”.
Ask before installing system tools. Preserve my changes and any .env file.
Launch Studio and verify the window opens, or tell me how to check it.
Leave sign-in, optional downloads and robot connections to me.
Finish with the command I can use to start Studio again.
```

<details>
<summary><strong>Manual setup</strong></summary>

Install Git with Git LFS, Bun, Rust, Node.js (see [`.nvmrc`](.nvmrc)) and the [Tauri prerequisites for your platform](https://v2.tauri.app/start/prerequisites/).

**On Windows**, install both Linux compilation targets for the microphone watchdog before running setup.

```sh
rustup target add aarch64-unknown-linux-musl x86_64-unknown-linux-musl
```

**On all platforms**, run these commands from the directory where you keep your projects.

```sh
git lfs install
git clone https://github.com/vulcan-forge/vulcan-studio.git
cd vulcan-studio
git lfs pull
bun run setup:dev
bun tauri dev
```

Setup checks prerequisites, creates a missing `.env` from `.env.example` and installs the locked Bun dependencies. To check prerequisites only, use `bun run setup:check`. Cargo fetches the pinned [Vulcan SDK](https://github.com/vulcan-forge/vulcan-sdk) on first build. You can run Studio without a separate SDK checkout or a Python environment.

When **Discover robots** appears, Studio is ready. Run `bun tauri dev` from the repository root to start it again. [Troubleshoot startup](docs/studio-guide.md#fix-a-failed-launch)

</details>

## Try the simulator

Choose **Try Sourccey simulator** in Studio. Add up to four robots with **+ Robot**, select one, and use **Go to…** to send it to a room. Open **Missions** to divide work across the fleet. Assigning a mission records a plan. Movement is a separate action.

![Four simulated Sourccey robots in the living room, kitchen, office and bedroom, with the fourth robot parked on its target](docs/images/sourccey-fleet.png)

*The simulator runs without hardware, an AI subscription, or a Vulcan account.*

## Connect an agent

| Bring your own | How to connect |
| --- | --- |
| Agent subscription | Open **Agents → Set up** and sign in with Codex, Grok Build, or Google Antigravity. Provider limits apply. |
| Local model | Choose **Agents → Local model** and select a running model from Ollama, LM Studio, or another [compatible local server](docs/studio-guide.md#local-models). |
| External agent | Connect through [MCP or the HTTP API](docs/app-tools.md) and grant access to the tools you want it to use. |

Codex and Claude Code support direct sensor reads. Claude Code uses [separately billed API access](docs/studio-guide.md#connections-and-discovery). With Sourccey selected, try this first.

> Check both grippers and wrist cameras. Which readings are missing or stale? Keep the robot still.

For movement, check the target robot and proposed action before choosing **Run once**. When working with a fleet, check each robot’s permissions. [How agent actions work](docs/studio-actions.md)

## Developer guide

Studio is an open-source desktop application built with Rust, Tauri, Next.js, TypeScript, and Bun. The [Vulcan SDK](docs/rust-architecture.md) handles robot discovery, control, camera streams and recording in Rust. Sourccey is supported out of the box. To integrate another robot, start with the [connector protocol](docs/universal-connector.md) and [TypeScript adapter guide](packages/sdk).

[Studio guide](docs/studio-guide.md) · [Robot controls](docs/robot-control.md) · [Camera teleoperation](docs/studio-guide.md#camera-teleoperation) · [Local datasets](docs/studio-guide.md#local-datasets) · [Development checks](docs/studio-guide.md#checks)

Studio’s code and documentation are [MIT licensed](LICENSE). [Branding and model assets](BRANDING.md) have separate terms.
