//! Maintenance helpers that work across schema versions: they never migrate
//! and only touch tables that every version has. Used by `atreon backup` and
//! by upgrades, which may run a binary whose schema is newer than the
//! database's.

use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

use rusqlite::backup::Backup;
use rusqlite::{Connection, OpenFlags};

use crate::StoreError;

fn open_plain(db: &Path) -> Result<Connection, StoreError> {
    if !db.exists() {
        return Err(StoreError::Missing(db.to_owned()));
    }
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.pragma_update(None, "busy_timeout", 5000)?;
    conn.execute_batch("PRAGMA query_only = ON")?;
    Ok(conn)
}

/// Number of runs a server could still be supervising (`starting` or
/// `running`). Safe while the server runs.
pub fn unfinished_runs(db: &Path) -> Result<u64, StoreError> {
    let conn = open_plain(db)?;
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM runs WHERE state IN ('starting', 'running')",
        [],
        |r| r.get(0),
    )?;
    Ok(count as u64)
}

/// Copies `db` to the new file `dest` (mode 0600) with SQLite's online
/// backup API, which produces a consistent snapshot even while the server
/// writes. Fails if `dest` exists.
pub fn backup_database(db: &Path, dest: &Path) -> Result<(), StoreError> {
    let source = open_plain(db)?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dest)
        .map_err(|source| StoreError::Io {
            path: dest.to_owned(),
            source,
        })?;
    let mut target = Connection::open(dest)?;
    let backup = Backup::new(&source, &mut target)?;
    backup.run_to_completion(256, Duration::from_millis(10), None)?;
    Ok(())
}

/// The schema version (`user_version`) of `db`, without migrating it.
pub fn database_schema_version(db: &Path) -> Result<u32, StoreError> {
    Ok(open_plain(db)?.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// Replaces the contents of `db` with the backup `src`, through SQLite's
/// backup API so its WAL files stay consistent. Only for a database no
/// server is using (the caller holds the instance lock).
pub fn restore_database(src: &Path, db: &Path) -> Result<(), StoreError> {
    let source = open_plain(src)?;
    if !db.exists() {
        return Err(StoreError::Missing(db.to_owned()));
    }
    let mut target = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    target.pragma_update(None, "busy_timeout", 5000)?;
    let backup = Backup::new(&source, &mut target)?;
    backup.run_to_completion(256, Duration::from_millis(10), None)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn counts_unfinished_runs_and_backs_up_a_live_database() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("manager.db");
        let store = Store::create(&db).unwrap();
        assert_eq!(unfinished_runs(&db).unwrap(), 0);

        let dest = tmp.path().join("copy.db");
        backup_database(&db, &dest).unwrap();
        let mode = std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        // The copy is a complete database at the same schema version.
        let copy = Store::open_existing(&dest).unwrap();
        assert_eq!(
            copy.schema_version().unwrap(),
            store.schema_version().unwrap()
        );
        // Never overwrites.
        assert!(matches!(
            backup_database(&db, &dest),
            Err(StoreError::Io { .. })
        ));
        assert!(matches!(
            unfinished_runs(&tmp.path().join("missing.db")),
            Err(StoreError::Missing(_))
        ));
    }

    #[test]
    fn restores_a_backup_over_a_newer_schema() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("manager.db");
        let store = Store::create(&db).unwrap();
        let version = store.schema_version().unwrap();
        drop(store);
        let dest = tmp.path().join("copy.db");
        backup_database(&db, &dest).unwrap();

        // A newer binary migrated the live database.
        let conn = Connection::open(&db).unwrap();
        conn.pragma_update(None, "user_version", version + 1)
            .unwrap();
        drop(conn);
        assert_eq!(database_schema_version(&db).unwrap(), version + 1);

        restore_database(&dest, &db).unwrap();
        assert_eq!(database_schema_version(&db).unwrap(), version);
        Store::open_existing(&db).unwrap();
    }
}
