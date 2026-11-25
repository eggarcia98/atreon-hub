# One global catalog; one private directory per task

All paths below are relative to one explicitly configured, instance-specific Ubuntu managed root. The source tree of the application is not the managed root.

```text
<managed-root>/
  data/
    manager.db
  repositories/
    frontend/                         # primary checkout
    backend/                          # primary checkout
  tasks/
    task-101/
      frontend/                       # real linked Git worktree
      .ai-manager/
        findings/
        sessions/
        handoff.json
    task-102/
      frontend/                       # real linked Git worktree
      backend/                        # real linked Git worktree
      .ai-manager/
        findings/
        sessions/
        handoff.json
```

Never create manager-managed symlinks or `data/tasks/`. Git's worktree `.git` pointer file is expected, not a symlink. Repository-tracked symlinks are not part of the manager layout and are never followed by manager filesystem operations. The task root is not itself a Git repository. Keep `.ai-manager/` outside all worktrees so it is not part of normal repository commits.

## Authority and identity

| Owner | Records |
|---|---|
| SQLite `data/manager.db` | Repository registry, tasks and lifecycle, task/repo membership and pinned base commits, worktree branch/path/state, session/native ID and scope, run status, port-forward definitions, global settings, and operation journal |
| Git | Checked-out files, refs, commits, and registered worktree identities |
| `.ai-manager/findings/` | Canonical finding documents; no second copy in SQLite |
| `.ai-manager/sessions/` | Per-session/per-run output and replay artifacts; not a copy of the provider conversation database |
| `.ai-manager/handoff.json` | Canonical cross-agent context, not an execution queue or process checkpoint |
| Provider-native store | Native conversation state, controlled by the installed tool and Ubuntu identity |

Task IDs are instance-local. Bind all lookups to the verified instance. Never share Git common directories or database files across instances. See [instance isolation](INSTALLATION_AND_DEPLOYMENT.md).

Use immutable IDs, foreign keys, and uniqueness for task/repo membership. Use a positive numeric task ID and unique normalized repository IDs (lowercase ASCII letters, digits, and hyphens). Derive paths from validated IDs, never display names or arbitrary request paths. Resolve and verify managed parents, reject symlink components and unexpected pre-existing paths, and recheck ownership at mutation time. Store relative managed paths and validate before use.

Reserve IDs and record operation intent in transactions before performing Git or filesystem effects. Git and SQLite do not share a transaction: persist per-repo progress and reconcile against real Git state after interruption. Do not overwrite an unexpected path or blindly replay a destructive step.

## Task-local findings

Store Markdown with structured front matter in `findings/<finding-id>.md`. A stable opaque ID (for example a UUID) survives title/status changes and future promotion. Required fields: `id`, `repository` (registered ID and member of this task), `type` (bug, security, performance, refactor, improvement), `severity` (low, medium, high, critical), `status` (open, acknowledged, resolved, dismissed), and `created_at` (UTC timestamp). Body: title, description, optional repository-relative location and suggested action. Prefer one finding per file. Keep any cross-repo relationship in prose without changing the primary repository association.

The MVP records and displays findings privately by task, not by session or repository. A future workflow may promote a reviewed finding to a ticket or global repository record using its stable ID and provenance; no publishing, ticket sync, or global findings index ships now.

## Durability and privacy

Initialize versioned handoff JSON for every task. Store task files with restrictive permissions, serialize concurrent edits, and replace whole documents atomically using a same-directory temporary file. Flush payloads before reporting durability. Avoid including secrets in findings, handoffs, or logs. Restrict access and make output retention explicit.

Back up SQLite with its consistent backup mechanism, not by copying an active database alone. Back up task-private files, Git state, and (if needed) provider stores separately; quiesce writes for a coordinated restore point. Loss of SQLite does not erase worktrees or findings but does lose authoritative relationships and lifecycle history. Restore before permitting mutation; do not invent IDs or adopt unverified worktrees. Never use an outdated restore to delete files.
