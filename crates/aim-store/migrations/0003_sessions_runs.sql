-- Sessions (one logical conversation with one tool) and runs (one process
-- execution). See docs/SESSION_DESIGN.md.

CREATE TABLE sessions (
    id                TEXT    PRIMARY KEY,
    task_id           INTEGER NOT NULL REFERENCES tasks (id),
    tool              TEXT    NOT NULL,
    anchor_repo       TEXT    NOT NULL REFERENCES repositories (id),
    native_session_id TEXT,
    created_at        TEXT    NOT NULL
) STRICT;

CREATE TABLE runs (
    id              TEXT    PRIMARY KEY,
    session_id      TEXT    NOT NULL REFERENCES sessions (id),
    task_id         INTEGER NOT NULL REFERENCES tasks (id),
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
    -- A repeated launch request with the same key returns the same run.
    UNIQUE (task_id, idempotency_key)
) STRICT;

-- At most one unfinished run per task.
CREATE UNIQUE INDEX runs_one_active_per_task
    ON runs (task_id) WHERE state IN ('starting', 'running');
