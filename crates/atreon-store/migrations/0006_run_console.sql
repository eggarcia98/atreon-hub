-- A task may have one console (a manual shell beside the agent) running at
-- the same time as its agent run. See docs/SESSION_DESIGN.md.
ALTER TABLE runs ADD COLUMN console INTEGER NOT NULL DEFAULT 0 CHECK (console IN (0, 1));

-- At most one unfinished agent run and one unfinished console per task.
DROP INDEX runs_one_active_per_task;
CREATE UNIQUE INDEX runs_one_active_per_task
    ON runs (task_id, console) WHERE state IN ('starting', 'running');
