# One global catalog; one private directory per room

All paths below are relative to one explicitly configured, instance-specific managed root on the server. The application source tree is never a managed root.

```text
<managed-root>/
  data/
    manager.db
    integrations/
      azure-devops.json               # Azure DevOps settings and token (0600)
  repositories/
    frontend/                         # base checkout (managed clone)
    backend/                          # base checkout (managed clone)
  rooms/
    fix-login/                        # a room titled "Fix login"
      frontend/                       # real linked Git worktree
      .atreon/
        findings/
        sessions/
        handoff.json
        plan.json                     # room plan and log (optional)
        azure.json                    # linked work items (optional)
        uploads/                      # sent to agents from terminals (optional)
          screenshots/                # pasted images
          files/                      # dropped or pasted files
    500-payment-outage/               # created with ID 500 (a work item)
      frontend/                       # real linked Git worktree
      backend/                        # real linked Git worktree
      .atreon/
        findings/
        sessions/
        handoff.json
```

A room's folder is named when the room is created and never changes, even if the title does: the title in kebab case (accents folded, at most 60 characters), with the ID in front when it was chosen (`500-payment-outage`, like the default branch). The name is stored with the room (`rooms.dir`); nothing parses it. If another room or anything on disk already has the name, `-2`, `-3`… is added; a title without letters or digits, or a name shaped like `room-<n>`, gives `room-<id>`. Rooms created before folder names existed keep `room-<id>`: renaming a folder would break its Git worktrees and the provider sessions, which are tied to the directory path.

Never create manager-managed symlinks or `data/rooms/`. Git's worktree `.git` pointer file is expected and is not a symlink. Manager filesystem operations never follow repository-tracked symlinks. The room root is not a Git repository. `.atreon/` sits outside every worktree so it never ends up in repository commits.

A *linked worktree* is an extra working directory of an existing repository, created with `git worktree add`. All worktrees of a repository share the base checkout's `.git` directory, where commits and branches are stored. An agent that can commit in its worktree can therefore change any branch of that repository. This is accepted in the MVP.

## Authority and identity

| Owner | Records |
|---|---|
| Instance `config.toml` | Instance name and ID, managed root, excluded paths, listen port, API token. Read at startup; never changed by the server. |
| SQLite `data/manager.db` | Repository catalog, rooms and lifecycle, room/repo membership and pinned base commits, worktree branch/path/state, sessions (native ID, tool, version, anchor, scope), runs and status (agent run or console), port-forward definitions, repository labels (such as "frontend"), and the operation journal |
| Git | Files, refs, commits and registered worktrees |
| `.atreon/findings/` | Canonical finding documents; no second copy in SQLite |
| `.atreon/sessions/` | Per-run terminal output logs; not a copy of the provider conversation |
| `.atreon/handoff.json` | Shared cross-agent context, kept by the room's agents (`atreon handoff update`) and the operator: the current goal and next steps, and a chronological log of updates that is only appended to. `.atreon/.handoff.lock` serializes saves. Not an execution queue |
| `.atreon/plan.json` | The room's plan: scope, work items with status and checks, questions, sources, free sections and an append-only log, kept by agents and the operator with `atreon plan`; `.atreon/.plan.lock` serializes saves. Rendered by the room docs site; see [room docs](ROOM_DOCS.md) |
| `.atreon/azure.json` | Snapshot of the room's linked Azure DevOps work items; refreshed on request, never kept in sync |
| `.atreon/discarded/` | Copies of files the operator rejected in the Changes panel, taken just before Git restored them: `<UTC time>-<random>-<repo>/<path in the worktree>`. Kept with the room, never deleted by the server |
| `.atreon/uploads/` | What the operator sent to the room's agents from a terminal: pasted images in `screenshots/` (`<UTC time>-<random>-screenshot.<ext>`) and dropped or pasted files in `files/` (`<UTC time>-<random>-<name>`), one new file each, 0600; kept with the room, never deleted by the server |
| `data/integrations/` | Integration settings, one file per service, mode 0600; see [integrations](INTEGRATIONS.md) |
| Provider-native store | Native conversation state, owned by the tool under the service user's home |

Room IDs are local to an instance. Never share Git directories or database files between instances.

Use immutable IDs, foreign keys and uniqueness for room/repo membership. Room IDs are positive integers. The operator may choose one (for example to match a ticket number) as long as no room has it and its directory does not exist; otherwise the next number in the sequence is used (SQLite `AUTOINCREMENT`, which continues after the highest ID ever used). A room also records its type (feature, bug, task or hotfix). Repository IDs are normalized (lowercase ASCII letters, digits and hyphens). Derive every path from validated IDs, never from display names or request paths. Before creating a path, verify that its parent is the expected managed directory, contains no symlink component, and that the target does not already exist.

Record an operation's intent in SQLite before running Git or filesystem steps, and record progress per repository. Git and SQLite do not share a transaction, so on startup the server compares unfinished operations against real Git state (`git worktree list --porcelain`) and either records what actually happened or marks the operation failed. It never repeats a destructive step blindly and never overwrites an unexpected path.

## Managed repository catalog

Clone an explicitly given remote URL into `repositories/<repo-id>/` as the service user, using that user's Git credentials. The repository ID defaults to the repository name in the URL: the last path segment without `.git`, lowercased, with other characters collapsed into single hyphens (`git@github.com:acme/My_App.git` becomes `my-app`). The operator may give a custom ID instead, for example to avoid a collision. The derivation is deterministic; the UI shows the same preview, but the server's result is authoritative. Never adopt an existing external checkout in the MVP. Fetch only when the operator asks. A failed clone stays in the catalog as `clone_failed` with its error; the operator can retry it, optionally from another URL (for example SSH instead of HTTPS), or remove it. Removing a repository deletes its base checkout and is refused while any room or session refers to it, so no room branch or worktree can be lost. Never pull, switch branches or edit files in a base checkout; rooms pin a commit resolved from an explicit base ref. The base ref offered by default is the remote's default branch as recorded at clone time (`origin/HEAD`, for example `origin/main` or `origin/master`); the operator can change it. Development instances may instead initialize fixture repositories.

## Room-local findings

Each finding is one Markdown file with front matter, `findings/<finding-id>.md`.

| Field | Values |
|---|---|
| `id` | UUID assigned on creation; never changes |
| `repository` | A repository ID that belongs to this room |
| `type` | `bug`, `security`, `performance`, `refactor`, `improvement` |
| `severity` | `low`, `medium`, `high`, `critical` |
| `status` | `open`, `acknowledged`, `resolved`, `dismissed` |
| `origin` | `operator` (created in the UI) or `agent` (created through the command) |
| `created_at` | UTC timestamp |

The body holds the title, description, an optional repository-relative location and an optional suggested action. Cross-repository relationships are described in prose.

```markdown
---
id: 6f0c2a4e-1b7d-4c55-9a43-2f1e8d7c9b10
repository: backend
type: bug
severity: high
status: open
origin: agent
created_at: 2026-12-01T10:00:00Z
---

# Token not refreshed

The refresh token expires before the client renews it.

## Location

src/auth.rs:42

## Suggested action

Renew the token one minute before it expires.
```

The front matter has exactly the seven fields above. The body starts with a `# Title` line; `## Location` and `## Suggested action` are optional sections, each at most once. Text fields therefore cannot contain a line that is exactly `---`, `## Location` or `## Suggested action`. Limits: title 200 characters on one line, description and suggested action 20,000 characters each, location 500 characters. Only the status changes after creation (any status may change to any other, from the UI).

Findings are created in two ways:

- **UI:** the operator fills in a form.
- **Command:** when the operator asks an agent to "add this finding", the agent runs, for example:

  ```sh
  atreon finding add --repo backend --type bug --severity high \
    --title "Token not refreshed" --body "..." [--location src/auth.rs:42]
  ```

  The command reads the instance `config.toml` (found through `ATREON_CONFIG`, which the server sets for every agent), determines the room from the current directory (which must be inside one of the instance's room worktrees, `rooms/<room folder>/<repo>/...`, looked up by folder name), validates every field and the repository membership, assigns `id`, `origin: agent` and `created_at`, and writes the file atomically. `--repo` defaults to the repository of the current directory. It prints the new ID; `atreon finding list` prints the room's findings. The agent runs it through its normal shell tool, subject to the tool's own approval prompts.

  The command runs while the server holds the instance lock, so it never takes the lock: it opens SQLite only to read the room and its repositories (refusing a schema version other than its own) and creates the file under a new random ID, linking a flushed temporary file into place so an existing file is never replaced.

  When an agent session starts, the server tells the agent about the command with a short text appended to its system prompt (for Claude Code, `--append-system-prompt`), naming the absolute path of the server's own `atreon` binary and the room's repositories. The operator can turn this off per launch in the UI.

Files that fail validation (for example, edited by hand, named differently from their `id`, not regular files, larger than 256 KiB, or about a repository that is no longer in the room) are shown as invalid in the UI with the reason, rather than hidden or deleted. Their status cannot be changed until they are fixed by hand. Findings are private to the room. A future workflow may promote a finding to a ticket using its stable ID; nothing in the MVP publishes or syncs findings.

## Durability and privacy

Create a versioned `handoff.json` for every room. Write room files with owner-only permissions (`0600`, directories `0700`) and replace whole documents atomically: write a temporary file in the same directory, flush it, then rename it over the original. Serialize concurrent writes per room. Do not put secrets in findings, handoff text or logs.

Back up SQLite with its online backup API, not by copying the live file. Back up room-private files and Git clones alongside it. Losing SQLite does not delete worktrees or findings but loses room relationships and history. After a restore, never use outdated records to delete files.

## Future hardening

| Item | What it adds |
|---|---|
| Agents cannot read or write `.atreon/` | Enforced with Landlock (see [architecture](ARCHITECTURE.md#future-hardening)); today agents can technically access these files. |
| Review state for agent findings | A `review_status` field so agent-created findings stay pending until the operator reviews them. |
| Restricted finding channel | Replace the shared-config command with a per-run, create-only channel bound to the run's room. |
| Ownership re-checks before every mutation | Re-verify file owner and permissions immediately before each change, not only at creation. |
