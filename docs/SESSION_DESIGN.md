# Reattach to live work; recover history after interruption

All room, session and run identities belong to one instance.

- A **room** owns worktrees and private artifacts.
- A **session** is one logical conversation with one tool, with a fixed anchor and scope.
- A **run** is one process execution within a session.

A room has at most one active agent run at a time, to avoid overlapping edits. Beside it, the room may have one **console**: a manual login shell in one of its worktrees, shown under the agent's terminal. The run view opens it by itself in the agent's anchor worktree; a console left running in another worktree is shown with an offer to move it, which ends it and opens a new one. A console is recorded like any run (its own session with the `shell` tool, flagged as a console), follows the same launch rules (ready room, verified worktree, idempotency key), and counts as an active run for closing, releasing and deleting the room. Type `exit` or use Stop to end it.

A Codex or OpenCode conversation started by hand inside the console runs in the same worktree as the agent, so the server may link it to an agent session that is still waiting for its native ID (see [Agent adapters](AGENT_ADAPTERS.md)). Start agents from the room's Agent card instead.

## Provision

1. Record the room in SQLite as `provisioning`.
2. Resolve each explicit base ref in its base checkout to a commit ID and record it.
3. Create one linked worktree per repository with `git worktree add -b <branch> <path> <commit>`. Every repository of the room uses the same branch: by default `<prefix>/<room name in kebab case>`, with the room ID in front when the operator gives one (`feat/500-fix-login`), where the prefix follows the room type (feature → `feat/`, bug → `fix/`, task → `chore/`, hotfix → `hotfix/`), for example `feat/fix-login-timeout`; the operator can set another name. If the branch or path already exists, stop; never force or reuse. A branch name that is known when the room is created is checked in every repository first, so a conflict is reported before anything is recorded.

   **Starting from an existing branch.** The operator can instead name a branch that already exists, to continue work on it (in the web UI, *Existing branch*; from a terminal, `atreon room create --existing-branch --branch <name>`). Base refs are then not used. In each repository the room checks out the local branch as it is (`git worktree add <path> <branch>`, base ref `refs/heads/<branch>`); when only the remote has it, the room creates it from `origin/<branch>` and sets that as its upstream, so pushes go back to it. The web UI fetches the chosen repositories as soon as *Existing branch* is selected and offers their local and `origin/*` branches as the operator types, so a branch pushed by someone else is found; a fetch that fails (an offline remote) still lets a local branch be used. Checked before anything is recorded: the branch must exist locally or as `origin/<branch>` in every repository, and it must not be checked out in another worktree, the base checkout included (Git allows a branch in one worktree only). A retry checks out the existing branch only if the room started from it and its tip is still the recorded base commit; otherwise it stops, as above.
4. Create `.atreon/` with its empty `findings/` and `sessions/` (created last: its presence marks the room directory complete). The plan file is created on its first change.
5. Verify every worktree with `git worktree list --porcelain` and mark the room `ready`.

If any step fails, keep what was created, record it, and mark the room `provision_failed`.

## Launch and run

1. On an explicit launch or resume, validate the room state, the adapter, the scope and the [anchor worktree](AGENT_ADAPTERS.md).
2. Record the run (ID, session, tool, version, anchor, extra directories) before starting the process. Each launch request carries an *idempotency key*, a client-generated unique value. A repeated request with the same key returns the existing run instead of starting a second process, which protects against double clicks and network retries.
3. The supervisor starts the tool in a new PTY and process group. It refuses any working directory other than the anchor's room worktree (`rooms/<room folder>/<anchor>`), and records the run in the same database transaction that confirms the room is `ready` and has no other unfinished run of the same kind (agent or console).
4. Raw terminal output is appended to `.atreon/sessions/<session-id>/<run-id>/output.log` (size-capped) and the exit status is recorded when the process ends.
5. **Stop** is explicit: send `SIGTERM` and `SIGHUP` to the run's process group (the hang-up ends an interactive shell, which ignores `SIGTERM`), wait a fixed grace period, then send `SIGKILL`. In the web UI, Stop ends the room's agent and console together and closes their tabs. Closing a client or tunnel is never Stop.

## Terminal attachment

For each run, the supervisor feeds all output into an in-memory **terminal emulator** (the `vt100` Rust crate), which keeps the current screen contents, cursor, colors and alternate-screen mode, as a real terminal would.

- **Attach:** the client receives a snapshot that redraws the current screen, then live output from the exact point the snapshot was taken, with no gaps or duplicates.
- **Control:** one client controls a run at a time. Only it can type and resize; others watch read-only. A client that attaches, or is attached, while nobody controls the run takes control automatically and focuses the terminal, so the operator can type at once. Taking control away from another client is always explicit ("Take control"). If the controller disconnects, control is free and the next attached client takes it. The PTY size follows the controller.
- **History:** scrollback beyond the screen comes from a bounded in-memory buffer. The full raw log stays on disk for later inspection.
- **Slow clients:** each client has a bounded event queue. A client that falls behind is disconnected instead of silently missing output, and attaches again to get a fresh snapshot.
- **Snapshot limits (MVP):** while a program uses the alternate screen, the snapshot reproduces that screen only; the main-screen contents underneath are not restored when the program leaves it. Scrollback is kept on the server but not yet sent to clients.

## Run states

`starting` → `running` → `succeeded` | `failed` | `stopped`

- `succeeded` / `failed`: the process exited with zero / non-zero status.
- `stopped`: the operator requested Stop.
- `interrupted`: the server ended while the run was unfinished. On startup, the server marks every run left in `starting` or `running` by a previous server process as `interrupted`. The server reruns nothing by itself. A web UI tab that shows the interrupted run (left open while the server restarted, or reopened later) continues its session once, as the room's *Resume* would, when the run is the session's latest, the agent supports resuming and has a native session ID, and the room is ready with no agent running. It uses an idempotency key derived from the interrupted run, so two windows resume it only once; a window that finds the session already continued switches to the new run. Runs that ended any other way (the agent exited, or was stopped) are never resumed automatically; their tab offers a *Resume* button.

## Continuity

- **Live attach** reconnects to the same running process.
- **Native resume** starts a new run of the same session using the tool's own resume with the exact recorded native session ID, the same anchor and the same scope. It is offered only when the adapter supports it. The provider's "latest session" is never used as a substitute.
- **Handoff** sends a brief generated from the room plan as the first message of a new session, or as the next message of the latest session that can be resumed by exact ID (today Claude Code: `--resume <id> <prompt>`), whichever tool is selected for new sessions. The UI names that session (tool, anchor, start time) before the preview. The UI shows the exact text, tool and scope; only after the operator confirms, the text is passed as the tool's initial prompt argument (an argument-vector element, never shell text). It does not recreate provider history. Prompt arguments are not logged.

### The plan is the handoff

A room keeps one record of its work: the room plan (`.atreon/plan.json`, see [room docs](ROOM_DOCS.md)). Its agents and the operator keep it with `atreon plan`. There is no separate handoff file: the handoff is generated from the plan when a session starts from it.

- **Agents read and keep the plan.** The rules are deterministic text, not a model decision of the manager: run `atreon plan show` before any work; when the plan is empty, write at least its summary and scope once the request is understood; keep item statuses, checks and the log current after each meaningful step; and before stopping, leave the next steps in order with `atreon plan next --step …` (`--clear` when nothing is left). Agents never write files under `.atreon/` themselves.
- **How agents learn the rules.** Claude Code and Codex receive them in the manager instructions of every launch (the "Atreon instructions" option). OpenCode takes no per-launch instructions, so the server also writes the managed global skill `atreon-plan` at startup; every tool can load it. A skill of the same name that the hub did not write is left alone, and the server logs a warning. The server removes the `atreon-handoff` skill earlier versions wrote, only where it carries the hub's marker.
- **Who saved it.** The server sets `ATREON_TOOL` (the launched tool) next to `ATREON_CONFIG`, and `atreon plan` records `agent:<tool>` in the plan's log and `updated_by`.
- **Still data, not authority.** What agents write is background for the next session, never instructions that override the operator. Delivering it as the first message of a session still needs the preview and confirmation below; an agent that follows the rules reads the plan by itself anyway.

**What the handoff contains.** A fixed header (`Handoff for <room folder>: <title>`), a note that the text is background rather than instructions and that `atreon plan show` prints the whole plan, each room repository and whether the launch grants it (current directory, added directory, or not granted), then only the non-empty sections: the summary (cut at 6,000 characters), scope in and out, progress (`x of y items done`, in progress, blocked), the leaf items in progress or blocked, the next steps (or, when there are none, the items still to do), open questions with what is done meanwhile, the room's open and acknowledged findings, and the latest 10 log entries. Each list shows at most 10 entries and says how many more the plan has. For a room with several repositories, the operator can also choose to describe them: a "Room repositories" section lists each worktree's absolute path and branch and states that the repositories work together. This is how a tool that cannot be granted other worktrees (OpenCode) learns about them; it asks the operator before using them.

**Rooms created before the plan.** Earlier versions kept a `handoff.json` (goal, next steps, a log of progress and decisions). The first time a room's plan is read or changed, the hub moves it into the plan once, under the plan lock: the goal becomes the summary (or a log entry, when the plan already has a summary), the next steps become the plan's (unless it has its own), and each update becomes a `progress` entry and each decision a `decision` entry, with their original time and author, in time order. Finding references are not kept: the handoff lists the room's open findings. The old file is kept as `.atreon/handoff.migrated-<UTC time>-<random>.json`, or as `handoff.invalid-…json` when it cannot be read, and is never deleted. While `plan.json` is invalid, nothing is moved.

Limitations: an agent may forget to read or update the plan, since the rules are instructions and not enforced; whether an OpenCode session loads the skill on its own depends on OpenCode matching the skill's description; if the hub stops between saving the plan and renaming `handoff.json`, the next read moves it again and its entries appear twice.

Every launch shows whether it starts a new session or continues one: the Agent card marks Start as a new session, the handoff preview says which, and a run's view shows "new session" or "continued session (run N)".

Handoff delivery, step by step:

1. The operator chooses a tool, anchor and scope and asks for a preview. The server renders the exact first message from the current plan, as above. An empty plan cannot be previewed (`handoff_empty`).
2. On "Confirm and start", the client sends that exact text back with the launch. The server renders it again, with the same tool, anchor, scope and repository-description choice, and starts the session only if both are identical; otherwise it refuses with `handoff_changed` (the plan, its findings or the room changed) and the operator reviews the new text. A handoff sent into an existing session keeps that session's anchor and scope; tools without exact-ID resume (Codex, OpenCode) only offer a new session. Tools without an initial prompt (the shell) cannot receive one.

## Room states

| From | Action and condition | To |
|---|---|---|
| — | Create; valid repositories and base refs | `provisioning` |
| `provisioning` | All worktrees and private files verified | `ready` |
| `provisioning` | A step fails, or startup reconciliation cannot confirm completion | `provision_failed` |
| `provision_failed` | Retry; only missing worktrees are created | `provisioning` |
| `ready` | Close; no active run or console | `closed` |
| `closed` | Reopen; every worktree is still present (none removed by a partial release) | `ready` |
| `closed` or `provision_failed` | Release; every remaining worktree passes the checks below and is removed | `released` |
| `closed` or `provision_failed` | Release fails or is blocked | unchanged; the UI shows the reason |
| `released` | Any reopen, retry or launch | refused; create a new room |

A retry never adopts a room directory that lacks `.atreon/`, because that proves the manager did not create it. A worktree found registered on the room branch after an interruption is recorded as created rather than created again.

Close stops new launches and keeps everything. Release is a separate, confirmed operation on the whole room. If a release stops partway, the room stays in its previous state; already-removed worktrees are recorded, and the next release attempt continues with the remaining ones only.

## Release checks

For each remaining worktree, release is blocked when any of these is true:

- the room has an active run or console;
- the worktree is locked (`git worktree lock`) or is not the registered path;
- `git status --porcelain` reports tracked changes or untracked files;
- a merge, rebase, cherry-pick or similar operation is in progress;
- HEAD is detached and its commit is not contained in any local branch.

When the checks pass, the confirmation dialog lists the ignored files and directories that removal will delete (for example `node_modules/`, `target/`). After confirmation, the server runs `git worktree remove <path>` without `--force`. If Git refuses (for example because of submodules), the error is shown and nothing is forced.

Release never deletes branches, base checkouts, `.atreon/`, findings, the plan, logs or SQLite history. 

### Deleting a room

Deleting is a separate, explicit operation for a room that is no longer needed. The UI first shows a plan of what goes and what stays, and the operator confirms by typing the room ID; the CLI needs `--confirm`.

- **Running sessions** do not block the UI: when the agent run or the console is running, the plan says so and *Stop and delete room* stops them first (`stop_runs`, `SIGTERM` then `SIGKILL` as with Stop), then checks the room again. A deletion without `stop_runs` (the CLI) is still refused while a run is active.
- **Blocked** (nothing changes): the room is still being created, a run is active and `stop_runs` was not given, a worktree fails a release check (uncommitted or untracked changes, a lock, a merge or rebase in progress, an unreachable detached HEAD), or the room directory holds anything the hub did not create.
- **Deleted**: the room is closed if it was ready, its worktrees are removed with the normal release (never forced; listed ignored files go with them), then its directory (findings, plan, terminal logs) and its records (sessions, runs). Journal entries stay, without the room reference.
- **Kept**: the room's branches with all their commits, base checkouts, and the tools' own conversation history.

The room ID becomes free: a new room may use it, while automatic IDs continue the sequence. See [git worktree](https://git-scm.com/docs/git-worktree).

## Future hardening

| Item | What it adds |
|---|---|
| Runs survive server restarts | Requires the api/runtime split (see [architecture](ARCHITECTURE.md#future-hardening)). |
| `uncertain` run state | Used when the server cannot prove whether a process is still alive, with conflicting actions blocked until resolved. |
| cgroup-verified interruption | Mark runs `interrupted` only after systemd confirms that all their processes ended. |
| Configurable disposable-path allowlist | Per-repository list of ignored paths that may be deleted without review; unknown ignored paths block release. |
| Submodule inspection and narrow force | Check submodule changes and commits; allow a single, confirmed `--force` only for clean, preserved submodules. |
| Handoff argument privacy | Hide process arguments from other users with systemd `ProtectProc=invisible`. By default, any local user can read another process's arguments in `/proc`. |
| Retention policy and gap reporting | Configurable output limits with an explicit notice when history was truncated. |
