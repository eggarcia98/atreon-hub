//! Small filesystem helpers shared by config and root validation.

use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

use crate::InstanceError;

/// Effective user ID of the current process.
pub(crate) fn current_uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// Returns `path` unchanged if it is absolute and contains no `.` or `..`
/// components; otherwise an error. This is purely lexical.
pub(crate) fn require_normalized_absolute(path: &Path) -> Result<PathBuf, InstanceError> {
    if !path.is_absolute() {
        return Err(InstanceError::NotNormalizedAbsolute(path.to_owned()));
    }
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::RootDir | Component::Normal(_) => out.push(component),
            Component::CurDir | Component::ParentDir | Component::Prefix(_) => {
                return Err(InstanceError::NotNormalizedAbsolute(path.to_owned()));
            }
        }
    }
    Ok(out)
}

/// Fails if any existing component of `path` (including `path` itself) is a
/// symlink. Components after the first missing one are not checked because
/// they cannot exist yet.
pub(crate) fn reject_symlink_components(path: &Path) -> Result<(), InstanceError> {
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(InstanceError::SymlinkComponent(current));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(InstanceError::io(current, e)),
        }
    }
    Ok(())
}

/// Metadata without following symlinks; `None` if the path does not exist.
pub(crate) fn lstat(path: &Path) -> Result<Option<Metadata>, InstanceError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(InstanceError::io(path, e)),
    }
}

/// Requires that `meta` is owned by the current user and grants nothing to
/// group or others.
pub(crate) fn require_private(path: &Path, meta: &Metadata) -> Result<(), InstanceError> {
    let uid = current_uid();
    if meta.uid() != uid {
        return Err(InstanceError::WrongOwner {
            path: path.to_owned(),
            expected: uid,
            found: meta.uid(),
        });
    }
    let mode = meta.mode() & 0o7777;
    if mode & 0o077 != 0 {
        return Err(InstanceError::PermissionsTooOpen {
            path: path.to_owned(),
            mode,
        });
    }
    Ok(())
}

/// Creates `path` and any missing parents with mode 0700.
pub(crate) fn create_private_dir_all(path: &Path) -> Result<(), InstanceError> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|e| InstanceError::io(path, e))
}

/// Creates a new private file (mode 0600) with `contents`, failing if it
/// already exists, and flushes it to disk.
pub(crate) fn write_new_private_file(path: &Path, contents: &[u8]) -> Result<(), InstanceError> {
    let mut file: File = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| InstanceError::io(path, e))?;
    file.write_all(contents)
        .and_then(|()| file.sync_all())
        .map_err(|e| InstanceError::io(path, e))
}
