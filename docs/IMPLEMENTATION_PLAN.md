# Deliver the MVP in verifiable phases

**Blocked on explicit implementation approval.** Approving these documents (phase P0) does not authorize P1. Each phase ends with a review by the owner before the next one starts. The evidence below describes future tests, not completed work.

## Proposed repository layout

```text
ai-session-manager/
  Cargo.toml              # Rust workspace
  rust-toolchain.toml
  crates/
    atreon-core/             # IDs, enums, room/run state machines, errors (no I/O)
    atreon-instance/         # config.toml, instance ID, root validation, instance lock
    atreon-store/            # SQLite schema, migrations, operation journal, backup
    atreon-workspace/        # Git CLI wrapper, clone/fetch, provision/close/release, reconciliation, safe file writes
    atreon-runtime/          # supervisor: PTY, process groups, vt100 emulator, output logs, control lease
    atreon-adapters/         # claude, codex, opencode and a fake test adapter
    atreon-findings/         # finding schema, validation, atomic file storage
    atreon-api/              # Axum routes, token auth, terminal WebSocket, static UI
  apps/
    atreon/           # the single binary: serve, instance, repo, room, finding, backup, install/upgrade/uninstall
    web/                  # Svelte 5 + Vite UI (xterm.js)
    desktop/              # Tauri 2 shell around the web UI (phase P7; see DESKTOP_APP.md)
  fixtures/               # deterministic fixture-repo script, fake agent program
  tests/                  # cross-crate integration and end-to-end tests
  docs/
```

Technical choices:

- **Git:** run the system `git` binary with explicit argument vectors, so the manager sees exactly what Git reports. Minimum version 2.36 (Ubuntu 24.04 ships 2.43).
- **SQLite:** `rusqlite` with the bundled SQLite build.
- **PTY and process control:** `rustix` or `nix`.
- **Terminal:** the `vt100` crate on the server, xterm.js on the client.
- **TypeScript types:** generated from the Rust API types (for example with `ts-rs`) so client and server stay in sync.

## Phases

| Phase | Deliverable | Done when | MVP |
|---|---|---|---|
| **P0 Documents** | This revised documentation | The owner approves the documents. | — |
| **P1 Foundation** | Workspace skeleton, `atreon-core`, `atreon-instance`, `atreon-store`, `instance init/check` | With temporary directories: equal, nested, symlinked or source-overlapping roots are refused; an instance ID mismatch is refused; two configs run side by side with separate locks and databases. | 09 (config) |
| **P2 Rooms and Git** | `atreon-workspace`; clone, explicit fetch, provisioning for 1 and N repositories, close, reopen, release, startup reconciliation; `atreon repo` and `atreon room` commands for manual use until the API exists | With fixture repos: `git worktree list` shows the right links; a failure injected on repository 2 of 3 leaves a recoverable `provision_failed` room and an untouched base checkout; release refuses dirty, untracked, locked, in-progress and detached-unreachable worktrees, lists ignored files, never forces and keeps branches. | 01, 06, 08 |
| **P3 Runtime and terminal** | `atreon-runtime`: supervisor, PTY, `vt100` snapshot plus live stream, control lease, stop, `interrupted` on restart | With a fake full-screen program: closing all clients does not stop it; a new client sees the same screen; only the controller can type or resize; Stop ends the process group; restarting the server marks the run `interrupted` and reruns nothing. | 03, 04 |
| **P4 API and web UI** | `atreon-api`: Axum API with token auth, terminal WebSocket, `atreon serve`; built-in `shell` tool as the first launchable program; Svelte UI (catalog, rooms, terminal, release dialog) | From a client browser through `ssh -L`: create a room, start the fake agent, close the browser, reopen and see the same screen; wrong or missing tokens are rejected. **Milestone 1: functional UI ↔ server.** | 03, 07 |
| **P5 Claude Code adapter** | `atreon-adapters` (Claude Code and shell), tool status endpoint, sessions with scope and exact-ID resume, UI tool/scope/resume controls, `scripts/deploy-dev.sh`; verified live on the development instance (`ai-manager-dev`) | Launches in the anchor, adds the other worktrees, pre-assigns and resumes by exact session ID, records the version, refuses unsupported modes. | 02, 08 |
| **P6 Findings and handoff** | `atreon finding add`, findings UI, `handoff.json` editor, confirmed handoff launch | An agent asked to add a finding creates a valid file that appears in the UI; invalid files are flagged; findings survive release; handoff text is sent only after confirmation. | 05, 08 |
| **P7 Complete MVP** | Codex and OpenCode adapters, Tauri desktop shell, installer, systemd unit, backup and upgrade | Both instances run concurrently (production as the owner's user by default, an accepted risk) and the [acceptance evidence](INSTALLATION_AND_DEPLOYMENT.md#mvp-acceptance-evidence) passes; every MVP criterion is traced to a test or demo. | 02, 09, 10 |
| **D1 Room plans and docs** | `plan.json` and `atreon plan`, the plan as the only room record (the handoff is generated from it; old `handoff.json` files are moved in once), plan rules in the agent instructions and the managed `atreon-plan` skill, the read-only room docs site on its own port, the sidebar link, the Cloudflare Tunnel and Access guide; see [room docs](ROOM_DOCS.md) | An agent in a room writes and updates a plan with the command; invalid input is refused without changing the file; the docs site lists every room and renders its plan with no scripts, a strict Content-Security-Policy and no API or state-changing routes; the owner reads it through their own domain behind Cloudflare Access. | — |
| **R Hardening** | The "Future hardening" items from each document, in owner-chosen batches | Defined per batch. | — |

**Status (2026-12-09):** P0–P7 and D1 are complete and the MVP is closed at v0.1.0. The [acceptance evidence](INSTALLATION_AND_DEPLOYMENT.md#mvp-acceptance-evidence) passed across runs on 2026-12-04 (every section passed in at least one run; reports under `~/.local/state/atreon-evidence/`). Later work is phase R, plus features the owner asks for.

Testing rules for all phases:

- Unit tests cover state machines and adapter argument building before platform tests.
- Routine CI uses disposable Git repositories and a fake, non-AI agent program.
- Live tool tests are opt-in, run only on the development instance, and never use production resources.
- Inject failures between each recorded intent and the Git or filesystem step that follows it, then verify startup reconciliation.
