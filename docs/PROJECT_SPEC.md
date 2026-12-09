# MVP: run and direct native agent sessions from any client

One developer can clone repositories into a managed catalog, create a room with one Git worktree per selected repository, explicitly launch Claude Code, Codex or OpenCode on a Linux server, close the client, and return later to the same live terminal or the room's recorded state. The manager does not make AI decisions.

## Priorities

The MVP is delivered **functionality first**: a working UI ↔ server loop comes before security hardening. Two classes of protection are treated differently:

- **Kept in the MVP — data-loss protection.** Never force-remove worktrees, never delete branches, never touch base checkouts implicitly, never let development touch production. These are cheap and their failures are irreversible.
- **Deferred — adversarial hardening.** Protection against a malicious agent or another local user (agent sandboxing, process-split privilege boundaries, systemd hardening, per-client revocable tokens). Each design document lists these under **Future hardening**. They are planned, not dropped.

## Trust model

The MVP is a developer tool for one trusted operator. Agents run as the instance's service user and have the same filesystem and network access as that user, including the ability to reach the manager server and to modify any branch in a room's repositories. The native tools' own approval prompts are the control over agent actions. Repository content, terminal output and agent output are still untrusted data and are rendered safely.

## Product flow

1. Explicitly clone a repository into the managed catalog. Fetch only on operator request; never adopt external checkouts or pull automatically.
2. Create a room: select one or more repositories and base refs. Provision one real linked Git worktree per repository. Show the room as ready only after all worktrees and the private directory are verified.
3. Select an agent and scope. Show the anchor worktree (the launch directory) and whether native resume is available. Start only on explicit user action.
4. Close the browser or desktop client at any time; the agent keeps running. Reopen it, see the same terminal screen and continue. If the server restarted, the run is shown as interrupted; explicitly resume the native session when supported, or start a fresh session with reviewed handoff text.
5. Record room-local findings from the UI, or ask the agent to record one; the agent uses the `atreon finding add` command. Close the room without deleting anything; release its worktrees later as a separate, confirmed operation.
6. Reach the hub and any server development port from the client through a loopback SSH forward, optionally over Tailscale. Closing a tunnel does not stop a service or agent.

The MVP supports a production instance and a separate development instance from the same codebase, as defined in [installation and deployment](INSTALLATION_AND_DEPLOYMENT.md).

## Acceptance criteria

| ID | Observable outcome |
|---|---|
| MVP-01 | One-repo and N-repo rooms use the same layout; Git reports each worktree as linked to the correct base repository; no manager-created symlinks or mirrored room directory. |
| MVP-02 | Each named adapter launches its native tool from the anchor worktree using the documented scope rules. A mode the adapter does not support (for example multi-repo or resume) is refused visibly before launch. The tool version is shown and recorded per run. |
| MVP-03 | Closing and reopening the client while the server runs keeps the agent running, restores a correct terminal screen and attaches without starting another agent. Only one client controls input and terminal size at a time; others watch. |
| MVP-04 | A server restart or crash leaves the run history on disk and marks unfinished runs `interrupted`; the server reruns nothing and no process memory is claimed to be recovered. (Owner decision, 2026-12-09: a web UI tab that shows an interrupted run resumes its native session once, by its exact session ID; see [run states](SESSION_DESIGN.md).) |
| MVP-05 | Findings have stable IDs, a room repository, origin, type, severity and status; they remain visible after closing or releasing the room. |
| MVP-06 | Release never removes a worktree that has an active run, tracked changes, untracked files, an unfinished Git operation, a lock, or commits not reachable from a branch. Ignored files that will be deleted are listed before confirmation. No forced removal; branches and base checkouts are never deleted. A failed release leaves the room closed and can be retried. |
| MVP-07 | A chosen development port is reachable on client loopback through SSH, including over Tailscale where configured, without binding any service publicly. |
| MVP-08 | Manager operations and recovery make no model calls. Agent launch, native resume and handoff delivery require explicit user action, except the resume of an `interrupted` run from the tab that shows it (MVP-04), which continues the same session the operator started and makes no model call to decide it. |
| MVP-09 | Development and production instances run concurrently with separate Linux users, configs, roots, databases, Git clones, native agent state, ports and tokens. Overlapping roots are refused at startup. A token for one instance is rejected by the other. |
| MVP-10 | Installing or upgrading preserves instance data; development builds and tests never modify production. |

## Out of scope

Global repository findings, cross-room finding search, ticket creation/promotion/sync, AI coordination or summaries, provider replacement APIs, cloud/multi-user orchestration, automatic push/PR/merge, portability of native sessions across users or hosts, and survival of agent processes across a server restart or host reboot. A room is not a session, and a finding is not a ticket.
