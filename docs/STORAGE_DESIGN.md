# One global catalog; one private directory per task

All paths below are relative to one explicitly configured, instance-specific managed root on Ubuntu. The application source tree is never a managed root.

```text
<managed-root>/
  data/
    manager.db
  repositories/
    frontend/                         # base checkout (managed clone)
    backend/                          # base checkout (managed clone)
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

Never create manager-managed symlinks or `data/tasks/`. Git's worktree `.git` pointer file is expected and is not a symlink. Manager filesystem operations never follow repository-tracked symlinks. The task root is not a Git repository. `.ai-manager/` sits outside every worktree so it never ends up in repository commits.

A *linked worktree* is an extra working directory of an existing repository, created with `git worktree add`. All worktrees of a repository share the base checkout's `.git` directory, where commits and branches are stored. An agent that can commit in its worktree can therefore change any branch of that repository. This is accepted in the MVP.

## Authority and identity

| Owner | Records |
|---|---|
| Instance `config.toml` | Instance name and ID, managed root, excluded paths, listen port, API token. Read at startup; never changed by the server. |
| SQLite `data/manager.db` | Repository catalog, tasks and lifecycle, task/repo membership and pinned base commits, worktree branch/path/state, sessions (native ID, tool, version, anchor, scope), runs and status, port-forward definitions, repository labels (such as "frontend"), and the operation journal |
| Git | Files, refs, commits and registered worktrees |
| `.ai-manager/findings/` | Canonical finding documents; no second copy in SQLite |
| `.ai-manager/sessions/` | Per-run terminal output logs; not a copy of the provider conversation |
| `.ai-manager/handoff.json` | Reviewed cross-agent context; not an execution queue |
| Provider-native store | Native conversation state, owned by the tool under the service user's home |

Task IDs are local to an instance. Never share Git directories or database files between instances.

Use immutable IDs, foreign keys and uniqueness for task/repo membership. Task IDs are positive integers that are never reused (SQLite `AUTOINCREMENT`). Repository IDs are normalized (lowercase ASCII letters, digits and hyphens). Derive every path from validated IDs, never from display names or request paths. Before creating a path, verify that its parent is the expected managed directory, contains no symlink component, and that the target does not already exist.

Record an operation's intent in SQLite before running Git or filesystem steps, and record progress per repository. Git and SQLite do not share a transaction, so on startup the server compares unfinished operations against real Git state (`git worktree list --porcelain`) and either records what actually happened or marks the operation failed. It never repeats a destructive step blindly and never overwrites an unexpected path.

## Managed repository catalog

Clone an explicitly given remote URL into `repositories/<repo-id>/` as the service user, using that user's Git credentials. The repository ID defaults to the repository name in the URL: the last path segment without `.git`, lowercased, with other characters collapsed into single hyphens (`git@github.com:acme/My_App.git` becomes `my-app`). The operator may give a custom ID instead, for example to avoid a collision. The derivation is deterministic; the UI shows the same preview, but the server's result is authoritative. Never adopt an existing external checkout in the MVP. Fetch only when the operator asks. Never pull, switch branches or edit files in a base checkout; tasks pin a commit resolved from an explicit base ref. Development instances may instead initialize fixture repositories.

## Task-local findings

Each finding is one Markdown file with front matter, `findings/<finding-id>.md`.

| Field | Values |
|---|---|
| `id` | UUID assigned on creation; never changes |
| `repository` | A repository ID that belongs to this task |
| `type` | `bug`, `security`, `performance`, `refactor`, `improvement` |
| `severity` | `low`, `medium`, `high`, `critical` |
| `status` | `open`, `acknowledged`, `resolved`, `dismissed` |
| `origin` | `operator` (created in the UI) or `agent` (created through the command) |
| `created_at` | UTC timestamp |

The body holds the title, description, an optional repository-relative location and an optional suggested action. Cross-repository relationships are described in prose.

Findings are created in two ways:

- **UI:** the operator fills in a form.
- **Command:** when the operator asks an agent to "add this finding", the agent runs, for example:

  ```sh
  ai-manager finding add --repo backend --type bug --severity high \
    --title "Token not refreshed" --body "..." [--location src/auth.rs:42]
  ```

  The command reads the instance `config.toml`, determines the task from the current directory (which must be inside one of the instance's task worktrees), validates every field and the repository membership, assigns `id`, `origin: agent` and `created_at`, and writes the file atomically. It prints the new ID. The agent runs it through its normal shell tool, subject to the tool's own approval prompts.

Files that fail validation (for example, edited by hand) are shown as invalid in the UI rather than hidden or deleted. Findings are private to the task. A future workflow may promote a finding to a ticket using its stable ID; nothing in the MVP publishes or syncs findings.

## Durability and privacy

Create a versioned `handoff.json` for every task. Write task files with owner-only permissions (`0600`, directories `0700`) and replace whole documents atomically: write a temporary file in the same directory, flush it, then rename it over the original. Serialize concurrent writes per task. Do not put secrets in findings, handoff text or logs.

Back up SQLite with its online backup API, not by copying the live file. Back up task-private files and Git clones alongside it. Losing SQLite does not delete worktrees or findings but loses task relationships and history. After a restore, never use outdated records to delete files.

## Future hardening

| Item | What it adds |
|---|---|
| Agents cannot read or write `.ai-manager/` | Enforced with Landlock (see [architecture](ARCHITECTURE.md#future-hardening)); today agents can technically access these files. |
| Review state for agent findings | A `review_status` field so agent-created findings stay pending until the operator reviews them. |
| Restricted finding channel | Replace the shared-config command with a per-run, create-only channel bound to the run's task. |
| Ownership re-checks before every mutation | Re-verify file owner and permissions immediately before each change, not only at creation. |
