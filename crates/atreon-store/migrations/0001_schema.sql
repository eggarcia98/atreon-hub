-- The instance schema. See docs/STORAGE_DESIGN.md and docs/SESSION_DESIGN.md.

-- Instance identity. Exactly one row; it binds this database to the
-- instance ID in config.toml so a config cannot be pointed at another
-- instance's database.
CREATE TABLE instance (
    singleton     INTEGER PRIMARY KEY CHECK (singleton = 1),
    instance_id   TEXT    NOT NULL,
    instance_name TEXT    NOT NULL,
    created_at    TEXT    NOT NULL
) STRICT;

-- Managed repository catalog.
CREATE TABLE repositories (
    id          TEXT    PRIMARY KEY,
    remote_url  TEXT    NOT NULL,
    is_frontend INTEGER NOT NULL DEFAULT 0 CHECK (is_frontend IN (0, 1)),
    state       TEXT    NOT NULL CHECK (state IN ('cloning', 'ready', 'clone_failed')),
    last_error  TEXT,
    created_at  TEXT    NOT NULL,
    updated_at  TEXT    NOT NULL
) STRICT;

-- AUTOINCREMENT guarantees room IDs are never reused, even after deletion.
-- The kind of work sets the default branch prefix.
CREATE TABLE rooms (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    title      TEXT    NOT NULL,
    state      TEXT    NOT NULL CHECK (state IN
                   ('provisioning', 'ready', 'closed', 'released', 'provision_failed')),
    last_error TEXT,
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL,
    kind       TEXT    NOT NULL DEFAULT 'feature'
                   CHECK (kind IN ('feature', 'bug', 'task', 'hotfix'))
) STRICT;

-- One row per repository in a room. The worktree path is derived from the
-- room ID and repository ID; it is never stored.
CREATE TABLE room_repositories (
    room_id        INTEGER NOT NULL REFERENCES rooms (id),
    repo_id        TEXT    NOT NULL REFERENCES repositories (id),
    position       INTEGER NOT NULL,
    base_ref       TEXT    NOT NULL,
    base_commit    TEXT    NOT NULL,
    branch         TEXT    NOT NULL,
    worktree_state TEXT    NOT NULL CHECK (worktree_state IN
                       ('pending', 'created', 'removing', 'removed')),
    PRIMARY KEY (room_id, repo_id),
    UNIQUE (room_id, position)
) STRICT;

-- Operation journal: intent is recorded before Git or filesystem effects.
CREATE TABLE operations (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    kind        TEXT    NOT NULL CHECK (kind IN ('clone', 'provision', 'release')),
    room_id     INTEGER REFERENCES rooms (id),
    repo_id     TEXT    REFERENCES repositories (id),
    state       TEXT    NOT NULL CHECK (state IN ('running', 'succeeded', 'failed')),
    error       TEXT,
    started_at  TEXT    NOT NULL,
    finished_at TEXT
) STRICT;

CREATE INDEX operations_running ON operations (state) WHERE state = 'running';

-- Sessions (one logical conversation with one tool, in the anchor worktree
-- only or in every worktree of the room) and runs (one process execution:
-- an agent, or a console beside it).
CREATE TABLE sessions (
    id                TEXT    PRIMARY KEY,
    room_id           INTEGER NOT NULL REFERENCES rooms (id),
    tool              TEXT    NOT NULL,
    anchor_repo       TEXT    NOT NULL REFERENCES repositories (id),
    native_session_id TEXT,
    created_at        TEXT    NOT NULL,
    scope             TEXT    NOT NULL DEFAULT 'room' CHECK (scope IN ('anchor', 'room'))
) STRICT;

CREATE TABLE runs (
    id              TEXT    PRIMARY KEY,
    session_id      TEXT    NOT NULL REFERENCES sessions (id),
    room_id         INTEGER NOT NULL REFERENCES rooms (id),
    idempotency_key TEXT    NOT NULL,
    state           TEXT    NOT NULL CHECK (state IN
                        ('starting', 'running', 'succeeded', 'failed', 'stopped', 'interrupted')),
    program         TEXT    NOT NULL,
    cwd             TEXT    NOT NULL,
    pid             INTEGER,
    exit_code       INTEGER,
    exit_signal     INTEGER,
    error           TEXT,
    log_truncated   INTEGER NOT NULL DEFAULT 0 CHECK (log_truncated IN (0, 1)),
    started_at      TEXT    NOT NULL,
    ended_at        TEXT,
    -- The tool version the run actually used.
    tool_version    TEXT,
    console         INTEGER NOT NULL DEFAULT 0 CHECK (console IN (0, 1)),
    -- A repeated launch request with the same key returns the same run.
    UNIQUE (room_id, idempotency_key)
) STRICT;

-- At most one unfinished agent run and one unfinished console per room.
CREATE UNIQUE INDEX runs_one_active_per_room
    ON runs (room_id, console) WHERE state IN ('starting', 'running');
