//! Sessions and runs.

use atreon_core::{RepoId, RoomId, RoomState, RunEvent, RunId, RunState, SessionId, SessionScope};
use rusqlite::{OptionalExtension, Row, params};

use crate::catalog::{NOW, parse, room_id, room_param};
use crate::{Store, StoreError};

/// Input for recording a new run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRun {
    pub room: RoomId,
    pub tool: String,
    pub anchor_repo: RepoId,
    pub scope: SessionScope,
    /// `None` starts a new session; `Some` adds a run to that existing
    /// session (native resume), which must match room, tool, anchor and
    /// scope.
    pub session: Option<SessionId>,
    /// Provider-native conversation ID for a new session, if the tool
    /// supports one.
    pub native_session_id: Option<String>,
    /// Version of the tool executable used by this run.
    pub tool_version: Option<String>,
    pub idempotency_key: String,
    pub program: String,
    pub cwd: String,
    /// A console: the manual shell beside the agent. A room may have one
    /// unfinished agent run and one unfinished console at the same time.
    pub console: bool,
}

/// A recorded session: one logical conversation with one tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    pub id: SessionId,
    pub room_id: RoomId,
    pub tool: String,
    pub anchor_repo: RepoId,
    pub scope: SessionScope,
    pub native_session_id: Option<String>,
    pub created_at: String,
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
    pub room_id: RoomId,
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
    pub tool_version: Option<String>,
    pub console: bool,
}

const RUN_COLUMNS: &str = "id, session_id, room_id, idempotency_key, state, program, cwd, pid, \
     exit_code, exit_signal, error, log_truncated, started_at, ended_at, tool_version, console";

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
    Option<String>,
    bool,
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
        r.get(14)?,
        r.get(15)?,
    ))
}

fn run_record(raw: RawRun) -> Result<RunRecord, StoreError> {
    let (
        id,
        session_id,
        room,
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
        tool_version,
        console,
    ) = raw;
    Ok(RunRecord {
        id: parse(id)?,
        session_id: parse(session_id)?,
        room_id: room_id(room)?,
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
        tool_version,
        console,
    })
}

const SESSION_COLUMNS: &str =
    "id, room_id, tool, anchor_repo, scope, native_session_id, created_at";

type RawSession = (String, i64, String, String, String, Option<String>, String);

fn raw_session(r: &Row<'_>) -> rusqlite::Result<RawSession> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
    ))
}

fn session_record(raw: RawSession) -> Result<SessionRecord, StoreError> {
    let (id, room, tool, anchor, scope, native_session_id, created_at) = raw;
    Ok(SessionRecord {
        id: parse(id)?,
        room_id: room_id(room)?,
        tool,
        anchor_repo: parse(anchor)?,
        scope: parse(scope)?,
        native_session_id,
        created_at,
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
    /// existing run for the same room and idempotency key.
    ///
    /// In the same transaction it requires the room to be `ready` and to
    /// have no other unfinished run of the same kind (agent or console).
    pub fn begin_run(&mut self, new: &NewRun) -> Result<BeginRun, StoreError> {
        let tx = self.conn.transaction()?;
        let existing = tx
            .query_row(
                &format!(
                    "SELECT {RUN_COLUMNS} FROM runs WHERE room_id = ?1 AND idempotency_key = ?2"
                ),
                params![room_param(new.room), new.idempotency_key],
                raw_run,
            )
            .optional()?;
        if let Some(raw) = existing {
            return Ok(BeginRun::Existing(Box::new(run_record(raw)?)));
        }
        let state: String = tx
            .query_row(
                "SELECT state FROM rooms WHERE id = ?1",
                [room_param(new.room)],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(StoreError::RoomNotFound(new.room))?;
        let state: RoomState = parse(state)?;
        if !state.allows_launch() {
            return Err(StoreError::RoomNotReady {
                room: new.room,
                state,
            });
        }
        let active: Option<String> = tx
            .query_row(
                "SELECT id FROM runs WHERE room_id = ?1 AND console = ?2 \
                 AND state IN ('starting', 'running')",
                params![room_param(new.room), new.console],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(run) = active {
            return Err(StoreError::ActiveRun {
                room: new.room,
                run: parse(run)?,
            });
        }
        let session = match new.session {
            Some(id) => {
                let existing = tx
                    .query_row(
                        &format!("SELECT {SESSION_COLUMNS} FROM sessions WHERE id = ?1"),
                        [id.to_string()],
                        raw_session,
                    )
                    .optional()?
                    .ok_or(StoreError::SessionNotFound(id))?;
                let existing = session_record(existing)?;
                if existing.room_id != new.room
                    || existing.tool != new.tool
                    || existing.anchor_repo != new.anchor_repo
                    || existing.scope != new.scope
                {
                    return Err(StoreError::SessionMismatch(id));
                }
                id
            }
            None => {
                let id = SessionId::generate();
                tx.execute(
                    &format!(
                        "INSERT INTO sessions (id, room_id, tool, anchor_repo, scope, \
                         native_session_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, {NOW})"
                    ),
                    params![
                        id.to_string(),
                        room_param(new.room),
                        new.tool,
                        new.anchor_repo.as_str(),
                        new.scope.as_str(),
                        new.native_session_id,
                    ],
                )?;
                id
            }
        };
        let run = RunId::generate();
        tx.execute(
            &format!(
                "INSERT INTO runs (id, session_id, room_id, idempotency_key, state, program, cwd, \
                 tool_version, console, started_at) \
                 VALUES (?1, ?2, ?3, ?4, 'starting', ?5, ?6, ?7, ?8, {NOW})"
            ),
            params![
                run.to_string(),
                session.to_string(),
                room_param(new.room),
                new.idempotency_key,
                new.program,
                new.cwd,
                new.tool_version,
                new.console,
            ],
        )?;
        tx.commit()?;
        Ok(BeginRun::Created { run, session })
    }

    /// One session.
    pub fn session(&self, id: SessionId) -> Result<Option<SessionRecord>, StoreError> {
        self.conn
            .query_row(
                &format!("SELECT {SESSION_COLUMNS} FROM sessions WHERE id = ?1"),
                [id.to_string()],
                raw_session,
            )
            .optional()?
            .map(session_record)
            .transpose()
    }

    /// Sessions of a room, newest first.
    pub fn sessions_for_room(&self, room: RoomId) -> Result<Vec<SessionRecord>, StoreError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {SESSION_COLUMNS} FROM sessions WHERE room_id = ?1 \
             ORDER BY created_at DESC, id"
        ))?;
        let rows = stmt.query_map([room_param(room)], raw_session)?;
        rows.map(|r| session_record(r?)).collect()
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

    /// Sessions of `tool` created at or after `since` (RFC 3339 UTC) whose
    /// native ID is still unknown, oldest first.
    pub fn sessions_awaiting_native_id(
        &self,
        tool: &str,
        since: &str,
    ) -> Result<Vec<SessionRecord>, StoreError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {SESSION_COLUMNS} FROM sessions \
             WHERE tool = ?1 AND native_session_id IS NULL AND created_at >= ?2 \
             ORDER BY created_at, id"
        ))?;
        let rows = stmt.query_map(params![tool, since], raw_session)?;
        rows.map(|r| session_record(r?)).collect()
    }

    /// Records the native ID found for a session. Returns `false` when the
    /// session already has one or another session of the same tool owns it.
    pub fn link_native_session(
        &mut self,
        session: SessionId,
        native_id: &str,
    ) -> Result<bool, StoreError> {
        let tx = self.conn.transaction()?;
        let taken: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM sessions s JOIN sessions me ON me.id = ?1 \
             WHERE s.tool = me.tool AND s.native_session_id = ?2)",
            params![session.to_string(), native_id],
            |r| r.get(0),
        )?;
        if taken {
            return Ok(false);
        }
        let changed = tx.execute(
            "UPDATE sessions SET native_session_id = ?2 \
             WHERE id = ?1 AND native_session_id IS NULL",
            params![session.to_string(), native_id],
        )?;
        tx.commit()?;
        Ok(changed == 1)
    }

    /// The tool of a run's session and the run's position in it (1 for the
    /// run that started the session, 2 for its first resume, …).
    pub fn run_in_session(&self, id: RunId) -> Result<Option<(String, u32)>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT s.tool, (SELECT COUNT(*) FROM runs r2 \
                     WHERE r2.session_id = r.session_id \
                       AND (r2.started_at < r.started_at \
                            OR (r2.started_at = r.started_at AND r2.rowid <= r.rowid))) \
                 FROM runs r JOIN sessions s ON s.id = r.session_id WHERE r.id = ?1",
                [id.to_string()],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?)),
            )
            .optional()?)
    }

    /// Runs of a room, newest first.
    pub fn runs_for_room(&self, room: RoomId) -> Result<Vec<RunRecord>, StoreError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {RUN_COLUMNS} FROM runs WHERE room_id = ?1 ORDER BY started_at DESC, id"
        ))?;
        let rows = stmt.query_map([room_param(room)], raw_run)?;
        rows.map(|r| run_record(r?)).collect()
    }

    /// The room's unfinished agent run, if any.
    pub fn active_run(&self, room: RoomId) -> Result<Option<RunId>, StoreError> {
        self.active(room, "AND console = 0")
    }

    /// The room's unfinished console, if any.
    pub fn active_console(&self, room: RoomId) -> Result<Option<RunId>, StoreError> {
        self.active(room, "AND console = 1")
    }

    /// State of the room's newest agent run, if it ever had one.
    pub fn last_run_state(&self, room: RoomId) -> Result<Option<RunState>, StoreError> {
        self.conn
            .query_row(
                "SELECT state FROM runs WHERE room_id = ?1 AND console = 0 \
                 ORDER BY started_at DESC, rowid DESC LIMIT 1",
                [room_param(room)],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .map(parse)
            .transpose()
    }

    /// Any unfinished run of the room, agent or console. Closing or
    /// deleting a room waits for every one of them.
    pub fn any_active_run(&self, room: RoomId) -> Result<Option<RunId>, StoreError> {
        self.active(room, "")
    }

    fn active(&self, room: RoomId, filter: &str) -> Result<Option<RunId>, StoreError> {
        self.conn
            .query_row(
                &format!(
                    "SELECT id FROM runs WHERE room_id = ?1 {filter} \
                     AND state IN ('starting', 'running') ORDER BY console LIMIT 1"
                ),
                [room_param(room)],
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
    use crate::{NewMember, NewRoom};
    use atreon_core::RoomEvent;

    fn ready_room(store: &mut Store) -> RoomId {
        let repo = RepoId::new("frontend").unwrap();
        let op = store.begin_clone(&repo, "u", true).unwrap();
        store.finish_clone(op, &repo, Ok(())).unwrap();
        let (room, op) = store
            .create_room(
                &NewRoom::titled("t"),
                &[NewMember {
                    repo_id: repo,
                    base_ref: "main".into(),
                    base_commit: "a".repeat(40),
                }],
            )
            .unwrap();
        store
            .apply_room_event(room, RoomEvent::ProvisionSucceeded, None)
            .unwrap();
        store.finish_operation(op, Ok(())).unwrap();
        room
    }

    fn new_run(room: RoomId, key: &str) -> NewRun {
        NewRun {
            room,
            tool: "fake".into(),
            anchor_repo: RepoId::new("frontend").unwrap(),
            scope: SessionScope::Room,
            session: None,
            native_session_id: Some("native-1".into()),
            tool_version: Some("1.2.3".into()),
            idempotency_key: key.into(),
            program: "/bin/sh".into(),
            cwd: "/tmp".into(),
            console: false,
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
        let room = ready_room(&mut store);
        let run = created(store.begin_run(&new_run(room, "k1")).unwrap());
        match store.begin_run(&new_run(room, "k1")).unwrap() {
            BeginRun::Existing(r) => assert_eq!(r.id, run),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            store.begin_run(&new_run(room, "k2")),
            Err(StoreError::ActiveRun { .. })
        ));
        assert_eq!(store.active_run(room).unwrap(), Some(run));

        // One console may run beside the agent, but only one.
        let console = |key: &str| NewRun {
            tool: "shell".into(),
            console: true,
            ..new_run(room, key)
        };
        let shell = created(store.begin_run(&console("c1")).unwrap());
        assert!(matches!(
            store.begin_run(&console("c2")),
            Err(StoreError::ActiveRun { .. })
        ));
        assert_eq!(store.active_console(room).unwrap(), Some(shell));
        assert_eq!(store.active_run(room).unwrap(), Some(run));
        assert!(store.run(shell).unwrap().unwrap().console);
        store
            .apply_run_event(shell, RunEvent::Spawned, Some(43), &RunEnd::default())
            .unwrap();
        store
            .apply_run_event(
                shell,
                RunEvent::Exited { success: true },
                None,
                &RunEnd::default(),
            )
            .unwrap();
        assert_eq!(store.active_console(room).unwrap(), None);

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
        assert_eq!(store.active_run(room).unwrap(), None);
        created(store.begin_run(&new_run(room, "k2")).unwrap());
    }

    #[test]
    fn resume_reuses_a_matching_session_only() {
        let mut store = Store::open_in_memory().unwrap();
        let room = ready_room(&mut store);
        let BeginRun::Created { run, session } = store.begin_run(&new_run(room, "k1")).unwrap()
        else {
            panic!("expected a new run");
        };
        let rec = store.session(session).unwrap().unwrap();
        assert_eq!(rec.native_session_id.as_deref(), Some("native-1"));
        assert_eq!(rec.scope, SessionScope::Room);
        assert_eq!(
            store.run(run).unwrap().unwrap().tool_version.as_deref(),
            Some("1.2.3")
        );
        store
            .apply_run_event(run, RunEvent::SpawnFailed, None, &RunEnd::default())
            .unwrap();

        // Same session, new run.
        let mut resume = new_run(room, "k2");
        resume.session = Some(session);
        let BeginRun::Created { session: again, .. } = store.begin_run(&resume).unwrap() else {
            panic!("expected a new run");
        };
        assert_eq!(again, session);
        assert_eq!(store.sessions_for_room(room).unwrap().len(), 1);
        assert_eq!(store.runs_for_room(room).unwrap().len(), 2);

        // A different scope, tool or anchor is refused.
        let active = store.active_run(room).unwrap().unwrap();
        store
            .apply_run_event(active, RunEvent::SpawnFailed, None, &RunEnd::default())
            .unwrap();
        let mut wrong = new_run(room, "k3");
        wrong.session = Some(session);
        wrong.scope = SessionScope::Anchor;
        assert!(matches!(
            store.begin_run(&wrong),
            Err(StoreError::SessionMismatch(_))
        ));
        let mut missing = new_run(room, "k4");
        missing.session = Some(SessionId::generate());
        assert!(matches!(
            store.begin_run(&missing),
            Err(StoreError::SessionNotFound(_))
        ));
    }

    #[test]
    fn launch_requires_ready_room() {
        let mut store = Store::open_in_memory().unwrap();
        let room = ready_room(&mut store);
        store
            .apply_room_event(room, RoomEvent::Close, None)
            .unwrap();
        assert!(matches!(
            store.begin_run(&new_run(room, "k")),
            Err(StoreError::RoomNotReady { .. })
        ));
    }

    #[test]
    fn unfinished_runs_become_interrupted() {
        let mut store = Store::open_in_memory().unwrap();
        let room = ready_room(&mut store);
        let run = created(store.begin_run(&new_run(room, "k")).unwrap());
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
