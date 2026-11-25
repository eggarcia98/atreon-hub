# Reattach to live work; recover history after interruption

All task, session and run identities are bound to one verified instance; never resume or resolve them across instances. See [instance isolation](INSTALLATION_AND_DEPLOYMENT.md).

A **task** owns worktrees and private artifacts. A **session** is one logical conversation with one provider and fixed launch scope. A **run** is one runtime-owned process execution within that session. One task can have multiple sessions. For MVP, serialize active runs per task to avoid overlapping edits, including between repo-scoped and task-scoped sessions.

## Provision, run, reconnect

1. Reserve a task in SQLite as `provisioning`. Resolve each selected base ref in its primary checkout to a commit and record it. Create each linked worktree with Git, on a distinct task branch (for example `ai/task-102` in each participating repo), with no force or branch reuse on collision. Create task metadata and verify membership and Git registration before transitioning to `ready`.
2. For an explicit launch, validate task, adapter, scope, and cwd. Persist the launch intent and claim under a unique run ID before spawning. A repeated launch request with the same idempotency key returns the existing run; an uncertain spawn must not trigger another process.
3. The Ubuntu supervisor owns the process group and PTY or streams. Persist sequenced output under `.ai-manager/sessions/<session-id>/<run-id>/` and persist exit evidence. Client reconnect replays after the last seen sequence, then tails live output without gaps; a retention gap is reported, not hidden.
4. Stop is explicit: signal the verified process group, wait for exit, and escalate only under documented policy. Closing a client, terminal view, or SSH tunnel is not Stop.
5. On restart, reconcile durable intent, verified runtime ownership, and exit evidence. Without positive evidence, report interruption or uncertainty, block conflicting actions while a process may still be alive, and require operator resolution. Never signal a PID identified only by its stored numeric value.

## States and continuity

- **Task:** `provisioning` → `ready` → `closed` → `released`. Provisioning failures enter `provision_failed`; incomplete cleanup enters `release_blocked`. Record per-worktree progress so a retry touches only remaining verified members.
- **Run:** `starting` → `running` → `succeeded`, `failed`, or `stopped`. Use `interrupted` when execution is known lost without a normal result, or `uncertain` when ownership/liveness remains unresolved.
- **Live attach** reconnects to the same run. **Native resume** starts a new run of the same logical session only when the verified adapter can target its exact provider-native ID with the same supported identity, workspace, and scope. **Handoff** starts a new logical session after the user reviews context; it does not recreate provider history or recover process memory.

The versioned `handoff.json` carries task ID, associated repo IDs, goal, progress, decisions, next steps, finding IDs, source session/run IDs when applicable, and update time. Human or explicitly reviewed edits only. Never auto-run commands or auto-send the handoff to an agent. Provider-native databases, unsaved input, and in-flight operations may not be recoverable after a runtime/host failure.

## Safe close and release

Close stops new launches and requires no active or uncertain runs. It preserves all worktrees and artifacts. Release is a separate, confirmed action on a closed task.

Before release, lock task mutations and validate **all** expected paths against the registry and Git worktree metadata. Block on active/uncertain processes, locks, unexpected branch or checkout identity, tracked or untracked changes (including ignored files that would be lost), incomplete Git operations, or unpreserved commits. Require the user to secure work first; keep the task branch by default. Recheck immediately before mutation. Remove via normal Git worktree removal from the owning repository, never forced removal, recursive directory deletion, or blind pruning. If removal partially succeeds, record what changed and stop safely; do not remove other data to make the state look complete.

Release leaves `.ai-manager/`, findings, handoff, logs, SQLite history, primary checkouts, and branch refs intact. Task-history deletion is outside this lifecycle. See [Git worktree documentation](https://git-scm.com/docs/git-worktree).
