<!-- BEGIN:nextjs-agent-rules -->

## This is NOT the Next.js you know

This version has breaking changes — APIs, conventions, and file structure may all differ from your training data. Read the relevant guide in `node_modules/next/dist/docs/` (resolved from this file's directory; in monorepos the `next` package may not be visible from the repo root) before writing any code. Heed deprecation notices.

This block is written and re-added by `next dev` — verify at `node_modules/next/dist/server/lib/generate-agent-files.js`. Removing it from a diff only re-creates the uncommitted change; committing it with your work keeps the tree clean.

<!-- END:nextjs-agent-rules -->

<!-- BEGIN:nextjs-agent-upgrade -->

## Next.js upgrade reminders

Upgrade reminders emitted by this project's installed Next.js CLI during `next dev` or `next build` are part of the `experimental.agentUpgrade` workflow. Follow these reminders' instructions while respecting user instructions declining upgrades.

<!-- END:nextjs-agent-upgrade -->

## Make Studio features agent-accessible by default

Read [Studio actions](docs/studio-actions.md) before changing a user-facing
robot capability or workflow. Build one typed operation shared by the UI and
authorized tools. Reuse the existing desktop MCP and HTTP registry. Never
give an agent arbitrary UI scripting, shell access or raw Tauri IPC.

- Use the pinned [Vulcan SDK](docs/rust-architecture.md) for native robot
  transport, control and recording. Keep UI adapters in [packages/sdk](packages/sdk).
  Keep hardware support, live readiness and permission checks separate.
- View-owned operations use `src/workspace/agent-tools.json` and
  `src/workspace/lib/studio-actions.ts`. Native services use the Rust registry.
  Expose a compact status read and an explicit stop or cancellation path
  when relevant. Validate scope, target, inputs and freshness at execution.
- Preserve explicit approvals for sensitive operations, the user's tool
  opt-out, image-only grants, watchdogs and control ownership. Keep sign-in,
  credential entry, pairing approval and permission grants human-controlled.
  Document any intentional gaps in tool access in the feature guide.
- Keep agents out of real-time loops. Cache static schemas. Avoid per-frame
  serialization or polling the webview. Benchmark changes to hot paths.
- Update the tool guide and add success, permission-denial and target-isolation
  tests. Run `bun run test`, `bun run build`, `bun run test:agent-ui` and
  `cargo test --locked --manifest-path src-tauri/Cargo.toml --bin VulcanStudio`.
