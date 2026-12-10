-- Pre-rooms: short-lived rooms for talking an idea through with an agent
-- before a room is opened. Their worktrees are on a detached HEAD at each
-- base commit, so they have no branch.
ALTER TABLE rooms ADD COLUMN pre_room INTEGER NOT NULL DEFAULT 0 CHECK (pre_room IN (0, 1));

-- `branch` becomes optional: NULL for a pre-room's detached worktrees.
-- SQLite cannot drop NOT NULL in place, so the table is rebuilt. No other
-- table refers to it.
CREATE TABLE room_repositories_new (
    room_id        INTEGER NOT NULL REFERENCES rooms (id),
    repo_id        TEXT    NOT NULL REFERENCES repositories (id),
    position       INTEGER NOT NULL,
    base_ref       TEXT    NOT NULL,
    base_commit    TEXT    NOT NULL,
    branch         TEXT,
    worktree_state TEXT    NOT NULL CHECK (worktree_state IN
                       ('pending', 'created', 'removing', 'removed')),
    PRIMARY KEY (room_id, repo_id),
    UNIQUE (room_id, position)
) STRICT;

INSERT INTO room_repositories_new
    (room_id, repo_id, position, base_ref, base_commit, branch, worktree_state)
SELECT room_id, repo_id, position, base_ref, base_commit, branch, worktree_state
FROM room_repositories;

DROP TABLE room_repositories;
ALTER TABLE room_repositories_new RENAME TO room_repositories;
