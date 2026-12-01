-- What kind of work a task is (it sets the default branch prefix).
ALTER TABLE tasks ADD COLUMN kind TEXT NOT NULL DEFAULT 'feature'
    CHECK (kind IN ('feature', 'bug', 'task', 'hotfix'));
