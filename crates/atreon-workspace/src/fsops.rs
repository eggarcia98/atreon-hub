//! Filesystem helpers for task-private files.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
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
