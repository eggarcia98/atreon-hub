# MVP: manage native agent sessions from a Mac

One operator can select registered repositories, create an isolated task, explicitly launch Claude Code, Codex, or OpenCode on Ubuntu, and return later to the task and its recorded state. The manager does not make AI decisions.

## Product flow

1. Register a repository in its primary checkout and select one or more repositories and explicit base refs for a task.
2. Provision one real linked Git worktree per selected repository. Show the task as ready only after all worktrees and private directories are verified.
3. Select an agent and supported launch scope. Show its effective working directory and whether native resume is available. Start only on explicit user action.
4. Reopen the client and inspect status, attach to a live run, or explicitly request a supported native resume. If neither is available, start a fresh session with reviewed handoff context.
5. Record and view private, task-local findings. Close the task without deleting its worktrees or history; release worktrees separately when safe.
6. Reach an Ubuntu development service from the Mac using a loopback SSH forward, optionally over Tailscale. Closing a tunnel is not stopping a service or agent.

The MVP also supports an installed production instance and a separate development instance using the same codebase, with mandatory isolation as defined in [installation and deployment](INSTALLATION_AND_DEPLOYMENT.md).

## Acceptance criteria

| ID | Observable outcome |
|---|---|
| MVP-01 | One-repo and N-repo tasks use the same layout; Git reports each workspace as linked to the correct primary repository; no manager-created symlinks or mirrored task directory. |
| MVP-02 | Each named adapter launches a supported native tool using the documented scope rules; an unsupported scope/version is refused visibly before launch. |
| MVP-03 | Disconnecting and reopening the client preserves a healthy runtime's execution and replays recorded output without starting another agent. |
| MVP-04 | A runtime interruption leaves durable history and a truthful interrupted/uncertain status; no implicit rerun or claim of recovering process memory. |
| MVP-05 | Findings have stable IDs, associated repositories, type, severity, and status; they remain visible after closing a task or safely releasing worktrees. |
| MVP-06 | Dirty, locked, active, unverified, or unpreserved worktrees are not removed; partial provisioning or cleanup is recoverable without deleting the primary checkout. |
| MVP-07 | A chosen development port is accessible on Mac loopback through SSH, including over Tailscale where configured, without making the service public. |
| MVP-08 | Manager operations and recovery work without model calls; agent launch and provider-native resume require user authorization. |

| MVP-09 | Concurrent development and production instances have independent identities, roots, databases, Git stores, native agent state, ports and sockets; overlapping roots and unauthorized access are refused. |
| MVP-10 | Local installation and upgrades preserve instance data; development builds and tests never mutate production. |

## Out of scope

Global repository findings, cross-task finding search, ticket creation/promotion/sync, AI coordination or summaries, provider replacement APIs, cloud/multi-user orchestration, automatic push/PR/merge, transparent portability of native sessions across users or hosts, and guaranteed survival of host reboot. A task is not a session, and a finding is not a ticket.
