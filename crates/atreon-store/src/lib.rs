//! SQLite storage for one instance (`<root>/data/manager.db`).
//!
//! Schema changes are numbered SQL files applied in order; the applied count
//! is kept in SQLite's `user_version` header field.

use std::fs::OpenOptions;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use atreon_core::{InstanceId, InstanceName, TaskId, TransitionError};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

mod catalog;
mod maintenance;
mod runs;

pub use catalog::{
    MemberRecord, NewMember, NewTask, OperationId, OperationRecord, RepositoryRecord, TaskRecord,
};
pub use maintenance::{backup_database, unfinished_runs};
pub use runs::{BeginRun, NewRun, RunEnd, RunRecord, SessionRecord};

/// Ordered schema migrations. Never edit or reorder an applied entry; append
/// a new file instead.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_instance.sql"),
    include_str!("../migrations/0002_catalog_tasks.sql"),
    include_str!("../migrations/0003_sessions_runs.sql"),
    include_str!("../migrations/0004_session_scope_tool_version.sql"),
    include_str!("../migrations/0005_task_kind.sql"),
    include_str!("../migrations/0006_run_console.sql"),
];

/// Errors raised by the store.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("database {0} does not exist")]
    Missing(PathBuf),
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(
        "database schema version {found} is newer than this binary supports ({supported}); \
         use a newer atreon"
    )]
    SchemaTooNew { found: u32, supported: u32 },
    #[error(
        "database schema version {found} differs from this binary's ({supported}); \
         restart the server with this binary first"
    )]
    SchemaMismatch { found: u32, supported: u32 },
    #[error(
        "database belongs to instance {found_name} ({found_id}), \
         but the config names {expected_name} ({expected_id})"
    )]
    InstanceMismatch {
        expected_id: String,
        expected_name: String,
        found_id: String,
        found_name: String,
    },
    #[error("database has no instance identity; it was not initialized by `instance init`")]
    Unbound,
    #[error("repository {0} already exists in the catalog")]
    RepositoryExists(String),
    #[error("repository {0} does not exist in the catalog")]
    RepositoryNotFound(String),
    #[error("repository {id} is {state}; {action}")]
    RepositoryState {
        id: String,
        state: atreon_core::RepoState,
        action: &'static str,
    },
    #[error("repository {id} is used by task {task}; delete or release that task first")]
    RepositoryInUse { id: String, task: TaskId },
    #[error("task {0} does not exist")]
    TaskNotFound(TaskId),
    #[error("task {0} already exists; choose another ID or leave it empty")]
    TaskExists(TaskId),
    #[error("task {0} was changed concurrently; retry the operation")]
    ConcurrentChange(TaskId),
    #[error(transparent)]
    Transition(#[from] TransitionError),
    #[error("database contains an invalid record: {0}")]
    InvalidRecord(String),
    #[error("task {task} is {state}; agents can only be launched in a ready task")]
    TaskNotReady {
        task: TaskId,
        state: atreon_core::TaskState,
    },
    #[error("task {task} already has an active run ({run})")]
    ActiveRun {
        task: TaskId,
        run: atreon_core::RunId,
    },
    #[error("run {0} does not exist")]
    RunNotFound(atreon_core::RunId),
    #[error("session {0} does not exist")]
    SessionNotFound(atreon_core::SessionId),
    #[error("session {0} cannot be resumed with a different task, tool, anchor or scope")]
    SessionMismatch(atreon_core::SessionId),
}

/// Result of binding the database to an instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binding {
    /// The identity was recorded now (first start).
    Created,
    /// The stored identity matches.
    Verified,
}

/// Open connection to an instance database.
#[derive(Debug)]
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Creates a new database file (mode 0600) and applies all migrations.
    /// Fails if the file already exists.
    pub fn create(path: &Path) -> Result<Self, StoreError> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(|source| StoreError::Io {
                path: path.to_owned(),
                source,
            })?;
        Self::open_existing(path)
    }

    /// Opens an existing database and applies pending migrations.
    pub fn open_existing(path: &Path) -> Result<Self, StoreError> {
        if !path.exists() {
            return Err(StoreError::Missing(path.to_owned()));
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        Self::configure(conn)
    }

    /// Opens an existing database for short reads while another process
    /// (the server) owns the instance. Never migrates or writes; the schema
    /// must be exactly the one this binary knows.
    pub fn open_for_reading(path: &Path) -> Result<Self, StoreError> {
        if !path.exists() {
            return Err(StoreError::Missing(path.to_owned()));
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        conn.execute_batch("PRAGMA query_only = ON")?;
        let store = Self { conn };
        let found = store.schema_version()?;
        let supported = Self::supported_schema_version();
        if found != supported {
            return Err(StoreError::SchemaMismatch { found, supported });
        }
        Ok(store)
    }

    /// Opens a private in-memory database, for tests.
    pub fn open_in_memory() -> Result<Self, StoreError> {
        Self::configure(Connection::open_in_memory()?)
    }

    fn configure(conn: Connection) -> Result<Self, StoreError> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        // WAL lets readers proceed while a write is in progress.
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        let mut store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    /// Number of migrations applied to this database.
    pub fn schema_version(&self) -> Result<u32, StoreError> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    /// Number of migrations this binary knows.
    pub fn supported_schema_version() -> u32 {
        MIGRATIONS.len() as u32
    }

    fn migrate(&mut self) -> Result<(), StoreError> {
        let current = self.schema_version()?;
        let supported = Self::supported_schema_version();
        if current > supported {
            return Err(StoreError::SchemaTooNew {
                found: current,
                supported,
            });
        }
        for (index, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", index as u32 + 1)?;
            tx.commit()?;
        }
        Ok(())
    }

    /// Records the instance identity on first use, or verifies it matches.
    pub fn bind_instance(
        &mut self,
        id: InstanceId,
        name: &InstanceName,
    ) -> Result<Binding, StoreError> {
        let tx = self.conn.transaction()?;
        let existing: Option<(String, String)> = tx
            .query_row(
                "SELECT instance_id, instance_name FROM instance WHERE singleton = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let binding = match existing {
            None => {
                tx.execute(
                    "INSERT INTO instance (singleton, instance_id, instance_name, created_at) \
                     VALUES (1, ?1, ?2, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                    params![id.to_string(), name.as_str()],
                )?;
                Binding::Created
            }
            Some((found_id, found_name))
                if found_id == id.to_string() && found_name == name.as_str() =>
            {
                Binding::Verified
            }
            Some((found_id, found_name)) => {
                return Err(StoreError::InstanceMismatch {
                    expected_id: id.to_string(),
                    expected_name: name.to_string(),
                    found_id,
                    found_name,
                });
            }
        };
        tx.commit()?;
        Ok(binding)
    }

    /// Verifies the stored identity without creating one.
    pub fn verify_instance(&self, id: InstanceId, name: &InstanceName) -> Result<(), StoreError> {
        let (found_id, found_name): (String, String) = self
            .conn
            .query_row(
                "SELECT instance_id, instance_name FROM instance WHERE singleton = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(StoreError::Unbound)?;
        if found_id == id.to_string() && found_name == name.as_str() {
            Ok(())
        } else {
            Err(StoreError::InstanceMismatch {
                expected_id: id.to_string(),
                expected_name: name.to_string(),
                found_id,
                found_name,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn name(s: &str) -> InstanceName {
        InstanceName::new(s).unwrap()
    }

    #[test]
    fn migrations_apply_once() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(
            store.schema_version().unwrap(),
            Store::supported_schema_version()
        );
    }

    #[test]
    fn bind_then_verify_and_reject_mismatch() {
        let mut store = Store::open_in_memory().unwrap();
        let id = InstanceId::generate();
        assert!(matches!(
            store.verify_instance(id, &name("dev")),
            Err(StoreError::Unbound)
        ));
        assert_eq!(
            store.bind_instance(id, &name("dev")).unwrap(),
            Binding::Created
        );
        assert_eq!(
            store.bind_instance(id, &name("dev")).unwrap(),
            Binding::Verified
        );
        store.verify_instance(id, &name("dev")).unwrap();

        let other = InstanceId::generate();
        assert!(matches!(
            store.bind_instance(other, &name("dev")),
            Err(StoreError::InstanceMismatch { .. })
        ));
        assert!(matches!(
            store.verify_instance(id, &name("prod")),
            Err(StoreError::InstanceMismatch { .. })
        ));
    }

    #[test]
    fn file_database_is_private_and_reopens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("manager.db");
        let id = InstanceId::generate();
        {
            let mut store = Store::create(&path).unwrap();
            store.bind_instance(id, &name("dev")).unwrap();
        }
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert!(matches!(Store::create(&path), Err(StoreError::Io { .. })));
        let store = Store::open_existing(&path).unwrap();
        store.verify_instance(id, &name("dev")).unwrap();
        assert!(matches!(
            Store::open_existing(&dir.path().join("missing.db")),
            Err(StoreError::Missing(_))
        ));
    }

    #[test]
    fn refuses_newer_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("manager.db");
        drop(Store::create(&path).unwrap());
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", 999).unwrap();
        drop(conn);
        assert!(matches!(
            Store::open_existing(&path),
            Err(StoreError::SchemaTooNew { found: 999, .. })
        ));
    }
}
