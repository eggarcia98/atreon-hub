-- Session scope (anchor only, or every task worktree) and the tool version
-- that each run actually used.
ALTER TABLE sessions ADD COLUMN scope TEXT NOT NULL DEFAULT 'task'
    CHECK (scope IN ('anchor', 'task'));

ALTER TABLE runs ADD COLUMN tool_version TEXT;
