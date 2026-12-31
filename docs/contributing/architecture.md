# Architecture notes

For contributors. These notes explain how the code is organized and the rules that keep user data safe. Product behavior is described in the [user guides](../../README.md#documentation).

## Components

One binary, `atreon`. Its `serve` command runs everything in one process: the HTTP API, the terminal WebSocket, the run supervisor, Git workspace management and the agent adapters. It also serves the built web UI, with `Cache-Control: no-cache`.

| Path | Owns |
|---|---|
| `crates/atreon-core` | IDs and room/run state machines (no I/O) |
| `crates/atreon-instance` | Instance config, root validation, instance lock |
| `crates/atreon-store` | SQLite schema, migrations, operation journal, backup |
| `crates/atreon-workspace` | Clones, room worktrees, release and delete checks, startup reconciliation |
| `crates/atreon-findings` | Finding files, `plan.json`, the handoff generated from it and repository script sheets |
| `crates/atreon-runtime` | Supervisor: PTYs, process groups, `vt100` screen state, control lease, output logs |
| `crates/atreon-adapters` | Launch rules per agent: argument vectors, anchor, extra directories, native session IDs, tested versions |
| `crates/atreon-azure` | Azure DevOps Boards client |
| `crates/atreon-devices` | Device simulator and room browsers: start Chrome, drive it over a pipe, stream its video |
| `crates/atreon-update` | Update from the web UI: build a commit, stage, swap, roll back; `job.json` |
| `crates/atreon-api` | Axum routes (`routes.rs`), token auth, terminal protocol (`terminal.rs`), files, changes, room docs site (`docs/`) |
| `apps/atreon` | CLI entry point, installer, upgrade |
| `apps/web` | Svelte 5 UI with xterm.js and CodeMirror; design tokens in `src/app.css` |
| `apps/desktop` | Tauri 2 shell: profiles, SSH tunnels, port forwards |

**Phone layout.** The web UI has one component tree for every screen size. `apps/web/src/lib/layout.svelte.ts` holds the only breakpoint. It sets `layout.phone` for scripts and the `phone` class on `<html>` for styles. Each component keeps its phone rules in a `:global(html.phone) { … }` block next to its desktop styles, and shared rules (touch sizes, modals as bottom sheets, `table.stack`) are in `app.css`. Don't write width media queries.

All API endpoints are under `/api/v1`, take a bearer token, and return errors as `{"error": {"code", "message"}}`. The terminal WebSocket authenticates with the token in its first message. `routes.rs` is the endpoint reference.

Blocking work (Git, SQLite, process control) runs on the blocking pool, never on async threads. Workspace operations are serialized by one lock.

## Data and authority

```text
<managed-root>/
  data/manager.db                 # catalog, rooms, sessions, runs, operation journal
  data/scripts/<repo-id>.json     # main commands of a repository (0600), shared by all rooms
  data/integrations/*.json        # integration settings (0600)
  data/device-simulator/          # Chrome's temporary profile, wiped at start and stop
  data/browsers/<room id>/        # the same, for each room browser
  data/settings.json              # settings changed in the UI (0600)
  data/agents.json                # orchestrator switches and text, defaults installed (0600)
  data/agents/disabled/<agent>/   # subagent files that are turned off
  repositories/<repo-id>/         # base checkouts: never pulled or switched
  rooms/<room folder>/
    <repo-id>/                    # linked worktree
    .atreon/                      # plan.json, findings/, sessions/<session>/<run>/output.log,
                                  # azure.json, uploads/, discarded/
```

- **The config file** (0600) holds the instance name, ID, root, excludes, port and token. The server never writes it.
- **`data/settings.json`** holds the Room docs link and sidebar preference (`GET`/`PUT /api/v1/settings`) and two optional templates. `PUT /api/v1/settings/instructions` accepts one field at a time. The server expands `agent_instructions` at launch and appends any script review due. It installs `plan_skill` in both managed skills folders at save and startup, expanding `{atreon}` with the current CLI path.
- **SQLite** holds relationships and history.
- **Git** is the truth for files, refs and worktrees.
- **`.atreon/`** files are the truth for findings and the plan, with no copy in SQLite. They live outside every worktree, so they never get committed.
- **Room folder names** are fixed at creation. Never rename them: worktrees and agent sessions are tied to the path.

**Writes.** Room files are written atomically: write a temporary file, flush it, then rename it. Files are 0600 and folders 0700. Every path is derived from validated IDs, never from display names. Parents are checked for symlinks before anything is created.

**Operation journal.** Before any Git or filesystem step, record its intent in SQLite, and record progress per repository. On startup, unfinished operations are reconciled against `git worktree list --porcelain`. A destructive step is never repeated blindly, and an unexpected path is never overwritten.

## Rooms

- **Provision.**
  1. Resolve each base ref to a commit.
  2. Run `git worktree add -b <branch> <path> <commit>` for each repository. With an existing branch, run `git worktree add <path> <branch>` instead, or create the branch from `origin/<branch>` with upstream set.
  3. Create `.atreon/` last.
  4. Verify every worktree, then mark the room `ready`.

  An existing branch or path stops the room; nothing is forced or reused. A failure leaves `provision_failed`, which can be retried.
- **Repository edits** journal the previous and next IDs before moving linked checkouts with Git. The manager renames the base checkout, repairs the links, then commits the catalog and dependent keys atomically. While the old ID is still in the catalog, startup reverses interrupted moves. After commit it completes structured plan, proposal and finding references under the new ID, and renames the script sheet. The parent room folder stays fixed.
- **Release** removes worktrees with `git worktree remove`, never `--force`. It is blocked by any of:
  - an active run or console;
  - a lock or an unregistered path;
  - tracked or untracked changes;
  - an operation in progress;
  - a detached HEAD whose commit no branch contains.

  Ignored files are listed before the user confirms. A partial release can be resumed.
- **Delete** runs release first, then removes the room folder and its records. Branches, base checkouts and the agents' own history are always kept.
- **Pre-rooms** (`rooms.pre_room`) provision with `git worktree add --detach <path> <commit>` and record no branch. They refuse close, reopen, release, delete, plan writes and findings. The agent writes `.atreon/proposal.json` through `atreon proposal`, under a lock with an atomic write; an invalid file is reported, never replaced. The docs site skips pre-rooms.
- **Discard** is the one owner-approved forced removal, for pre-rooms only. It journals a release, runs `git worktree remove --force`, then removes the folder and records. Changes, commits outside a branch and operations in progress do not block it; they are listed before the user confirms. A lock, an unregistered path, an unexpected entry or a running session (unless asked to stop it) still blocks it. Branches and base checkouts are kept.

## Script sheets

Agents write `data/scripts/<repo-id>.json` with `atreon scripts save`, under `data/scripts/.lock` with an atomic write. The commands are shown to the operator and never run. An unreadable sheet is reported, never replaced. Removing a repository deletes its sheet.

The manager decides when a review is due; no model does:

1. With no sheet, it is due.
2. A sheet that can't be read, or saved today or later by the server's date, is not. A second save that day is refused.
3. Otherwise it is due when the fingerprint of the tracked files that define scripts differs. It is taken from the blob IDs in the worktree's index (`git ls-files -s`), so no file is read.

At launch, only Claude Code and Codex with Atreon instructions, outside pre-rooms, are asked, about the anchor or, with room scope, every repository. A failure there counts as not due and never stops the launch.

## Runs

- **Launch.** A run is recorded before its process starts.
  - Each launch carries a client idempotency key: the same room and key return the existing run.
  - The supervisor accepts only the anchor worktree as working directory, and enforces one agent run and one console per room in the same transaction.
- **Processes.** The supervisor sets up each run like this:
  - Each run gets its own PTY and process group.
  - `PR_SET_PDEATHSIG` is set from one dedicated spawner thread, so agents die with the server.
  - The process is waited on with `waitid(WNOWAIT)` and reaped only after its outcome is recorded.
  - Stop sends `SIGTERM` and `SIGHUP`, then `SIGKILL`.

  The only `unsafe` block in the workspace is in `atreon-runtime/src/pty.rs`.
- **Attach.** A client gets a screen snapshot, then live output with no gap. One client controls input and size at a time. A slow client is disconnected rather than silently skipping output.
- **Restart.** Unfinished runs become `interrupted` on startup. The server reruns nothing. The web UI resumes an interrupted session from an open tab, once, using an idempotency key derived from the interrupted run.

## Device simulator

- **Chrome.** One headless Google Chrome (`/opt/google/chrome/chrome`) starts with the first device and stops with the last. It keeps its own sandbox: never add `--no-sandbox`. It is driven through `--remote-debugging-pipe`, so there is no port another process could use.
- **Devices.** Each has its own browser context, belongs to one room, and is run by one task. That task applies size changes one at a time: overlapping changes would start the video twice. Never wait for a page script while opening a device, since a page that is loading may not answer.
- **Stream.** `/rooms/{id}/devices/stream` authenticates like the terminal. Each client has one frame in flight and skips frames when it is slow.
- **Install.** The service has no root. The operator types the `sudo` password in the install terminal.

## Room browsers

- **One Chrome per room**, apart from the simulator's, with an instance-wide limit. Each room has its own `Manager`; `Browsers` holds them and the limit. The place is freed with the slot, whatever closes it.
- **Nothing of a page reaches the disk.** Pages open in a context from `Target.createBrowserContext`. Never use Chrome's default context: it writes cookies and history to the profile, which any agent can read, and so does `--incognito`.
- **Stream.** `/rooms/{id}/browser/stream` is the simulator's protocol with mouse and full keyboard messages.
- **Select menus.** Chrome's video leaves out native menus. `select.js` makes Chrome draw a `<select>`'s menu in the page while it is open.
- **A second client on the pipe** needs its own session from `Target.attachToBrowserTarget`, and `browserContextId` added to its `Target.createTarget` and `Storage.*` commands. Otherwise its pages land in the default context.

## Updates from the web UI

- **No new privileges.** The binary and web UI live in the instance user's home, so the server builds, stages and swaps them as that user. It then exits with code 75, which the unit lists in `SuccessExitStatus=` and `RestartForceExitStatus=`.
- **Job record.** The job lives in `~/.local/state/atreon/<instance>/update/job.json` (atomic, 0600), not SQLite: the rollback unit runs the previous binary while the server is down. A new server settles the job only after it has bound its port.
- **Rollback.** `OnFailure=` starts `atreon-rollback@<instance>`. As root it runs only `runuser` and `systemctl`; the previous binary, as the instance user, acts only when `job.json` is still `restarting`. The database is restored from the pre-update backup only if the new version migrated it. The replaced version is kept as the staged files, never deleted.

## Adapters

**Instruction templates.** In **Settings → Atreon instructions**, each tab opens an **Edit instructions** dialog. **Write** and **Preview** use the same Markdown draft. **Restore default** stages the current built-in template. Saving it removes that override so future updates can supply new defaults. The launch template and the shared `atreon-plan` skill use the same built-in guidance for development servers, commits, the plan and findings. A saved override replaces the selected template in full.

The global skill gets the room ID from `plan show` and repository names from `scripts show`. Both commands work while the server holds the instance lock. Only OpenCode gets the skill’s `scripts status` step. Claude Code and Codex can also read the skill through their respective managed folders.

Every adapter launches the absolute executable, resolved and versioned before each launch, with an explicit argument vector and a minimal environment:

- `HOME`, `USER`, `LOGNAME`, `PATH`, `LANG`, `TERM`;
- `ATREON_CONFIG` and `ATREON_TOOL`;
- `BROWSER` (`<atreon> open-url`) and `ATREON_TTY` (the run's PTY). `atreon open-url` writes the private `OSC 7717` with an http(s) link to that terminal; the web UI offers it behind a click.

Never build shell strings from names, refs, paths or prompts.

| | Claude Code | Codex | OpenCode |
|---|---|---|---|
| Other worktrees | `--add-dir` each | `--sandbox workspace-write` + `--add-dir` each | Refused |
| New session ID | `--session-id <uuid>` (pre-assigned) | Linked later from `~/.codex/sessions/**/rollout-*.jsonl` | Linked later from `opencode session list` |
| Resume | `--resume <id>` | `codex resume <id>` | `--session <id>` |
| Instructions | `--append-system-prompt` | `-c developer_instructions=…` | `atreon-plan` skill |
| Subagent depth | `CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH=1` | `-c agents.max_depth=1` | Default `subagent_depth` (1) |
| Session notifications | `--settings` sets `preferredNotifChannel` to `terminal_bell` | `-c` enables TUI notifications and selects `bel` even when focused | Review detection |
| Other | `DISABLE_AUTOUPDATER=1` | `--no-daemon`, no update check | — |

**Subagents and orchestrators** (`atreon-adapters/src/agents.rs`) are files in each agent's own folders. The hub writes only its own orchestrator file or marked block, never replaces a file it did not write, and turns a subagent off by moving its file unchanged to `data/agents/disabled/<agent>/`. `data/agents.json` (0600) records which agents got their defaults and each orchestrator's switch and text. On startup, defaults are installed once, and each orchestrator file is brought in line with that record.

Native IDs come only from a supported mechanism, never from terminal output. Resume targets the exact ID, never "latest". Unsupported modes are refused before launch, never narrowed silently. The tested version patterns are in `crates/atreon-adapters`. Verify a new minor version before adding it.

## Development workflow

- **Instances.** Source development, the development instance (user `ai-manager-dev`, deployed with `ATREON_DEV_USER=ai-manager-dev scripts/deploy-dev.sh`) and production are separate contexts. Never use production repositories, tokens, credentials, agent state or databases for development or tests.
- **JavaScript.** pnpm only (no npm, npx or corepack). `pnpm-workspace.yaml` enforces the supply-chain rules:
  - a 7-day minimum release age;
  - no trust downgrades;
  - no exotic sub-dependencies;
  - install scripts only when reviewed.
- **Tests.** Routine tests use disposable Git repositories and a fake agent. Live agent tests run only on the development instance.
- **Release evidence.** `scripts/acceptance-evidence.sh` checks instance isolation, startup refusals and installer/upgrade safety on a host with both instances.
