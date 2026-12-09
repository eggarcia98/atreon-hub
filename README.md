# Atreon Hub

**The central place to run, follow and direct your AI coding agents.**

Atreon Hub runs Claude Code, Codex and OpenCode on a server you control, each in its own Git worktree, and gathers what they touch in one place: live terminals, repositories, findings and the context to pick work back up. Connect from any computer with a browser, leave whenever you like, and come back to find every agent exactly where it was.

> **Status:** MVP complete (v0.1.0, 2026-12-09). Rooms, worktrees, live terminals, the three agent adapters, findings, room plans and docs, and the production installer work end to end. A first desktop app (macOS) is in testing; see [desktop app](docs/DESKTOP_APP.md) and the [roadmap](#roadmap). Next: the [future hardening](docs/IMPLEMENTATION_PLAN.md#phases) items, in owner-chosen batches.

## Features

- **Rooms over real worktrees.** A room groups one or more repositories. Each gets its own linked Git worktree and branch, created from an explicit base, so agents never work in your main checkout.
- **Agents that keep running.** Every agent runs on the server in its own terminal. Close the browser or lose the connection; reattach later to the same screen and keep typing.
- **A console beside the agent.** The agent's terminal shares the screen with a shell in the same room, for running tests, Git or anything by hand while the agent works.
- **A desktop-style workspace.** A left panel lists every room and what is running in it; rooms open in their own window, open sessions sit in tabs, and an overview shows what is running when no session is open. See [UI design](docs/UI_DESIGN.md).
- **Native tools, launched precisely.** Claude Code, Codex and OpenCode run as themselves, with their own approval prompts. Atreon decides only where they start, which worktrees they may use, and how a session is resumed.
- **Multi-repository work.** Grant an agent every worktree of a room, or describe the related repositories in its first message when the tool cannot be granted them.
- **Agents and skills.** See which agents are installed and signed in, sign them in from the browser, and manage the global skills each agent can see.
- **Azure DevOps.** Link an epic, story, bug or task to a room with its child items, let agents read work items on request, and post HTML progress comments after you approve them. See [integrations](docs/INTEGRATIONS.md).
- **Findings.** Record bugs, security notes and improvements per room, from the UI or by asking an agent, as plain Markdown files next to the work.
- **Plan and handoff.** Each room keeps one plan (summary, scope, work items, questions, decisions, next steps and a log): agents read it before they start and keep it up to date with `atreon plan`, the room docs site shows it, and a new session can start from a handoff generated from it, after you review the exact first message.
- **Room plans and docs.** Each room keeps a detailed plan (scope, work items with status, estimates, files and checks, open questions, decisions and a log) that agents keep current with `atreon plan`. A read-only docs site lists every room with its progress and renders each plan as documentation; publish it under your own domain behind Cloudflare Tunnel and Access. See [room docs](docs/ROOM_DOCS.md).
- **Safe cleanup.** Removing worktrees, or deleting a whole room, is checked first: uncommitted changes, unfinished merges and locked worktrees block it, and branches are always kept.
- **Isolated instances.** Run production and development side by side, each with its own data, port, token and service.

## How it works

```text
 Any client                        Your server (Linux, systemd)
┌──────────────────┐  SSH tunnel  ┌──────────────────────────────────────────────┐
│ Browser          │ ───────────▶ │ atreon serve   HTTP API + terminal WebSocket │
│ or desktop app   │  127.0.0.1   │  ├─ rooms and worktrees (Git)                │
│ (opens tunnel)   │              │  ├─ run supervisor: terminals, reconnect     │
└──────────────────┘              │  ├─ agents: Claude Code · Codex · OpenCode   │
                                  │  └─ SQLite catalog + per-room files          │
                                  └──────────────────────────────────────────────┘
```

The server listens on loopback only. Clients connect through an SSH tunnel and authenticate with a per-instance token. Atreon never calls a model on its own: every agent action starts from you.

## Requirements

| | |
|---|---|
| Server | Linux with systemd (tested on Ubuntu 24.04), Git 2.36 or newer |
| Agents | Any of [Claude Code](https://code.claude.com), [Codex CLI](https://developers.openai.com/codex), [OpenCode](https://opencode.ai), installed for the user that runs the instance (sign in from the Agents page) |
| Client | A modern browser and an SSH client (built into Windows 10 and later, macOS and Linux) |

## Install

Build from source on the server (Rust toolchain from `rust-toolchain.toml`, [pnpm](https://pnpm.io) 12):

```sh
cargo build --release -p atreon
pnpm install --frozen-lockfile && pnpm web:build
sudo target/release/atreon install --instance prod --web-dir apps/web/dist --dry-run   # review the plan
sudo target/release/atreon install --instance prod --web-dir apps/web/dist
```

This runs the `prod` instance as a systemd service (`atreon@prod`) on port 7400 under the invoking user. Pass `--user <name>` to use a dedicated account. `atreon upgrade`, `atreon backup` and `atreon uninstall` cover the rest of the lifecycle; see [installation and deployment](docs/INSTALLATION_AND_DEPLOYMENT.md).

## Connect

From your computer, forward the port and open the hub:

```sh
ssh -N -L 17400:127.0.0.1:7400 <user>@<server>
```

Open `http://127.0.0.1:17400` and sign in with the instance token, printed on the server by:

```sh
atreon --config ~/.config/atreon/prod.toml instance token
```

## Usage at a glance

1. **Repositories:** clone the repositories you work on into the catalog.
2. **Rooms:** create a room, pick its repositories and base branches; Atreon creates one worktree per repository.
3. **Agents:** start Claude Code, Codex or OpenCode in the room and work in the live terminal. Leave and come back at any time.
4. **Findings and plan:** record what you find, and keep the plan the next session starts from.
5. **Close and release:** close the room when done, then remove its worktrees after the safety checks.

The `atreon` command line covers the same operations (`atreon repo`, `atreon room`, `atreon finding`) for scripting.

## Roadmap

- Desktop app: signing, notarization, updates and a Windows build.
- Lightweight file explorer, viewer and editor.

## Development

```sh
cargo test                      # Rust workspace
pnpm web:check                  # UI type checks
pnpm web:dev                    # UI dev server, proxied to a development instance
```

| Path | Contents |
|---|---|
| `crates/atreon-core` | IDs and room/run state machines (no I/O) |
| `crates/atreon-instance` | Instance config, root validation, instance lock |
| `crates/atreon-store` | SQLite schema, migrations, operation journal, backup |
| `crates/atreon-workspace` | Git clones, room worktrees, release checks, reconciliation |
| `crates/atreon-findings` | Finding files, `plan.json` and the handoff generated from it |
| `crates/atreon-runtime` | Terminal supervisor, terminal emulator, control lease |
| `crates/atreon-adapters` | Claude Code, Codex, OpenCode and shell launch rules |
| `crates/atreon-api` | HTTP API, token auth, terminal WebSocket |
| `apps/atreon` | The `atreon` binary |
| `apps/web` | Svelte 5 web UI with xterm.js |

Design documents:

| Document | Topic |
|---|---|
| [Project spec](docs/PROJECT_SPEC.md) | Scope, trust model and acceptance criteria |
| [Architecture](docs/ARCHITECTURE.md) | Components, HTTP API and connection security |
| [Storage design](docs/STORAGE_DESIGN.md) | Data ownership, layout and finding format |
| [Session design](docs/SESSION_DESIGN.md) | Provisioning, runs, reconnect, handoff and release |
| [Agent adapters](docs/AGENT_ADAPTERS.md) | Per-tool launch behavior and verified versions |
| [Room docs](docs/ROOM_DOCS.md) | Room plans, `atreon plan`, the docs site and publishing it with Cloudflare |
| [Integrations](docs/INTEGRATIONS.md) | Azure DevOps setup, room links, commands and limitations |
| [UI design](docs/UI_DESIGN.md) | Workspace layout, design tokens and component rules |
| [Installation and deployment](docs/INSTALLATION_AND_DEPLOYMENT.md) | Instances, isolation, install, upgrade and backup |
| [Implementation plan](docs/IMPLEMENTATION_PLAN.md) | Phases and acceptance criteria |
| [Decisions and open questions](docs/OPEN_QUESTIONS.md) | What is settled and what is still open |

Contributors and coding agents: read [AGENTS.md](AGENTS.md) first. Work on descriptive branches (`feat/…`, `fix/…`) with [Conventional Commits](https://www.conventionalcommits.org).
