//! Owner-only, atomic file writes and bounded, non-following reads.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::FilesError;

/// Writes `contents` to a new temporary file (mode 0600) next to `path` and
/// flushes it. The caller renames or links it into place.
fn write_temp(path: &Path, contents: &[u8]) -> Result<PathBuf, FilesError> {
    let dir = path
        .parent()
        .ok_or_else(|| FilesError::io(path, no_parent()))?;
    let name = path
        .file_name()
        .ok_or_else(|| FilesError::io(path, no_parent()))?;
    let mut suffix = [0u8; 8];
    getrandom::fill(&mut suffix).map_err(|e| FilesError::io(path, io::Error::other(e)))?;
    let suffix: String = suffix.iter().map(|b| format!("{b:02x}")).collect();
    let tmp = dir.join(format!(".{}.tmp-{suffix}", name.to_string_lossy()));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(contents)?;
        file.sync_all()
    })();
    match result {
        Ok(()) => Ok(tmp),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(FilesError::io(path, e))
        }
    }
}

fn no_parent() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "path has no parent directory")
}

fn sync_dir(path: &Path) -> io::Result<()> {
    match path.parent() {
        Some(dir) => File::open(dir)?.sync_all(),
        None => Ok(()),
    }
}

/// Replaces `path` atomically with `contents` (mode 0600): temporary file,
/// flush, rename over the target, flush the directory.
pub(crate) fn write_atomic(path: &Path, contents: &[u8]) -> Result<(), FilesError> {
    let tmp = write_temp(path, contents)?;
    let result = fs::rename(&tmp, path).and_then(|()| sync_dir(path));
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(FilesError::io(path, e));
    }
    Ok(())
}

/// Creates `path` with `contents` (mode 0600) atomically, failing if
/// anything already exists there. Linking the flushed temporary file into
/// place never replaces an existing entry.
pub(crate) fn create_atomic(path: &Path, contents: &[u8]) -> Result<(), FilesError> {
    let tmp = write_temp(path, contents)?;
    let result = fs::hard_link(&tmp, path);
    let _ = fs::remove_file(&tmp);
    match result {
        Ok(()) => sync_dir(path).map_err(|e| FilesError::io(path, e)),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            Err(FilesError::Exists(path.to_owned()))
        }
        Err(e) => Err(FilesError::io(path, e)),
    }
}

/// An exclusive lock on the file `path`, created if missing (mode 0600) and
/// released when the returned file is dropped.
pub(crate) fn lock(path: &Path) -> Result<File, FilesError> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        // Never reached through a link.
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)
        .map_err(|e| FilesError::io(path, e))?;
    file.lock().map_err(|e| FilesError::io(path, e))?;
    Ok(file)
}

/// Outcome of [`read_bounded`].
pub(crate) enum ReadOutcome {
    Text(String),
    /// Not a regular file (for example a symlink); never followed.
    NotRegular,
    TooLarge,
    NotUtf8,
}

/// Reads a regular file of at most `limit` bytes without following a final
/// symlink. `Ok(None)` if it does not exist.
pub(crate) fn read_bounded(path: &Path, limit: u64) -> Result<Option<ReadOutcome>, FilesError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(FilesError::io(path, e)),
    };
    if !meta.file_type().is_file() {
        return Ok(Some(ReadOutcome::NotRegular));
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path);
    let file = match file {
        Ok(f) => f,
        // Replaced by a symlink between the check and the open.
        Err(e) if e.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) => {
            return Ok(Some(ReadOutcome::NotRegular));
        }
        Err(e) => return Err(FilesError::io(path, e)),
    };
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| FilesError::io(path, e))?;
    if bytes.len() as u64 > limit {
        return Ok(Some(ReadOutcome::TooLarge));
    }
    Ok(Some(match String::from_utf8(bytes) {
        Ok(text) => ReadOutcome::Text(text),
        Err(_) => ReadOutcome::NotUtf8,
    }))
}

/// Whether `path` exists, without following a final link.
pub(crate) fn exists_no_follow(path: &Path) -> Result<bool, FilesError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(FilesError::io(path, e)),
    }
}
