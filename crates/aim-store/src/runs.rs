//! Sessions and runs.

use aim_core::{RepoId, RunEvent, RunId, RunState, SessionId, TaskId, TaskState};
use rusqlite::{OptionalExtension, Row, params};

use crate::catalog::{NOW, parse, task_id, task_param};
use crate::{Store, StoreError};

/// Input for recording a new run (and its new session).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRun {
    pub task: TaskId,
    pub tool: String,
    pub anchor_repo: RepoId,
    pub idempotency_key: String,
    pub program: String,
    pub cwd: String,
}

/// Outcome of [`Store::begin_run`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BeginRun {
    /// A new run was recorded in state `starting`.
    Created { run: RunId, session: SessionId },
    /// A run with the same idempotency key already exists.
    Existing(Box<RunRecord>),
}

/// A recorded run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRecord {
    pub id: RunId,
    pub session_id: SessionId,
    pub task_id: TaskId,
    pub idempotency_key: String,
    pub state: RunState,
    pub program: String,
    pub cwd: String,
    pub pid: Option<i64>,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<i32>,
    pub error: Option<String>,
    pub log_truncated: bool,
    pub started_at: String,
    pub ended_at: Option<String>,
}

const RUN_COLUMNS: &str = "id, session_id, task_id, idempotency_key, state, program, cwd, pid, \
     exit_code, exit_signal, error, log_truncated, started_at, ended_at";

type RawRun = (
    String,
    String,
    i64,
    String,
    String,
    String,
    String,
    Option<i64>,
    Option<i32>,
    Option<i32>,
    Option<String>,
    bool,
    String,
    Option<String>,
);

fn raw_run(r: &Row<'_>) -> rusqlite::Result<RawRun> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get(7)?,
        r.get(8)?,
        r.get(9)?,
        r.get(10)?,
        r.get(11)?,
        r.get(12)?,
        r.get(13)?,
    ))
}

fn run_record(raw: RawRun) -> Result<RunRecord, StoreError> {
    let (
        id,
        session_id,
        task,
        idempotency_key,
        state,
        program,
        cwd,
        pid,
        exit_code,
        exit_signal,
        error,
        log_truncated,
        started_at,
        ended_at,
    ) = raw;
    Ok(RunRecord {
        id: parse(id)?,
        session_id: parse(session_id)?,
        task_id: task_id(task)?,
        idempotency_key,
        state: parse(state)?,
        program,
        cwd,
        pid,
        exit_code,
        exit_signal,
        error,
        log_truncated,
        started_at,
        ended_at,
    })
}

/// How a run ended, for [`Store::finish_run`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunEnd {
    pub exit_code: Option<i32>,
    pub exit_signal: Option<i32>,
    pub error: Option<String>,
    pub log_truncated: bool,
}

impl Store {
    /// Records a new session and run in state `starting`, or returns the
    /// existing run for the same task and idempotency key.
    ///
    /// In the same transaction it requires the task to be `ready` and to
    /// have no other unfinished run.
    pub fn begin_run(&mut self, new: &NewRun) -> Result<BeginRun, StoreError> {
        let tx = self.conn.transaction()?;
        let existing = tx
            .query_row(
                &format!(
                    "SELECT {RUN_COLUMNS} FROM runs WHERE task_id = ?1 AND idempotency_key = ?2"
                ),
                params![task_param(new.task), new.idempotency_key],
                raw_run,
            )
            .optional()?;
        if let Some(raw) = existing {
            return Ok(BeginRun::Existing(Box::new(run_record(raw)?)));
        }
        let state: String = tx
            .query_row(
                "SELECT state FROM tasks WHERE id = ?1",
                [task_param(new.task)],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(StoreError::TaskNotFound(new.task))?;
        let state: TaskState = parse(state)?;
        if !state.allows_launch() {
            return Err(StoreError::TaskNotReady {
                task: new.task,
                state,
            });
        }
        let active: Option<String> = tx
            .query_row(
                "SELECT id FROM runs WHERE task_id = ?1 AND state IN ('starting', 'running')",
                [task_param(new.task)],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(run) = active {
            return Err(StoreError::ActiveRun {
                task: new.task,
                run: parse(run)?,
            });
        }
        let session = SessionId::generate();
        let run = RunId::generate();
        tx.execute(
            &format!(
                "INSERT INTO sessions (id, task_id, tool, anchor_repo, created_at) \
                 VALUES (?1, ?2, ?3, ?4, {NOW})"
            ),
            params![
                session.to_string(),
                task_param(new.task),
                new.tool,
                new.anchor_repo.as_str()
            ],
        )?;
        tx.execute(
            &format!(
                "INSERT INTO runs (id, session_id, task_id, idempotency_key, state, program, cwd, \
                 started_at) VALUES (?1, ?2, ?3, ?4, 'starting', ?5, ?6, {NOW})"
            ),
            params![
                run.to_string(),
                session.to_string(),
                task_param(new.task),
                new.idempotency_key,
                new.program,
                new.cwd
            ],
        )?;
        tx.commit()?;
        Ok(BeginRun::Created { run, session })
    }

    /// One run.
    pub fn run(&self, id: RunId) -> Result<Option<RunRecord>, StoreError> {
        self.conn
            .query_row(
                &format!("SELECT {RUN_COLUMNS} FROM runs WHERE id = ?1"),
                [id.to_string()],
                raw_run,
            )
            .optional()?
            .map(run_record)
            .transpose()
    }

    /// Runs of a task, newest first.
    pub fn runs_for_task(&self, task: TaskId) -> Result<Vec<RunRecord>, StoreError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {RUN_COLUMNS} FROM runs WHERE task_id = ?1 ORDER BY started_at DESC, id"
        ))?;
        let rows = stmt.query_map([task_param(task)], raw_run)?;
        rows.map(|r| run_record(r?)).collect()
    }

    /// The task's unfinished run, if any.
    pub fn active_run(&self, task: TaskId) -> Result<Option<RunId>, StoreError> {
        self.conn
            .query_row(
                "SELECT id FROM runs WHERE task_id = ?1 AND state IN ('starting', 'running')",
                [task_param(task)],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .map(parse)
            .transpose()
    }

    /// Applies a run state-machine event and records how the run ended.
    pub fn apply_run_event(
        &mut self,
        id: RunId,
        event: RunEvent,
        pid: Option<i64>,
        end: &RunEnd,
    ) -> Result<RunState, StoreError> {
        let tx = self.conn.transaction()?;
        let current: String = tx
            .query_row(
                "SELECT state FROM runs WHERE id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(StoreError::RunNotFound(id))?;
        let current: RunState = parse(current)?;
        let next = current.apply(event)?;
        let ended = if next.is_terminal() {
            NOW.to_owned()
        } else {
            "NULL".to_owned()
        };
        tx.execute(
            &format!(
                "UPDATE runs SET state = ?2, pid = COALESCE(?3, pid), exit_code = ?4, \
                 exit_signal = ?5, error = ?6, log_truncated = ?7, ended_at = {ended} \
                 WHERE id = ?1 AND state = ?8"
            ),
            params![
                id.to_string(),
                next.as_str(),
                pid,
                end.exit_code,
                end.exit_signal,
                end.error,
                end.log_truncated,
                current.as_str()
            ],
        )?;
        tx.commit()?;
        Ok(next)
    }

    /// Marks every unfinished run as `interrupted`. Called once when the
    /// server starts: any such run belonged to a previous server process.
    pub fn interrupt_unfinished_runs(&mut self) -> Result<Vec<RunId>, StoreError> {
        let tx = self.conn.transaction()?;
        let ids: Vec<String> = {
            let mut stmt =
                tx.prepare("SELECT id FROM runs WHERE state IN ('starting', 'running')")?;
            stmt.query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?
        };
        tx.execute(
            &format!(
                "UPDATE runs SET state = 'interrupted', ended_at = {NOW}, \
                 error = 'the server stopped while this run was unfinished' \
                 WHERE state IN ('starting', 'running')"
            ),
            [],
        )?;
        tx.commit()?;
        ids.into_iter().map(parse).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NewMember;
    use aim_core::TaskEvent;

    fn ready_task(store: &mut Store) -> TaskId {
        let repo = RepoId::new("frontend").unwrap();
        let op = store.begin_clone(&repo, "u", true).unwrap();
        store.finish_clone(op, &repo, Ok(())).unwrap();
        let (task, op) = store
            .create_task(
                "t",
                &[NewMember {
                    repo_id: repo,
                    base_ref: "main".into(),
                    base_commit: "a".repeat(40),
                }],
            )
            .unwrap();
        store
            .apply_task_event(task, TaskEvent::ProvisionSucceeded, None)
            .unwrap();
        store.finish_operation(op, Ok(())).unwrap();
        task
    }

    fn new_run(task: TaskId, key: &str) -> NewRun {
        NewRun {
            task,
            tool: "fake".into(),
            anchor_repo: RepoId::new("frontend").unwrap(),
            idempotency_key: key.into(),
            program: "/bin/sh".into(),
            cwd: "/tmp".into(),
        }
    }

    fn created(b: BeginRun) -> RunId {
        match b {
            BeginRun::Created { run, .. } => run,
            BeginRun::Existing(r) => panic!("unexpected existing run {}", r.id),
        }
    }

    #[test]
    fn idempotent_begin_and_single_active_run() {
        let mut store = Store::open_in_memory().unwrap();
        let task = ready_task(&mut store);
        let run = created(store.begin_run(&new_run(task, "k1")).unwrap());
        match store.begin_run(&new_run(task, "k1")).unwrap() {
            BeginRun::Existing(r) => assert_eq!(r.id, run),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            store.begin_run(&new_run(task, "k2")),
            Err(StoreError::ActiveRun { .. })
        ));
        assert_eq!(store.active_run(task).unwrap(), Some(run));

        store
            .apply_run_event(run, RunEvent::Spawned, Some(42), &RunEnd::default())
            .unwrap();
        let end = RunEnd {
            exit_code: Some(0),
            ..RunEnd::default()
        };
        assert_eq!(
            store
                .apply_run_event(run, RunEvent::Exited { success: true }, None, &end)
                .unwrap(),
            RunState::Succeeded
        );
        let rec = store.run(run).unwrap().unwrap();
        assert_eq!(rec.pid, Some(42));
        assert_eq!(rec.exit_code, Some(0));
        assert!(rec.ended_at.is_some());
        assert_eq!(store.active_run(task).unwrap(), None);
        created(store.begin_run(&new_run(task, "k2")).unwrap());
    }

    #[test]
    fn launch_requires_ready_task() {
        let mut store = Store::open_in_memory().unwrap();
        let task = ready_task(&mut store);
        store
            .apply_task_event(task, TaskEvent::Close, None)
            .unwrap();
        assert!(matches!(
            store.begin_run(&new_run(task, "k")),
            Err(StoreError::TaskNotReady { .. })
        ));
    }

    #[test]
    fn unfinished_runs_become_interrupted() {
        let mut store = Store::open_in_memory().unwrap();
        let task = ready_task(&mut store);
        let run = created(store.begin_run(&new_run(task, "k")).unwrap());
        store
            .apply_run_event(run, RunEvent::Spawned, Some(1), &RunEnd::default())
            .unwrap();
        assert_eq!(store.interrupt_unfinished_runs().unwrap(), vec![run]);
        let rec = store.run(run).unwrap().unwrap();
        assert_eq!(rec.state, RunState::Interrupted);
        assert!(rec.error.is_some());
        assert!(store.interrupt_unfinished_runs().unwrap().is_empty());
        // A terminal run never changes again.
        assert!(
            store
                .apply_run_event(run, RunEvent::ServerLost, None, &RunEnd::default())
                .is_err()
        );
    }
}
