-- Managed repository catalog, tasks, task worktrees and the operation
-- journal. See docs/STORAGE_DESIGN.md and docs/SESSION_DESIGN.md.

CREATE TABLE repositories (
    id          TEXT    PRIMARY KEY,
    remote_url  TEXT    NOT NULL,
    is_frontend INTEGER NOT NULL DEFAULT 0 CHECK (is_frontend IN (0, 1)),
    state       TEXT    NOT NULL CHECK (state IN ('cloning', 'ready', 'clone_failed')),
    last_error  TEXT,
    created_at  TEXT    NOT NULL,
    updated_at  TEXT    NOT NULL
) STRICT;

-- AUTOINCREMENT guarantees task IDs are never reused, even after deletion.
CREATE TABLE tasks (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    title      TEXT    NOT NULL,
    state      TEXT    NOT NULL CHECK (state IN
                   ('provisioning', 'ready', 'closed', 'released', 'provision_failed')),
    last_error TEXT,
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
) STRICT;

-- One row per repository in a task. The worktree path is derived from the
-- task ID and repository ID; it is never stored.
CREATE TABLE task_repositories (
    task_id        INTEGER NOT NULL REFERENCES tasks (id),
    repo_id        TEXT    NOT NULL REFERENCES repositories (id),
    position       INTEGER NOT NULL,
    base_ref       TEXT    NOT NULL,
    base_commit    TEXT    NOT NULL,
    branch         TEXT    NOT NULL,
    worktree_state TEXT    NOT NULL CHECK (worktree_state IN
                       ('pending', 'created', 'removing', 'removed')),
    PRIMARY KEY (task_id, repo_id),
    UNIQUE (task_id, position)
) STRICT;

-- Operation journal: intent is recorded before Git or filesystem effects.
CREATE TABLE operations (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    kind        TEXT    NOT NULL CHECK (kind IN ('clone', 'provision', 'release')),
    task_id     INTEGER REFERENCES tasks (id),
    repo_id     TEXT    REFERENCES repositories (id),
    state       TEXT    NOT NULL CHECK (state IN ('running', 'succeeded', 'failed')),
    error       TEXT,
    started_at  TEXT    NOT NULL,
    finished_at TEXT
) STRICT;

CREATE INDEX operations_running ON operations (state) WHERE state = 'running';
