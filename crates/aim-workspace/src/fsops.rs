//! Filesystem helpers for task-private files.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

use crate::WorkspaceError;

/// Whether `path` exists, without following a final symlink.
pub(crate) fn exists(path: &Path) -> Result<bool, WorkspaceError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(WorkspaceError::io(path, e)),
    }
}

/// Creates one new private directory (0700). Fails if anything exists there.
pub(crate) fn create_private_dir(path: &Path) -> Result<(), WorkspaceError> {
    DirBuilder::new().mode(0o700).create(path).map_err(|e| {
        if e.kind() == io::ErrorKind::AlreadyExists {
            WorkspaceError::PathExists(path.to_owned())
        } else {
            WorkspaceError::io(path, e)
        }
    })
}

/// Ensures `path` is a real directory (not a symlink), creating it with mode
/// 0700 when missing.
pub(crate) fn ensure_private_dir(path: &Path) -> Result<(), WorkspaceError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() => Ok(()),
        Ok(_) => Err(WorkspaceError::PathExists(path.to_owned())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => create_private_dir(path),
        Err(e) => Err(WorkspaceError::io(path, e)),
    }
}

/// Replaces `path` atomically with `contents` (mode 0600): writes a
/// temporary file in the same directory, flushes it, renames it over the
/// target and flushes the directory.
pub(crate) fn write_atomic(path: &Path, contents: &[u8]) -> Result<(), WorkspaceError> {
    let dir = path
        .parent()
        .ok_or_else(|| WorkspaceError::InvalidInput(format!("{} has no parent", path.display())))?;
    let name = path.file_name().ok_or_else(|| {
        WorkspaceError::InvalidInput(format!("{} has no file name", path.display()))
    })?;
    let mut suffix = [0u8; 8];
    getrandom::fill(&mut suffix).map_err(|e| WorkspaceError::Unexpected(e.to_string()))?;
    let suffix: String = suffix.iter().map(|b| format!("{b:02x}")).collect();
    let tmp = dir.join(format!(".{}.tmp-{suffix}", name.to_string_lossy()));

    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(contents)?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        File::open(dir)?.sync_all()
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(WorkspaceError::io(path, e));
    }
    Ok(())
}
