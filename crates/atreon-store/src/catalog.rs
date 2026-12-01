//! Repository catalog, tasks, task worktrees and the operation journal.

use std::str::FromStr;

use atreon_core::{
    OperationKind, OperationState, RepoId, RepoState, TaskEvent, TaskId, TaskKind, TaskState,
    WorktreeState,
};
use rusqlite::{OptionalExtension, Row, Transaction, params};

use crate::{Store, StoreError};

/// SQL expression for the current UTC time with millisecond precision.
pub(crate) const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";

/// Identifier of a journaled operation.
pub type OperationId = i64;

/// A repository in the managed catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryRecord {
    pub id: RepoId,
    pub remote_url: String,
    pub is_frontend: bool,
    pub state: RepoState,
    pub last_error: Option<String>,
    pub created_at: String,
}

/// A task and its repositories, ordered by position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRecord {
    pub id: TaskId,
    pub title: String,
    pub kind: TaskKind,
    pub state: TaskState,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub members: Vec<MemberRecord>,
}

/// One repository of a task and the progress of its worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberRecord {
    pub repo_id: RepoId,
    pub position: u32,
    pub base_ref: String,
    pub base_commit: String,
    pub branch: String,
    pub state: WorktreeState,
}

/// Input for creating a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewTask<'a> {
    /// An explicit ID; the next free one in the sequence when `None`.
    pub id: Option<TaskId>,
    pub title: &'a str,
    pub kind: TaskKind,
    /// The branch every worktree gets; `kind.default_branch(title, id)`
    /// when `None`.
    pub branch: Option<&'a str>,
}

impl<'a> NewTask<'a> {
    /// A feature task with the next free ID and the default branch.
    pub fn titled(title: &'a str) -> Self {
        Self {
            id: None,
            title,
            kind: TaskKind::Feature,
            branch: None,
        }
    }
}

/// A repository of a task being created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMember {
    pub repo_id: RepoId,
    pub base_ref: String,
    pub base_commit: String,
}

/// A journaled operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationRecord {
    pub id: OperationId,
    pub kind: OperationKind,
    pub task_id: Option<TaskId>,
    pub repo_id: Option<RepoId>,
    pub state: OperationState,
    pub error: Option<String>,
    pub started_at: String,
}

pub(crate) fn invalid(e: impl std::fmt::Display) -> StoreError {
    StoreError::InvalidRecord(e.to_string())
}

pub(crate) fn parse<T: FromStr>(value: String) -> Result<T, StoreError>
where
    T::Err: std::fmt::Display,
{
    value.parse().map_err(invalid)
}

pub(crate) fn task_id(value: i64) -> Result<TaskId, StoreError> {
    u64::try_from(value)
        .map_err(invalid)
        .and_then(|v| TaskId::new(v).map_err(invalid))
}

pub(crate) fn task_param(id: TaskId) -> i64 {
    // Task IDs come from SQLite INTEGER values, so they always fit.
    i64::try_from(id.get()).unwrap_or(i64::MAX)
}

fn insert_operation(
    tx: &Transaction<'_>,
    kind: OperationKind,
    task: Option<TaskId>,
    repo: Option<&RepoId>,
) -> Result<OperationId, StoreError> {
    tx.execute(
        &format!(
            "INSERT INTO operations (kind, task_id, repo_id, state, started_at) \
             VALUES (?1, ?2, ?3, 'running', {NOW})"
        ),
        params![
            kind.as_str(),
            task.map(task_param),
            repo.map(RepoId::as_str)
        ],
    )?;
    Ok(tx.last_insert_rowid())
}

fn repository_from_row(
    row: &Row<'_>,
) -> rusqlite::Result<(String, String, bool, String, Option<String>, String)> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
    ))
}

const REPOSITORY_COLUMNS: &str = "id, remote_url, is_frontend, state, last_error, created_at";

impl Store {
    // ----- repositories -------------------------------------------------

    /// Records a new repository in state `cloning` and journals the clone.
    pub fn begin_clone(
        &mut self,
        id: &RepoId,
        remote_url: &str,
        is_frontend: bool,
    ) -> Result<OperationId, StoreError> {
        let tx = self.conn.transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM repositories WHERE id = ?1)",
            [id.as_str()],
            |r| r.get(0),
        )?;
        if exists {
            return Err(StoreError::RepositoryExists(id.to_string()));
        }
        tx.execute(
            &format!(
                "INSERT INTO repositories (id, remote_url, is_frontend, state, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, 'cloning', {NOW}, {NOW})"
            ),
            params![id.as_str(), remote_url, is_frontend],
        )?;
        let op = insert_operation(&tx, OperationKind::Clone, None, Some(id))?;
        tx.commit()?;
        Ok(op)
    }

    /// Records the outcome of a clone.
    pub fn finish_clone(
        &mut self,
        op: OperationId,
        id: &RepoId,
        outcome: Result<(), &str>,
    ) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        let (state, error) = match outcome {
            Ok(()) => (RepoState::Ready, None),
            Err(e) => (RepoState::CloneFailed, Some(e)),
        };
        tx.execute(
            &format!(
                "UPDATE repositories SET state = ?2, last_error = ?3, updated_at = {NOW} \
                 WHERE id = ?1"
            ),
            params![id.as_str(), state.as_str(), error],
        )?;
        finish_operation_tx(&tx, op, outcome)?;
        tx.commit()?;
        Ok(())
    }

    /// Starts another clone attempt of a repository whose clone failed,
    /// optionally with a different remote URL.
    pub fn begin_retry_clone(
        &mut self,
        id: &RepoId,
        remote_url: Option<&str>,
    ) -> Result<OperationId, StoreError> {
        let tx = self.conn.transaction()?;
        let state: Option<String> = tx
            .query_row(
                "SELECT state FROM repositories WHERE id = ?1",
                [id.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        let state: RepoState = state
            .ok_or_else(|| StoreError::RepositoryNotFound(id.to_string()))?
            .parse()
            .map_err(|e: atreon_core::UnknownState| StoreError::InvalidRecord(e.to_string()))?;
        if state != RepoState::CloneFailed {
            return Err(StoreError::RepositoryState {
                id: id.to_string(),
                state,
                action: "only a failed clone can be retried",
            });
        }
        tx.execute(
            &format!(
                "UPDATE repositories SET state = 'cloning', last_error = NULL, \
                 remote_url = COALESCE(?2, remote_url), updated_at = {NOW} WHERE id = ?1"
            ),
            params![id.as_str(), remote_url],
        )?;
        let op = insert_operation(&tx, OperationKind::Clone, None, Some(id))?;
        tx.commit()?;
        Ok(op)
    }

    /// Removes a repository from the catalog. Refused while it is cloning or
    /// while any task (in any state) or session refers to it. Journal
    /// entries keep their history without the reference.
    pub fn remove_repository(&mut self, id: &RepoId) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        let state: Option<String> = tx
            .query_row(
                "SELECT state FROM repositories WHERE id = ?1",
                [id.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        let state: RepoState = state
            .ok_or_else(|| StoreError::RepositoryNotFound(id.to_string()))?
            .parse()
            .map_err(|e: atreon_core::UnknownState| StoreError::InvalidRecord(e.to_string()))?;
        if state == RepoState::Cloning {
            return Err(StoreError::RepositoryState {
                id: id.to_string(),
                state,
                action: "wait for the clone to finish",
            });
        }
        let task: Option<i64> = tx
            .query_row(
                "SELECT task_id FROM task_repositories WHERE repo_id = ?1 \
                 UNION SELECT task_id FROM sessions WHERE anchor_repo = ?1 LIMIT 1",
                [id.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(task) = task {
            let task = task_id(task)?;
            return Err(StoreError::RepositoryInUse {
                id: id.to_string(),
                task,
            });
        }
        tx.execute(
            "UPDATE operations SET repo_id = NULL WHERE repo_id = ?1",
            [id.as_str()],
        )?;
        tx.execute("DELETE FROM repositories WHERE id = ?1", [id.as_str()])?;
        tx.commit()?;
        Ok(())
    }

    /// Returns one repository.
    pub fn repository(&self, id: &RepoId) -> Result<Option<RepositoryRecord>, StoreError> {
        let raw = self
            .conn
            .query_row(
                &format!("SELECT {REPOSITORY_COLUMNS} FROM repositories WHERE id = ?1"),
                [id.as_str()],
                repository_from_row,
            )
            .optional()?;
        raw.map(Self::repository_record).transpose()
    }

    /// Returns all repositories ordered by ID.
    pub fn repositories(&self) -> Result<Vec<RepositoryRecord>, StoreError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {REPOSITORY_COLUMNS} FROM repositories ORDER BY id"
        ))?;
        let rows = stmt.query_map([], repository_from_row)?;
        rows.map(|r| Self::repository_record(r?)).collect()
    }

    fn repository_record(
        (id, remote_url, is_frontend, state, last_error, created_at): (
            String,
            String,
            bool,
            String,
            Option<String>,
            String,
        ),
    ) -> Result<RepositoryRecord, StoreError> {
        Ok(RepositoryRecord {
            id: parse(id)?,
            remote_url,
            is_frontend,
            state: parse(state)?,
            last_error,
            created_at,
        })
    }

    // ----- tasks ----------------------------------------------------------

    /// Creates a task in state `provisioning` with its members in state
    /// `pending`, and journals the provisioning, in one transaction.
    pub fn create_task(
        &mut self,
        task: &NewTask<'_>,
        members: &[NewMember],
    ) -> Result<(TaskId, OperationId), StoreError> {
        let tx = self.conn.transaction()?;
        if let Some(id) = task.id {
            let exists: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM tasks WHERE id = ?1)",
                [task_param(id)],
                |r| r.get(0),
            )?;
            if exists {
                return Err(StoreError::TaskExists(id));
            }
        }
        tx.execute(
            &format!(
                "INSERT INTO tasks (id, title, kind, state, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, {NOW}, {NOW})"
            ),
            params![
                task.id.map(task_param),
                task.title,
                task.kind.as_str(),
                TaskState::INITIAL.as_str()
            ],
        )?;
        let id = task_id(tx.last_insert_rowid())?;
        let branch = match task.branch {
            Some(branch) => branch.to_owned(),
            // The ID is part of the name only when it was chosen, or when
            // the title gives no name at all.
            None => task
                .kind
                .default_branch(task.title, task.id)
                .or_else(|| task.kind.default_branch(task.title, Some(id)))
                .expect("a known ID always yields a branch"),
        };
        for (position, member) in members.iter().enumerate() {
            tx.execute(
                "INSERT INTO task_repositories \
                 (task_id, repo_id, position, base_ref, base_commit, branch, worktree_state) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending')",
                params![
                    task_param(id),
                    member.repo_id.as_str(),
                    position as i64,
                    member.base_ref,
                    member.base_commit,
                    branch,
                ],
            )?;
        }
        let op = insert_operation(&tx, OperationKind::Provision, Some(id), None)?;
        tx.commit()?;
        Ok((id, op))
    }

    /// Deletes a task and its history: sessions, runs and worktree records.
    /// Refused while a run is unfinished or an operation on the task is
    /// running. Journal entries keep their history without the reference.
    /// The task's ID becomes free to use again.
    pub fn delete_task(&mut self, id: TaskId) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        let busy: Option<String> = tx
            .query_row(
                "SELECT id FROM runs WHERE task_id = ?1 AND state IN ('starting', 'running')",
                [task_param(id)],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(run) = busy {
            return Err(StoreError::ActiveRun {
                task: id,
                run: parse(run)?,
            });
        }
        let running_op: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM operations WHERE task_id = ?1 AND state = 'running')",
            [task_param(id)],
            |r| r.get(0),
        )?;
        if running_op {
            return Err(StoreError::ConcurrentChange(id));
        }
        tx.execute("DELETE FROM runs WHERE task_id = ?1", [task_param(id)])?;
        tx.execute("DELETE FROM sessions WHERE task_id = ?1", [task_param(id)])?;
        tx.execute(
            "DELETE FROM task_repositories WHERE task_id = ?1",
            [task_param(id)],
        )?;
        tx.execute(
            "UPDATE operations SET task_id = NULL WHERE task_id = ?1",
            [task_param(id)],
        )?;
        let deleted = tx.execute("DELETE FROM tasks WHERE id = ?1", [task_param(id)])?;
        if deleted == 0 {
            return Err(StoreError::TaskNotFound(id));
        }
        tx.commit()?;
        Ok(())
    }

    /// Returns one task with its members.
    pub fn task(&self, id: TaskId) -> Result<Option<TaskRecord>, StoreError> {
        let raw = self
            .conn
            .query_row(
                "SELECT id, title, state, last_error, created_at, updated_at, kind \
                 FROM tasks WHERE id = ?1",
                [task_param(id)],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, title, state, last_error, created_at, updated_at, kind)) = raw else {
            return Ok(None);
        };
        let id = task_id(id)?;
        Ok(Some(TaskRecord {
            id,
            title,
            kind: parse(kind)?,
            state: parse(state)?,
            last_error,
            created_at,
            updated_at,
            members: self.members(id)?,
        }))
    }

    /// Returns all tasks, newest first.
    pub fn tasks(&self) -> Result<Vec<TaskRecord>, StoreError> {
        let mut stmt = self.conn.prepare("SELECT id FROM tasks ORDER BY id DESC")?;
        let ids: Vec<i64> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(task) = self.task(task_id(id)?)? {
                out.push(task);
            }
        }
        Ok(out)
    }

    fn members(&self, id: TaskId) -> Result<Vec<MemberRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT repo_id, position, base_ref, base_commit, branch, worktree_state \
             FROM task_repositories WHERE task_id = ?1 ORDER BY position",
        )?;
        let rows = stmt.query_map([task_param(id)], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, u32>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;
        rows.map(|row| {
            let (repo_id, position, base_ref, base_commit, branch, state) = row?;
            Ok(MemberRecord {
                repo_id: parse(repo_id)?,
                position,
                base_ref,
                base_commit,
                branch,
                state: parse(state)?,
            })
        })
        .collect()
    }

    /// Applies a task state-machine event. The update only succeeds if the
    /// stored state still equals the state the event was validated against.
    /// `error` replaces the task's last error (use `None` to clear it).
    pub fn apply_task_event(
        &mut self,
        id: TaskId,
        event: TaskEvent,
        error: Option<&str>,
    ) -> Result<TaskState, StoreError> {
        let tx = self.conn.transaction()?;
        let current: String = tx
            .query_row(
                "SELECT state FROM tasks WHERE id = ?1",
                [task_param(id)],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(StoreError::TaskNotFound(id))?;
        let current: TaskState = parse(current)?;
        let next = current.apply(event)?;
        let changed = tx.execute(
            &format!(
                "UPDATE tasks SET state = ?2, last_error = ?4, updated_at = {NOW} \
                 WHERE id = ?1 AND state = ?3"
            ),
            params![task_param(id), next.as_str(), current.as_str(), error],
        )?;
        if changed != 1 {
            return Err(StoreError::ConcurrentChange(id));
        }
        tx.commit()?;
        Ok(next)
    }

    /// Records a diagnostic on a task without changing its state, for
    /// example why a release was blocked.
    pub fn set_task_error(&mut self, id: TaskId, error: Option<&str>) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            &format!("UPDATE tasks SET last_error = ?2, updated_at = {NOW} WHERE id = ?1"),
            params![task_param(id), error],
        )?;
        if changed == 1 {
            Ok(())
        } else {
            Err(StoreError::TaskNotFound(id))
        }
    }

    /// Updates the progress of one task worktree.
    pub fn set_worktree_state(
        &mut self,
        task: TaskId,
        repo: &RepoId,
        state: WorktreeState,
    ) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE task_repositories SET worktree_state = ?3 WHERE task_id = ?1 AND repo_id = ?2",
            params![task_param(task), repo.as_str(), state.as_str()],
        )?;
        if changed == 1 {
            Ok(())
        } else {
            Err(StoreError::TaskNotFound(task))
        }
    }

    // ----- operations -----------------------------------------------------

    /// Journals the start of an operation.
    pub fn begin_operation(
        &mut self,
        kind: OperationKind,
        task: Option<TaskId>,
        repo: Option<&RepoId>,
    ) -> Result<OperationId, StoreError> {
        let tx = self.conn.transaction()?;
        let op = insert_operation(&tx, kind, task, repo)?;
        tx.commit()?;
        Ok(op)
    }

    /// Journals the outcome of an operation.
    pub fn finish_operation(
        &mut self,
        op: OperationId,
        outcome: Result<(), &str>,
    ) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        finish_operation_tx(&tx, op, outcome)?;
        tx.commit()?;
        Ok(())
    }

    /// Operations that were started and never finished, oldest first.
    pub fn running_operations(&self) -> Result<Vec<OperationRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, task_id, repo_id, state, error, started_at \
             FROM operations WHERE state = 'running' ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?;
        rows.map(|row| {
            let (id, kind, task, repo, state, error, started_at) = row?;
            Ok(OperationRecord {
                id,
                kind: parse(kind)?,
                task_id: task.map(task_id).transpose()?,
                repo_id: repo.map(parse).transpose()?,
                state: parse(state)?,
                error,
                started_at,
            })
        })
        .collect()
    }
}

fn finish_operation_tx(
    tx: &Transaction<'_>,
    op: OperationId,
    outcome: Result<(), &str>,
) -> Result<(), StoreError> {
    let (state, error) = match outcome {
        Ok(()) => (OperationState::Succeeded, None),
        Err(e) => (OperationState::Failed, Some(e)),
    };
    tx.execute(
        &format!(
            "UPDATE operations SET state = ?2, error = ?3, finished_at = {NOW} \
             WHERE id = ?1 AND state = 'running'"
        ),
        params![op, state.as_str(), error],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(s: &str) -> RepoId {
        RepoId::new(s).unwrap()
    }

    fn store_with_repos(ids: &[&str]) -> Store {
        let mut store = Store::open_in_memory().unwrap();
        for id in ids {
            let op = store
                .begin_clone(&repo(id), "https://example.invalid/x.git", false)
                .unwrap();
            store.finish_clone(op, &repo(id), Ok(())).unwrap();
        }
        store
    }

    #[test]
    fn clone_lifecycle_and_duplicates() {
        let mut store = Store::open_in_memory().unwrap();
        let op = store.begin_clone(&repo("frontend"), "u", true).unwrap();
        assert_eq!(store.running_operations().unwrap().len(), 1);
        assert_eq!(
            store.repository(&repo("frontend")).unwrap().unwrap().state,
            RepoState::Cloning
        );
        store
            .finish_clone(op, &repo("frontend"), Err("boom"))
            .unwrap();
        let rec = store.repository(&repo("frontend")).unwrap().unwrap();
        assert_eq!(rec.state, RepoState::CloneFailed);
        assert_eq!(rec.last_error.as_deref(), Some("boom"));
        assert!(rec.is_frontend);
        assert!(store.running_operations().unwrap().is_empty());
        assert!(matches!(
            store.begin_clone(&repo("frontend"), "u", false),
            Err(StoreError::RepositoryExists(_))
        ));
    }

    #[test]
    fn task_creation_orders_members_and_names_branches() {
        let mut store = store_with_repos(&["backend", "frontend"]);
        let members = [
            NewMember {
                repo_id: repo("frontend"),
                base_ref: "origin/main".into(),
                base_commit: "a".repeat(40),
            },
            NewMember {
                repo_id: repo("backend"),
                base_ref: "main".into(),
                base_commit: "b".repeat(40),
            },
        ];
        let (id, _op) = store
            .create_task(&NewTask::titled("Fix login"), &members)
            .unwrap();
        let task = store.task(id).unwrap().unwrap();
        assert_eq!(task.state, TaskState::Provisioning);
        assert_eq!(task.members[0].repo_id, repo("frontend"));
        assert_eq!(task.members[1].repo_id, repo("backend"));
        assert!(task.members.iter().all(|m| m.branch == "feat/fix-login"));
        assert!(
            task.members
                .iter()
                .all(|m| m.state == WorktreeState::Pending)
        );
        assert_eq!(store.tasks().unwrap().len(), 1);
    }

    #[test]
    fn task_events_follow_state_machine() {
        let mut store = store_with_repos(&["frontend"]);
        let (id, op) = store
            .create_task(
                &NewTask::titled("t"),
                &[NewMember {
                    repo_id: repo("frontend"),
                    base_ref: "main".into(),
                    base_commit: "c".repeat(40),
                }],
            )
            .unwrap();
        assert!(matches!(
            store.apply_task_event(id, TaskEvent::Close, None),
            Err(StoreError::Transition(_))
        ));
        assert_eq!(
            store
                .apply_task_event(id, TaskEvent::ProvisionSucceeded, None)
                .unwrap(),
            TaskState::Ready
        );
        store.finish_operation(op, Ok(())).unwrap();
        store.set_task_error(id, Some("note")).unwrap();
        assert_eq!(
            store.task(id).unwrap().unwrap().last_error.as_deref(),
            Some("note")
        );
        let missing = TaskId::new(999).unwrap();
        assert!(matches!(
            store.apply_task_event(missing, TaskEvent::Close, None),
            Err(StoreError::TaskNotFound(_))
        ));
    }

    #[test]
    fn task_ids_are_never_reused() {
        let mut store = store_with_repos(&["frontend"]);
        let member = [NewMember {
            repo_id: repo("frontend"),
            base_ref: "main".into(),
            base_commit: "c".repeat(40),
        }];
        let (a, _) = store.create_task(&NewTask::titled("a"), &member).unwrap();
        store
            .conn
            .execute("DELETE FROM operations WHERE task_id = ?1", [task_param(a)])
            .unwrap();
        store
            .conn
            .execute(
                "DELETE FROM task_repositories WHERE task_id = ?1",
                [task_param(a)],
            )
            .unwrap();
        store
            .conn
            .execute("DELETE FROM tasks WHERE id = ?1", [task_param(a)])
            .unwrap();
        let (b, _) = store.create_task(&NewTask::titled("b"), &member).unwrap();
        assert!(b.get() > a.get());
    }
}
