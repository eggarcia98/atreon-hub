# Launch native tools from an explicit anchor worktree

The hub launches installed tools on the server as the instance's service user. It never substitutes model APIs or emulates native resume.

## Anchor selection

The **anchor** is the worktree used as the tool's working directory. It is chosen deterministically before launch:

1. For a single-worktree scope, use that room worktree.
2. For a multi-repo scope, use the operator's explicit choice if it names a room repository. An invalid choice is rejected; there is no fallback.
3. Otherwise prefer room repositories whose ID is `frontend` or that the operator labeled as frontend in the catalog. Among those (or among all room repositories if none qualify), pick the first repository ID in ASCII order.
4. Verify the chosen path against SQLite and `git worktree list`. Show and record the anchor and the additional directories.

The room root and the base checkouts under `repositories/` are never launch directories.

```text
rooms/payment-outage/
  frontend/       # default anchor when both repositories are selected
  backend/        # additional directory granted to the agent
  .atreon/    # manager files; not passed to the agent
```

## Adapters

Delivery order: Claude Code first, then Codex, then OpenCode.

Before native adapters exist, the server offers one built-in tool, `shell`: an interactive login shell (`/bin/bash -l`, or `/bin/sh`) started in the anchor worktree with the server's `HOME`, `USER`, `LOGNAME`, `PATH` and `LANG`. It follows the same launch rules (anchor only, ready room, one active run) and is useful for manual work in a worktree and for end-to-end testing.

| Adapter | Single worktree | Multi-repo | Native resume | Initial prompt |
|---|---|---|---|---|
| Claude Code | Start in the anchor | `--add-dir <path>` for each other room worktree | Pre-assign the ID with `--session-id <uuid>`; resume with `--resume <uuid>` | Positional prompt argument |
| Codex | Start in the anchor | `--add-dir <dir>` for each other room worktree | `codex resume <id>`, with the ID linked from Codex's session files (see below) | Positional prompt argument |
| OpenCode | Start in the anchor | Unavailable: no option to grant other directories | `--session <id>`, with the ID linked from `opencode session list` (see below) | `--prompt <text>` |

### Claude Code (implemented)

Verified against Claude Code 2.1.332 and its [CLI reference](https://code.claude.com/docs/en/cli-reference):

| Aspect | Behavior |
|---|---|
| Executable | `~/.local/bin/claude` of the service user (native installer), else `PATH`. The symlink is resolved, and `--version` is read again before every launch; the version is stored with each run. |
| Working directory | The anchor worktree. |
| Scope `room` (default) | One `--add-dir <worktree>` per other room worktree. Each directory gets its own flag because `--add-dir` accepts several values, so a later argument could otherwise be read as another directory. |
| Scope `anchor` | No `--add-dir`. |
| New session | `--session-id <uuid>`; the manager generates the UUID and stores it as the session's native ID before the process starts. |
| Resume | `--resume <stored uuid>` in a new run of the same session, with the same anchor and scope. Never `--continue` or "latest". |
| Environment | `HOME`, `USER`, `LOGNAME`, `PATH`, `LANG` from the server, `TERM`, `ATREON_CONFIG` (the instance config, for `atreon finding` and `atreon plan`), `ATREON_TOOL` (the tool's name, recorded as who changed the plan), plus `DISABLE_AUTOUPDATER=1` (no background self-update) and `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1` (read `CLAUDE.md` in added worktrees). No API keys or other variables are passed. |
| Manager instructions | `--append-system-prompt <text>` on new and resumed runs, unless the operator turns it off: the room's repositories, the [plan rules](SESSION_DESIGN.md#the-plan-is-the-handoff) and how to record a finding, with the absolute path of the server's `atreon` binary. Azure DevOps is taught by the global `atreon-azure` skill instead ([integrations](INTEGRATIONS.md)). |
| Readiness | Reports whether `~/.claude/.credentials.json` exists (checks presence only, never reads it) and whether the version is in the tested list. Neither blocks a launch; both are shown as warnings. |
| Initial prompt | A confirmed handoff only, for a new session: the last argument, after every option, so it is never read as an `--add-dir` directory. The text always starts with `Handoff for`, and the adapter refuses any prompt that starts with `-`, is empty or contains NUL. Refused when resuming. |

`--append-system-prompt` and the positional prompt are listed in the `claude --help` output of 2.1.333 and were verified end to end on the development instance with 2.1.332 (phase P6).

### Codex (implemented)

Verified end to end on the development instance with Codex CLI 0.172.0 (launch, room-wide access, findings, handoff, Stop with no leftover processes), against `codex --help` and `codex resume --help` and the [Codex configuration reference](https://developers.openai.com/codex/config-reference):

| Aspect | Behavior |
|---|---|
| Executable | `~/.local/bin/codex` of the service user (standalone installer), else `PATH`. Resolved and re-read with `--version` before every launch, like Claude Code. |
| Working directory | The anchor worktree. |
| Scope `room` (default) | `--sandbox workspace-write` plus one `--add-dir <worktree>` per other room worktree. Codex exits at startup if `--add-dir` is given under its read-only default for untrusted directories (each new room worktree is untrusted); workspace-write is the narrowest mode that allows the granted directories. Approval prompts are unchanged. Approved by the owner during the Codex slice. |
| Scope `anchor` | No `--add-dir` and no sandbox option: Codex applies its own default. |
| Background server | Always `--no-daemon`. Since 0.157, Codex otherwise hands work to a shared background server that keeps running after the terminal closes and outside the run's process group, so Stop could not end it. |
| Updates | `-c check_for_update_on_startup=false` on every launch. |
| Manager instructions | `-c developer_instructions="<text>"` (a single-line TOML string), unless the operator turns it off. For that run it replaces any `developer_instructions` set in the service user's own Codex config. |
| Environment | `HOME`, `USER`, `LOGNAME`, `PATH`, `LANG` from the server, `TERM`, `ATREON_CONFIG` and `ATREON_TOOL`. No API keys. |
| Readiness | Runs `codex login status` and reports whether it succeeds; the manager never reads Codex credentials. Not logged in and untested versions are warnings, not blocks. |
| Approvals and sandbox | No `--ask-for-approval` or bypass option is passed, and `--sandbox` only as described for scope `room`; Codex otherwise applies the service user's own configuration and prompts. Codex may ask once whether to trust a new worktree directory; the operator answers in the terminal. |
| Initial prompt | A confirmed handoff, for a new session, as the last argument. Same checks as Claude Code. |
| Resume | Codex 0.172.0 cannot be given a session ID at launch, so the server links it afterwards: every few seconds it checks recent Codex sessions without a native ID and reads the first line of Codex's session files (`~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`, a `session_meta` record with the conversation ID, start time and working directory). The earliest conversation started in the session's anchor worktree after the session was created, and not linked to another session, is recorded. One room has one active agent run at a time and each anchor is its own directory, so the match is unambiguous, unless Codex is also started by hand in the room's console in the same worktree; that conversation could then be linked instead. Codex writes the file after the first message, so a session is linked once it has been used. Resume runs `codex resume [options] <id> [prompt]`. The session-file format is internal to Codex: it is verified per version, and a file that does not match is ignored rather than guessed. Nothing is read from terminal output. |

Every flag in the table above must be confirmed against the installed version during the adapter's slice. Anything not confirmed is shown as unavailable for that adapter, never guessed. References: [Claude Code CLI reference](https://code.claude.com/docs/en/cli-reference), [Codex CLI reference](https://developers.openai.com/codex/cli/reference), [OpenCode CLI](https://opencode.ai/docs/cli/).

### OpenCode (implemented)

Verified end to end on the development instance with OpenCode 1.19.6 (launch, handoff with the repository description, Stop with no leftover processes), against `opencode --help` and `opencode run --help` and the [OpenCode documentation](https://opencode.ai/docs/):

| Aspect | Behavior |
|---|---|
| Executable | `~/.opencode/bin/opencode` (installer location), then `~/.local/bin/opencode`, then `PATH`. Resolved and re-read with `--version` before every launch. |
| Working directory | The anchor worktree. |
| Scope | Anchor only. OpenCode has no option to grant other directories, and its documentation treats each Git repository (with its worktrees) as one project. A room-wide launch over several repositories is refused, not silently narrowed; the UI always sends anchor-only access for this tool. |
| Initial prompt | A confirmed handoff, for a new session, with `--prompt <text>`. Same checks as the other adapters. |
| Manager instructions | Not passed. OpenCode documents instruction files and config files, but no per-launch option or variable for inline text. `ATREON_CONFIG` is still set, so the agent can run `atreon finding add` when the operator asks for it by name, and the handoff and plan rules reach it through the managed `atreon-handoff` and `atreon-plan` skills. |
| Environment | `HOME`, `USER`, `LOGNAME`, `PATH`, `LANG` from the server, `TERM`, `ATREON_CONFIG` and `ATREON_TOOL`. No API keys. |
| Readiness | Version, tested status, and whether OpenCode's credentials file (`$XDG_DATA_HOME/opencode/auth.json`, by default `~/.local/share/opencode/auth.json`) exists and is not an empty object. Only its size is checked; the file is never read. It does not say which providers are signed in. |
| Updates | Follow the service user's `update` setting in `~/.config/opencode/opencode.json` (default `notify`: shows an update before installing). No per-launch option is passed. |
| Approvals | No `--auto` or other approval option is passed; OpenCode applies the service user's permission configuration. |
| Resume | A new session's ID cannot be assigned at launch, so the server links it afterwards with OpenCode's own command: every 12 seconds, for sessions up to two hours old that have no native ID, it runs `opencode session list --format json -n 20` in the session's anchor worktree (OpenCode lists sessions per directory; the command has a 10-second timeout) and records the earliest conversation created there after the session, not linked to another session. Resume runs `opencode --session <id>`. The TUI ignores `--prompt` when it resumes (verified with 1.19.6), so a handoff into a resumed session runs two steps in the same terminal: `opencode run --session <id> <text>` sends it (the reply streams in the terminal; tools that need approval cannot be approved in this step), then `opencode --session <id>` opens the TUI on that conversation. The steps run through `/bin/sh -c` with the executable, ID and text as positional parameters, never as shell text. |

## Conversation titles

The room window lists conversations by the title the agent gave them. Titles are read on request from each agent's own records, never from terminal output, and are shown only: control characters are removed and they are cut to one line of at most 80 characters. A conversation without a title shows its agent and start time.

| Agent | Source | Verified |
|---|---|---|
| Claude Code | The last `{"type":"ai-title","aiTitle":…}` line of `~/.claude/projects/*/<session-id>.jsonl`, from the last and first 2 MiB of the file | 2.1.332 |
| Codex | The thread name Codex shows (generated by Codex or set with a rename): the newest `{"id":<session-id>,"thread_name":...}` line in the last 4 MiB of `~/.codex/session_index.jsonl`. Without one, the first message the operator typed: the first `event_msg` record whose payload is a `user_message`, in the first 1 MiB of its `rollout-*-<session-id>.jsonl` | Not against a release; the index format is taken from Codex's files as other tools read them, and an entry that does not match is ignored |
| OpenCode | The `title` field of `opencode session list --format json` in the anchor worktree | Not yet confirmed on a live listing |

## Global skills

The Agents page lists the skills in the service user's global skill folders and which agents can see each one. A skill is a directory with a `SKILL.md` whose YAML front matter gives `name` and `description`; only direct children of a folder count, and hidden entries and folders without a `SKILL.md` (for example Claude Code's own `synced/`) are skipped. Skills with the same `name` in several folders are shown as one row with every location. Skill files are read as data and never executed.

| Folder | Read by | Source |
|---|---|---|
| `~/.claude/skills/<name>/SKILL.md` | Claude Code; OpenCode (compatibility) | Verified with Claude Code 2.1.335; OpenCode documentation, and OpenCode 1.19.6 saw a skill written here and in `~/.agents/skills` |
| `~/.agents/skills/<name>/SKILL.md` | Codex; OpenCode (compatibility) | Verified with Codex 0.172.0; OpenCode documentation |
| `/etc/codex/skills/<name>/SKILL.md` | Codex (all users) | Codex documentation |
| `$XDG_CONFIG_HOME/opencode/skills/<name>/SKILL.md` (default `~/.config`) | OpenCode | OpenCode documentation |

**Adding a skill.** The operator writes the name, a one-line description and the instructions (a standard template is pre-filled) and chooses which agents get it. The hub writes a plain `SKILL.md` (front matter with `name` and `description`, then the instructions) into each chosen agent's folder: `~/.claude/skills/<name>/` for Claude Code and `~/.agents/skills/<name>/` for Codex. OpenCode reads both of those folders, so it gets every skill written for either agent; a skill for OpenCode alone goes to its own folder. The hub never creates symbolic links, and a name already used in any agent's folder is refused, so an existing skill is never replaced and two different skills never share a name. Choosing Claude Code and Codex writes two copies.

**Editing a skill.** Editing changes the description and instructions of every copy at once, keeps the other front matter fields (such as `license` or `allowed-tools`) and writes through a temporary file. The agents checked are exactly the agents with access: a newly checked agent gets a new copy, and an unchecked agent loses the copy written for it (Claude Code's in `~/.claude/skills`, Codex's in `~/.agents/skills`, OpenCode's own), which is deleted with every file in its folder after the new text is written. OpenCode keeps access while Claude Code or Codex has it, because it reads their folders. A save is refused when any copy changed since it was opened, copies outside the service user's home (such as `/etc/codex/skills`) are never changed, and a skill with files besides `SKILL.md` is not copied to another agent (copy its folder by hand).

**Skills the hub manages.** The server writes `atreon-plan` ([room plans](ROOM_DOCS.md), which are also the [handoff](SESSION_DESIGN.md#the-plan-is-the-handoff)) at every start and removes the `atreon-handoff` skill of earlier versions, and integrations may write a skill of their own, such as `atreon-azure` when Azure DevOps is connected ([integrations](INTEGRATIONS.md#the-atreon-azure-skill)). It goes to `~/.claude/skills/` and `~/.agents/skills/`, and the first line of its instructions is an *Atreon Hub managed* marker. Only folders with the marker are rewritten or removed by the hub; a skill of the same name without it is never replaced.

**Deleting a skill.** After the operator confirms, the hub deletes every copy in the service user's home, with every file in each folder; a link is removed, not what it points to. Copies outside the home (such as `/etc/codex/skills`) are kept and shown in the confirmation. A delete is refused when any copy changed since the confirmation was opened.

Limitations, shown here rather than guessed:

- Verified on the development instance with a test skill written to `~/.claude/skills` and `~/.agents/skills`: Claude Code 2.1.335, Codex 0.172.0 and OpenCode 1.19.6 all used it. Which of the two folders OpenCode read is not known, and OpenCode's own folder and `/etc/codex/skills` come from documentation only. Older Codex releases used `~/.codex/skills`; it is not listed until a tested version is shown to read it.
- Project skills (`.claude/skills`, `.agents/skills`, `.opencode/skills` inside a repository), plugin skills, skills bundled inside a tool, extra paths from a tool's configuration and skills a tool disables in its configuration are not shown.
- OpenCode also accepts loose `*.md` files in a skills folder; only `<name>/SKILL.md` directories are listed.

## Version policy (MVP)

- Resolve the executable to its real absolute path once per launch and record the path and `--version` output with the run. Claude Code's native installer places a symlink in `~/.local/bin/` that points into a versions directory; recording the resolved path shows which version actually ran.
- Each adapter has a compiled-in list of tested version patterns (`TESTED_CLAUDE_VERSIONS` and the like in `crates/atreon-adapters`). A pattern covers every patch release of a verified minor version: Claude Code `2.1.*`, Codex `0.172.*`, OpenCode `1.19.*`. Patch releases ship fixes and small additions; minor releases (and, for Codex, which is still `0.x`, each new minor number) are where command-line options and the session files the hub reads are most likely to change, so a new minor version is verified before it is added. An untested version still launches, with a visible "untested version" warning. The hub reads session files and listings defensively: a record that does not match the expected format is ignored, never guessed. Modes the adapter cannot perform (see table) are refused before launch; for example, the shell refuses resume.
- Turn off tool self-updates for service users where the tool supports it, so the version does not change between launches without the operator's knowledge. For Claude Code, every launch sets `DISABLE_AUTOUPDATER=1`; an operator who runs `claude` directly as the service user can still update it, which the next launch detects and records.

## Common adapter contract

- **Preflight** reports: executable path and version, whether credentials are present, anchor and extra directories, available scopes, initial-prompt support and resume support.
- **Launch** uses an absolute executable, an explicit argument vector and a controlled environment (`HOME`, `PATH`, `TERM`, `LANG`, plus adapter-specific variables). Prompts and paths are never shell text.
- **Native ID** is captured only through a supported mechanism (for example pre-assigned with `--session-id`), never scraped from terminal output. It is stored with the session.
- **Resume** targets only that exact ID, with the same anchor and scope. If unavailable, the UI offers a fresh session or a handoff.
- **Errors** are reported clearly (missing binary, not logged in, mode unsupported, session not found). Never auto-approve prompts, retry an ambiguous launch, switch tools or widen access.

Native credentials and history live in the service user's home, so production and development never share them.

## Signing in

The **Sign in** button on each agent card runs that agent's own login command as the service user, in its home, in a terminal of its own:

| Agent | Command | Flow |
| --- | --- | --- |
| Claude Code | `claude auth login` | Shows a URL; the operator opens it and pastes the code back. Verified with 2.1.335. |
| Codex | `codex login --device-auth` | Shows a code to enter in the browser. Plain `codex login` waits for a redirect to `localhost` on the server, which a browser on the client cannot reach through the SSH tunnel. The option is listed by `codex login --help` of 0.172.0; the full sign-in is not yet verified. |
| OpenCode | `opencode auth login` | Asks for a provider, then signs in to it. Verified with 1.19.6 (OpenCode provider, API key). |

The sign-in terminal belongs to no room: it is not recorded in the database and has no output log, because its screen can show sign-in codes. Each agent has at most one; asking again attaches to it, and closing the dialog stops it. It ends when the server stops. The agent writes its credentials itself; the hub never reads, copies or stores them. Signing in from a shell (`sudo -iu ai-manager-dev claude auth login`) still works.

## Installing

An agent that is not installed has an **Install** button on its card. It runs the vendor's official installer as the service user, in its home and without root, in a terminal of its own like a sign-in:

| Agent | Installer | Installs to |
| --- | --- | --- |
| Claude Code | `https://claude.ai/install.sh` with `bash` ([setup](https://code.claude.com/docs/en/setup)) | `~/.local/bin/claude` |
| Codex | `https://chatgpt.com/codex/install.sh` with `sh` ([Codex CLI](https://developers.openai.com/codex/cli)) | `~/.local/bin/codex` |
| OpenCode | `https://opencode.ai/install` with `bash`, with `OPENCODE_INSTALL_DIR=~/.opencode/bin` | `~/.opencode/bin/opencode` |

The script is downloaded over HTTPS (TLS 1.2 or later) to a private temporary file and run only when the download completed, so a cut connection never runs half a script; it is never piped into a shell. The dialog shows the address before anything runs. An install is refused when the agent is already available (agents update themselves or with their own command). After the installer ends, the hub detects the agent again, so it is available without restarting the server; the operator then signs in. The install terminal, like the sign-in terminal, belongs to no room, is not logged and stops when the dialog is closed.

Limitations:

- The hub trusts the vendor's script and its HTTPS server; it does not check a signature or checksum, because the vendors publish none for these scripts.
- Installers need `curl` and, for Claude Code and OpenCode, `bash` on the server.
- The installed version is whatever the vendor serves at the time; it may be newer than the [tested versions](#version-policy-mvp) and is then shown as not verified.
- Installs through these scripts have not yet been run end to end on the development instance.

## Future hardening

| Item | What it adds |
|---|---|
| Landlock confinement per run | Agents can access only the anchor, extra directories and their native state. |
| Capability matrix per version | Probe and record evidence for each capability; untested versions get only proven capabilities. |
| Self-update detection | Invalidate recorded capabilities when the executable or its configuration changes. |
| Instruction-discovery checks | Verify that each tool reads repository guidance files (such as `CLAUDE.md` or `AGENTS.md`) from every extra directory. |
| Multi-repo for OpenCode | Enable once a supported cross-directory mechanism is verified (for example, scoped `external_directory` permission rules delivered per launch). |
| OpenCode instructions | Deliver finding instructions once OpenCode offers a documented per-launch mechanism (for example, through its plugin hooks or server API). |
| Codex session capture through a documented API | Replace reading session files with a documented mechanism (a trusted `SessionStart` hook, or a future option to pre-assign the ID). |
