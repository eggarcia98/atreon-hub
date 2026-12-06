//! Owner-only files: atomic replace, bounded reads, private directories.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

use crate::AzureError;

/// Creates `dir` (mode 0700) if it is missing.
pub(crate) fn private_dir(dir: &Path) -> Result<(), AzureError> {
    match DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(dir).map_err(|e| AzureError::io(dir, e))?;
            if meta.is_dir() {
                Ok(())
            } else {
                Err(AzureError::io(
                    dir,
                    io::Error::new(io::ErrorKind::AlreadyExists, "not a directory"),
                ))
            }
        }
        Err(e) => Err(AzureError::io(dir, e)),
    }
}

/// Replaces `path` with `contents` (mode 0600): a temporary file next to it,
/// flushed, then renamed over the target.
pub(crate) fn write_atomic(path: &Path, contents: &[u8]) -> Result<(), AzureError> {
    let dir = path.parent().ok_or_else(|| {
        AzureError::io(
            path,
            io::Error::new(io::ErrorKind::InvalidInput, "no parent"),
        )
    })?;
    let mut suffix = [0u8; 8];
    getrandom::fill(&mut suffix).map_err(|e| AzureError::io(path, io::Error::other(e)))?;
    let suffix: String = suffix.iter().map(|b| format!("{b:02x}")).collect();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = dir.join(format!(".{name}.tmp-{suffix}"));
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
        return Err(AzureError::io(path, e));
    }
    Ok(())
}

/// Reads a regular file of at most `limit` bytes without following a
/// symlink; `None` if it does not exist.
pub(crate) fn read_small(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, AzureError> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(AzureError::io(path, e)),
    };
    let meta = file.metadata().map_err(|e| AzureError::io(path, e))?;
    if !meta.is_file() || meta.len() > limit {
        return Err(AzureError::io(
            path,
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("not a regular file of at most {limit} bytes"),
            ),
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| AzureError::io(path, e))?;
    Ok(Some(bytes))
}

/// Removes `path`; a missing file is fine.
pub(crate) fn remove(path: &Path) -> Result<(), AzureError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(AzureError::io(path, e)),
    }
}
