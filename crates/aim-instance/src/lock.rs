//! Exclusive per-instance lock.

use std::fs::{File, OpenOptions, TryLockError};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use crate::{InstanceError, ManagedRoot};

/// Holds an exclusive advisory lock on `<root>/data/instance.lock` until
/// dropped, so two processes cannot operate on the same instance at once.
#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
    path: PathBuf,
}

impl InstanceLock {
    /// Acquires the lock without waiting.
    pub fn acquire(root: &ManagedRoot) -> Result<Self, InstanceError> {
        let path = root.lock_path();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&path)
            .map_err(|e| InstanceError::io(&path, e))?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file, path }),
            Err(TryLockError::WouldBlock) => Err(InstanceError::AlreadyLocked(path)),
            Err(TryLockError::Error(e)) => Err(InstanceError::io(path, e)),
        }
    }

    /// Path of the lock file.
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}
