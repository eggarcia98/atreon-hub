//! SQLite storage for one instance (`<root>/data/manager.db`).
//!
//! Schema changes are numbered SQL files applied in order; the applied count
//! is kept in SQLite's `user_version` header field.

use std::fs::OpenOptions;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use atreon_core::{InstanceId, InstanceName, RoomId, TransitionError};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

mod catalog;
mod maintenance;
mod runs;

pub use catalog::{
    MemberRecord, NewMember, NewRoom, OperationId, OperationRecord, RepositoryRecord, RoomRecord,
};
pub use maintenance::{
    backup_database, database_schema_version, restore_database, unfinished_runs,
};
pub use runs::{BeginRun, NewRun, RunEnd, RunRecord, SessionRecord};

/// Ordered schema migrations. Never edit or reorder an applied entry; append
/// a new file instead.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_schema.sql"),
    include_str!("../migrations/0002_room_dir.sql"),
    include_str!("../migrations/0003_pre_rooms.sql"),
    include_str!("../migrations/0004_repository_edit.sql"),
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
    #[error("repository {id} is used by room {room}; delete or release that room first")]
    RepositoryInUse { id: String, room: RoomId },
    #[error("room {0} does not exist")]
    RoomNotFound(RoomId),
    #[error("room {0} already exists; choose another ID or leave it empty")]
    RoomExists(RoomId),
    #[error("room {0} was changed concurrently; retry the operation")]
    ConcurrentChange(RoomId),
    #[error(transparent)]
    Transition(#[from] TransitionError),
    #[error("database contains an invalid record: {0}")]
    InvalidRecord(String),
    #[error("room {room} is {state}; agents can only be launched in a ready room")]
    RoomNotReady {
        room: RoomId,
        state: atreon_core::RoomState,
    },
    #[error("room {room} already has an active run ({run})")]
    ActiveRun {
        room: RoomId,
        run: atreon_core::RunId,
    },
    #[error("run {0} does not exist")]
    RunNotFound(atreon_core::RunId),
    #[error("session {0} does not exist")]
    SessionNotFound(atreon_core::SessionId),
    #[error("session {0} cannot be resumed with a different room, tool, anchor or scope")]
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
    fn older_rooms_keep_their_room_id_folder() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        conn.execute(
            "INSERT INTO rooms (id, title, state, created_at, updated_at) \
             VALUES (7, 'Fix login', 'ready', 'now', 'now')",
            [],
        )
        .unwrap();
        let store = Store::configure(conn).unwrap();
        let room = atreon_core::RoomId::new(7).unwrap();
        assert_eq!(store.room(room).unwrap().unwrap().dir, "room-7");
        assert_eq!(store.room_by_dir("room-7").unwrap(), Some(room));
    }

    #[test]
    fn existing_rooms_keep_their_members_and_branch_as_rooms() {
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.execute_batch(MIGRATIONS[1]).unwrap();
        conn.pragma_update(None, "user_version", 2).unwrap();
        conn.execute_batch(
            "INSERT INTO repositories (id, remote_url, state, created_at, updated_at) \
               VALUES ('frontend', 'u', 'ready', 'now', 'now'); \
             INSERT INTO rooms (id, title, state, created_at, updated_at, dir) \
               VALUES (3, 'Fix login', 'ready', 'now', 'now', 'fix-login'); \
             INSERT INTO room_repositories \
               (room_id, repo_id, position, base_ref, base_commit, branch, worktree_state) \
               VALUES (3, 'frontend', 0, 'origin/main', 'abc', 'feat/fix-login', 'created');",
        )
        .unwrap();
        let store = Store::configure(conn).unwrap();
        let room = store
            .room(atreon_core::RoomId::new(3).unwrap())
            .unwrap()
            .unwrap();
        assert!(!room.pre_room);
        assert_eq!(room.members.len(), 1);
        assert_eq!(room.members[0].branch.as_deref(), Some("feat/fix-login"));
        assert_eq!(room.members[0].base_commit, "abc");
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
