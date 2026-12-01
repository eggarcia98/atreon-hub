# Atreon Hub

**A self-hosted workstation for AI coding agents.**

In classical architecture, the *atrium* is the open central hall of a house: every room opens onto it, and from it you can reach all of them. Atreon Hub plays that role for agent-driven software work. Claude Code, Codex and OpenCode run on your own Linux server, in real Git worktrees that are grouped into tasks. You reach all of it from one place: the live terminals, the repositories, the findings and the context a new session needs. You direct the work, the agents carry it out, and nothing is decided for you behind the scenes.

> **Status:** MVP in active development. The core loop (tasks, worktrees, live terminals, three native agent adapters, findings and handoff) works end to end. The production installer and desktop client are in progress. See the [implementation plan](docs/IMPLEMENTATION_PLAN.md).

## What it does

- **Tasks over real worktrees.** A task groups one or more repositories. Each gets its own linked Git worktree on an `ai/task-<id>` branch, created from an explicit base ref and never from a dirty checkout.
- **Agents that outlive your client.** Agents run on the server in their own terminal (PTY). Close the browser or put the laptop to sleep; reconnect later to the same screen, scrolled to where it is now, and take control again.
- **Native tools, launched precisely.** Claude Code, Codex and OpenCode run as themselves, with their own approval prompts. The hub only decides where they start, which worktrees they may use, and how a session is resumed (by exact ID, where the tool supports it).
- **Findings.** Bugs, security notes and improvements are recorded per task, from the UI or by an agent through `atreon finding add`, as plain Markdown files.
- **Handoff.** You write and review the context for a fresh session (goal, progress, decisions, next steps, related findings) and confirm the exact first message before any agent receives it.
- **Isolated instances.** Development and production run side by side under separate Linux users, with separate roots, databases, ports and tokens. An instance refuses to start on an overlapping root or a mismatched identity.
- **Deterministic by design.** The hub never calls a model to choose agents, paths, retries or cleanup. Releasing worktrees is checked and confirmed; branches, findings and history are always kept.

Planned next: production installer and `systemd` service, a desktop client, then agent account and skills management and lightweight file viewing and editing.

## How it fits together

```text
 Mac / browser                       Linux server (one service user per instance)
┌──────────────┐   SSH tunnel   ┌────────────────────────────────────────────────┐
│  Web UI      │ ─────────────▶ │  atreon serve  (HTTP API + terminal WebSocket) │
│  (xterm.js)  │   127.0.0.1    │    ├─ tasks, worktrees, release checks (Git)   │
└──────────────┘                │    ├─ run supervisor: PTYs, snapshots, Stop    │
                                │    ├─ adapters: Claude Code · Codex · OpenCode │
                                │    └─ SQLite catalog + task-private files      │
                                └────────────────────────────────────────────────┘
```

The server listens on loopback only. Clients authenticate with a per-instance token, and reach the server through an SSH local forward.

## Getting started (development)

Requirements: Ubuntu 24.04 (or similar Linux), Git ≥ 2.36, the Rust toolchain pinned in `rust-toolchain.toml`, and [pnpm](https://pnpm.io) 12 (the only JavaScript package manager used here; see [the toolchain notes](docs/INSTALLATION_AND_DEPLOYMENT.md#javascript-toolchain)).

```sh
# Build and test
cargo test
pnpm install --frozen-lockfile
pnpm web:check

# Create a development instance (as its service user)
atreon instance init --name dev --port 7401 \
  --root /home/<dev-user>/.local/share/atreon \
  --config /home/<dev-user>/.config/atreon/config.toml

# Build, install for the development user, and run
scripts/deploy-dev.sh
sudo -iu <dev-user> /home/<dev-user>/.local/bin/atreon serve \
  --config /home/<dev-user>/.config/atreon/config.toml \
  --web-dir /home/<dev-user>/.local/share/atreon-web
```

Then forward the port from your workstation (`ssh -N -L 7401:127.0.0.1:7401 <server>`), open `http://127.0.0.1:7401`, and paste the token printed by `atreon instance token`.

## Repository layout

```text
crates/
  atreon-core/       IDs and task/run state machines (no I/O)
  atreon-instance/   config.toml, root validation, instance lock
  atreon-store/      SQLite schema, migrations, operation journal
  atreon-workspace/  Git clones, task worktrees, release checks, reconciliation
  atreon-findings/   finding files and handoff.json
  atreon-runtime/    PTY supervisor, terminal emulator, control lease
  atreon-adapters/   Claude Code, Codex, OpenCode and shell launch rules
  atreon-api/        Axum HTTP API, token auth, terminal WebSocket
apps/
  atreon/            the single binary: serve, instance, repo, task, finding
  web/               Svelte 5 + Vite UI with xterm.js
docs/                specification and design documents
scripts/             development helpers
```

## Documentation

| Document | What it answers |
|---|---|
| [Project spec](docs/PROJECT_SPEC.md) | What the MVP does, its trust model and acceptance criteria |
| [Architecture](docs/ARCHITECTURE.md) | Components, process model, HTTP API and connection security |
| [Storage design](docs/STORAGE_DESIGN.md) | Which paths and records own which data; finding format |
| [Session design](docs/SESSION_DESIGN.md) | Provisioning, runs, terminal reconnect, handoff, release |
| [Agent adapters](docs/AGENT_ADAPTERS.md) | Per-tool launch behavior, verified versions and limits |
| [Installation and deployment](docs/INSTALLATION_AND_DEPLOYMENT.md) | Instances, isolation, toolchain and access |
| [Implementation plan](docs/IMPLEMENTATION_PLAN.md) | Phases and their acceptance criteria |
| [Decisions and open questions](docs/OPEN_QUESTIONS.md) | What is settled and what still needs validation |

Each design document ends with a **Future hardening** section: reinforcements that are planned but intentionally left out of the MVP.

## Contributing

Read [AGENTS.md](AGENTS.md) first; it applies to people and coding agents alike. In short: work phase by phase, keep the hub deterministic, never weaken the data-loss protections, keep code and docs in English, and use [Conventional Commits](https://www.conventionalcommits.org) on descriptive branches (`feat/…`, `fix/…`).
