# Atreon Hub

**Run, follow and direct your AI coding agents from one place.**

Atreon Hub runs Claude Code, Codex and OpenCode on a Linux server you control, each in its own Git worktree. Connect from any browser or the desktop app, close it whenever you like, and come back to find every agent exactly where you left it.

> **Status:** v0.1.0. A personal, community project. The desktop app (macOS) is in testing.

## Features

- **Rooms over real worktrees.** A room groups one or more repositories. Each gets its own Git worktree on a shared branch, so agents never touch your main checkout.
- **Agents that keep running.** Agents run on the server. Close the client or lose the connection, then reattach to the same screen. If the server restarts, an open session tab resumes the conversation by itself.
- **Native tools, as they are.** Claude Code, Codex and OpenCode run with their own sign-in and approval prompts. Atreon only decides where they start and which worktrees they see.
- **A console beside every agent.** A shell in the same worktree, for tests and Git while the agent works.
- **Review changes.** See each worktree's diff, then accept or reject files and individual changes.
- **Plans and findings.** Agents keep a plan for each room and read it before they start, so the next session picks up where the last one stopped. They can also record findings: bugs, risks and improvements.
- **Room docs.** A read-only site shows every room's plan. You can publish it on your own domain behind a login.
- **Azure DevOps.** Link work items to a room, and let agents read them. Agents post comments only after you approve them.
- **Safe cleanup.** Nothing is force-removed, and branches are always kept.

## How it works

![How Atreon Hub works: a browser or the desktop app connects over SSH to Atreon Hub on your server, where each room has one Git worktree per repository with an agent and a console.](docs/assets/how-it-works.png)

The server listens only on `127.0.0.1` and you reach it through SSH. Atreon never calls a model on its own: every agent starts because you asked.

## Get started

```sh
cargo build --release -p atreon
pnpm install --frozen-lockfile && pnpm web:build
sudo target/release/atreon install --instance prod --web-dir apps/web/dist
```

Then forward the port from your computer and open `http://127.0.0.1:17400`. The full walkthrough is in [Getting started](docs/getting-started.md).

## Documentation

| Guide | What it covers |
|---|---|
| [Getting started](docs/getting-started.md) | Install, connect, and run your first agent |
| [Concepts](docs/concepts.md) | Rooms, worktrees, sessions, plans, findings and what is kept safe |
| [Using the workspace](docs/workspace.md) | Sessions, tabs, the console, changes, files and ports |
| [Agents](docs/agents.md) | Supported agents, sign-in, resume and skills |
| [Room docs](docs/room-docs.md) | Room plans and publishing them with Cloudflare |
| [Azure DevOps](docs/azure-devops.md) | Linking work items to rooms |
| [Desktop app](docs/desktop-app.md) | Connection profiles and port forwarding |
| [Administration](docs/administration.md) | Instances, upgrades, backups and security |
| [Command line](docs/cli.md) | The `atreon` command |

## Acknowledgements

Atreon Hub is inspired by [Orca](https://orca.dev), the open-source agent development environment by Stably AI, which runs coding agents in parallel, each in its own Git worktree. Orca shaped the core idea here: agents as first-class work, isolated by worktree and followed from one place.

I built my own to fit how I work day to day: one Linux server that runs every agent and that I reach from any computer, rooms that span several repositories on a single branch, a plan that each new session picks up from, Azure DevOps work items, and room docs I can read from anywhere. Atreon Hub is an independent project and is not affiliated with Orca or Stably AI.

## Contributing

Read [AGENTS.md](AGENTS.md) and the [architecture notes](docs/contributing/architecture.md). Use descriptive branches (`feat/…`, `fix/…`) and [Conventional Commits](https://www.conventionalcommits.org).

```sh
cargo test            # Rust workspace
pnpm web:check        # UI type checks
pnpm web:dev          # UI dev server, proxied to a development instance
```
