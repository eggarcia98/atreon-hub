# Launch native tools from an explicit anchor worktree

The manager launches installed tools on Ubuntu as the instance's service user. It never substitutes model APIs or emulates native resume.

## Anchor selection

The **anchor** is the worktree used as the tool's working directory. It is chosen deterministically before launch:

1. For a single-worktree scope, use that task worktree.
2. For a multi-repo scope, use the operator's explicit choice if it names a task repository. An invalid choice is rejected; there is no fallback.
3. Otherwise prefer task repositories whose ID is `frontend` or that the operator labeled as frontend in the catalog. Among those (or among all task repositories if none qualify), pick the first repository ID in ASCII order.
4. Verify the chosen path against SQLite and `git worktree list`. Show and record the anchor and the additional directories.

The task root and the base checkouts under `repositories/` are never launch directories.

```text
tasks/task-102/
  frontend/       # default anchor when both repositories are selected
  backend/        # additional directory granted to the agent
  .ai-manager/    # manager files; not passed to the agent
```

## Adapters

Delivery order: Claude Code first, then Codex, then OpenCode.

Before native adapters exist, the server offers one built-in tool, `shell`: an interactive login shell (`/bin/bash -l`, or `/bin/sh`) started in the anchor worktree with the server's `HOME`, `USER`, `LOGNAME`, `PATH` and `LANG`. It follows the same launch rules (anchor only, ready task, one active run) and is useful for manual work in a worktree and for end-to-end testing.

| Adapter | Single worktree | Multi-repo | Native resume | Initial prompt |
|---|---|---|---|---|
| Claude Code | Start in the anchor | `--add-dir <path>` for each other task worktree | Pre-assign the ID with `--session-id <uuid>`; resume with `--resume <uuid>` | Positional prompt argument |
| Codex | Start in the anchor | `--add-dir` for other worktrees, if confirmed on the installed version | Exact-ID resume, if the ID can be captured reliably | Positional prompt argument |
| OpenCode | Start in the anchor | Unavailable until a supported mechanism is confirmed | Exact-ID session option, if confirmed | Prompt option, if confirmed |

Every flag above must be confirmed against the installed version during the adapter's slice. Anything not confirmed is shown as unavailable for that adapter, never guessed. References: [Claude Code CLI reference](https://code.claude.com/docs/en/cli-reference), Codex CLI reference (official link to be confirmed in the Codex slice), [OpenCode CLI](https://opencode.ai/docs/cli/).

## Version policy (MVP)

- Resolve the executable to its real absolute path once per launch and record the path and `--version` output with the run. Claude Code's native installer places a symlink in `~/.local/bin/` that points into a versions directory; recording the resolved path shows which version actually ran.
- Each adapter has a compiled-in list of tested versions. An untested version still launches, with a visible "untested version" warning. Modes the adapter cannot perform (see table) are refused before launch.
- Turn off tool self-updates for service users where the tool supports it, so the version does not change between launches without the operator's knowledge.

## Common adapter contract

- **Preflight** reports: executable path and version, whether credentials are present, anchor and extra directories, available scopes, initial-prompt support and resume support.
- **Launch** uses an absolute executable, an explicit argument vector and a controlled environment (`HOME`, `PATH`, `TERM`, `LANG`, plus adapter-specific variables). Prompts and paths are never shell text.
- **Native ID** is captured only through a supported mechanism (for example pre-assigned with `--session-id`), never scraped from terminal output. It is stored with the session.
- **Resume** targets only that exact ID, with the same anchor and scope. If unavailable, the UI offers a fresh session or a handoff.
- **Errors** are reported clearly (missing binary, not logged in, mode unsupported, session not found). Never auto-approve prompts, retry an ambiguous launch, switch tools or widen access.

Native credentials and history live in the service user's home, so production and development never share them. Logging a tool in for a service user is a one-time operator step, for example `sudo -iu ai-manager-dev claude`.

## Future hardening

| Item | What it adds |
|---|---|
| Landlock confinement per run | Agents can access only the anchor, extra directories and their native state. |
| Capability matrix per version | Probe and record evidence for each capability; untested versions get only proven capabilities. |
| Self-update detection | Invalidate recorded capabilities when the executable or its configuration changes. |
| Instruction-discovery checks | Verify that each tool reads repository guidance files (such as `CLAUDE.md` or `AGENTS.md`) from every extra directory. |
| Multi-repo for OpenCode | Enable once a supported cross-directory mechanism is verified. |
