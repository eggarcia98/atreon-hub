//! Swapping staged files in, and back out.

use std::fs;
use std::io;
use std::path::Path;

use crate::Paths;

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("nothing to install: {0} is missing")]
    NotStaged(String),
    #[error("no previous version to roll back to: {0} is missing")]
    NoPrevious(String),
    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: io::Error,
    },
}

fn is_file(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file())
}

fn is_dir(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_dir())
}

fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

fn rename(from: &Path, to: &Path) -> Result<(), InstallError> {
    fs::rename(from, to).map_err(|source| InstallError::Io {
        context: format!("rename {} to {}", from.display(), to.display()),
        source,
    })
}

/// Removes a directory that must be a real directory, not a symlink.
fn remove_dir(dir: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_dir() => fs::remove_dir_all(dir),
        Ok(_) => Err(io::Error::other(format!(
            "{} is not a directory; remove it by hand",
            dir.display()
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Removes `atreon.new` and `atreon-web.new`, if present.
pub fn discard_staged(paths: &Paths) -> io::Result<()> {
    match fs::symlink_metadata(&paths.bin_new) {
        Ok(meta) if meta.file_type().is_file() || meta.file_type().is_symlink() => {
            fs::remove_file(&paths.bin_new)?
        }
        Ok(_) => {
            return Err(io::Error::other(format!(
                "{} is not a file; remove it by hand",
                paths.bin_new.display()
            )));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    remove_dir(&paths.web_new)
}

/// Puts the staged binary and web UI in place. The replaced ones become
/// `atreon.prev` and `atreon-web.prev` (an older `.prev` is replaced). A
/// failed rename puts back what was moved.
pub fn install(paths: &Paths) -> Result<(), InstallError> {
    if !is_file(&paths.bin_new) {
        return Err(InstallError::NotStaged(paths.bin_new.display().to_string()));
    }
    if !is_dir(&paths.web_new) {
        return Err(InstallError::NotStaged(paths.web_new.display().to_string()));
    }
    if exists(&paths.web_prev) {
        remove_dir(&paths.web_prev).map_err(|source| InstallError::Io {
            context: format!("remove {}", paths.web_prev.display()),
            source,
        })?;
    }
    swap(
        (&paths.bin, &paths.bin_new, &paths.bin_prev),
        (&paths.web, &paths.web_new, &paths.web_prev),
    )
}

/// Puts `atreon.prev` and `atreon-web.prev` back. The version they replace
/// is kept as the staged files, so nothing is deleted.
pub fn rollback(paths: &Paths) -> Result<(), InstallError> {
    if !is_file(&paths.bin_prev) {
        return Err(InstallError::NoPrevious(
            paths.bin_prev.display().to_string(),
        ));
    }
    if !is_dir(&paths.web_prev) {
        return Err(InstallError::NoPrevious(
            paths.web_prev.display().to_string(),
        ));
    }
    discard_staged(paths).map_err(|source| InstallError::Io {
        context: "remove staged files".into(),
        source,
    })?;
    swap(
        (&paths.bin, &paths.bin_prev, &paths.bin_new),
        (&paths.web, &paths.web_prev, &paths.web_new),
    )
}

/// For each `(live, incoming, outgoing)`: live → outgoing, incoming → live.
/// Undoes the earlier renames when one fails.
fn swap(bin: (&Path, &Path, &Path), web: (&Path, &Path, &Path)) -> Result<(), InstallError> {
    let mut done: Vec<(&Path, &Path)> = Vec::new();
    let steps = [
        (bin.0, bin.2),
        (bin.1, bin.0),
        (web.0, web.2),
        (web.1, web.0),
    ];
    for (from, to) in steps {
        // A missing live web UI (first install from an API-only server) is
        // not an error: there is just nothing to keep.
        if from == web.0 && !exists(from) {
            continue;
        }
        if let Err(e) = rename(from, to) {
            for (f, t) in done.into_iter().rev() {
                let _ = fs::rename(t, f);
            }
            return Err(e);
        }
        done.push((from, to));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Paths) {
        let tmp = tempfile::tempdir().unwrap();
        let p = Paths::new(tmp.path(), "dev");
        fs::create_dir_all(p.bin.parent().unwrap()).unwrap();
        fs::write(&p.bin, "old").unwrap();
        fs::create_dir_all(&p.web).unwrap();
        fs::write(p.web.join("index.html"), "old").unwrap();
        fs::write(&p.bin_new, "new").unwrap();
        fs::create_dir_all(&p.web_new).unwrap();
        fs::write(p.web_new.join("index.html"), "new").unwrap();
        (tmp, p)
    }

    fn read(p: &Path) -> String {
        fs::read_to_string(p).unwrap()
    }

    #[test]
    fn install_then_rollback_keeps_both_versions() {
        let (_tmp, p) = setup();
        install(&p).unwrap();
        assert_eq!(read(&p.bin), "new");
        assert_eq!(read(&p.bin_prev), "old");
        assert_eq!(read(&p.web.join("index.html")), "new");
        assert_eq!(read(&p.web_prev.join("index.html")), "old");
        assert!(!exists(&p.bin_new) && !exists(&p.web_new));

        rollback(&p).unwrap();
        assert_eq!(read(&p.bin), "old");
        assert_eq!(read(&p.web.join("index.html")), "old");
        assert_eq!(read(&p.bin_new), "new");
        assert!(!exists(&p.bin_prev) && !exists(&p.web_prev));
    }

    #[test]
    fn install_refuses_without_staged_files() {
        let (_tmp, p) = setup();
        fs::remove_dir_all(&p.web_new).unwrap();
        assert!(matches!(install(&p), Err(InstallError::NotStaged(_))));
        assert_eq!(read(&p.bin), "old");
    }

    #[test]
    fn rollback_refuses_without_previous_version() {
        let (_tmp, p) = setup();
        assert!(matches!(rollback(&p), Err(InstallError::NoPrevious(_))));
        assert_eq!(read(&p.bin), "old");
        assert_eq!(read(&p.bin_new), "new");
    }

    #[test]
    fn a_failed_rename_restores_the_binary() {
        let (_tmp, p) = setup();
        // web_prev as a non-empty directory cannot be replaced by rename,
        // but install removes it first; a file in the way of web.0 → web.2
        // is refused by remove_dir.
        fs::write(&p.web_prev, "not a dir").unwrap();
        assert!(install(&p).is_err());
        assert_eq!(read(&p.bin), "old");
        assert_eq!(read(&p.bin_new), "new");
    }
}
