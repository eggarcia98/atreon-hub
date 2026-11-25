# Decisions and open questions

The stack, directory layout, task-local findings, three native adapters, functionality-first priority and the implementation approval gate are settled.

## Decisions

| Topic | Decision |
|---|---|
| Process model | One `serve` process per instance in the MVP; API and supervisor are separate modules. A server restart interrupts runs. |
| Terminal | In-process `vt100` emulator; snapshot on attach, then live output. One controlling client; others watch. tmux is not used. |
| Client | Browser UI first through an SSH tunnel; Tauri shell later in the MVP. |
| Authentication | One bearer token per instance; WebSocket authenticates with its first message; no cookies. |
| Trust model | Agents run as the service user and may reach the server and modify any branch. Native approval prompts are the control. |
| Agent confinement | Landlock, deferred to hardening. |
| Findings | Created from the UI or by `ai-manager finding add`; no review step in the MVP. |
| Task states | `provisioning`, `ready`, `closed`, `released`, `provision_failed`. No `release_blocked`; a failed release leaves the task unchanged and can be retried. |
| Run states | `starting`, `running`, `succeeded`, `failed`, `stopped`, `interrupted`. No `uncertain` in the MVP. |
| Release safety | Block on active runs, changes, untracked files, locks, in-progress operations and detached unreachable HEAD; list ignored files before confirmation; never force; keep branches. |
| Repository catalog | Managed clone from an explicit URL; fetch only on request; no external checkout adoption. |
| Development instance | Runs as `ai-manager-dev`, created once by the operator, starting with the Claude Code adapter phase. |

## Open questions

| Question | Baseline until resolved | Resolve before |
|---|---|---|
| Which exact flags do the installed Codex and OpenCode versions support for working directory, extra directories, exact-ID resume and initial prompt? | Unconfirmed modes are shown as unavailable. | Each adapter's phase |
| What output size limits and retention are acceptable? | Cap each run's log (for example 50 MB) and keep logs after close and release. | P3 |
| How do service users turn off tool self-updates? | Record the resolved executable and version on every run. | P5 |
| What does a backup and restore procedure look like for a whole instance? | SQLite online backup plus `config.toml`; Git clones and task directories copied while the server is stopped. | P7 |

## Explicitly deferred

Repository-global findings and cross-task aggregation; ticket promotion, creation or synchronization; external checkout adoption; automatic model coordination; portable native session migration; every item listed under "Future hardening" in the design documents.

## Approval

Review the [project spec](PROJECT_SPEC.md) and the decisions above. Implementation requires explicit owner approval, phase by phase.
