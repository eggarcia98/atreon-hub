//! What the simulator and the room browser keep on disk: Chrome's throwaway
//! profiles and the on/off settings.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::DeviceError;

const MAX_SETTINGS_BYTES: u64 = 4 * 1024;

/// The files of the two switches, in `<data_dir>/integrations`.
pub(crate) const SIMULATOR_SETTINGS: &str = "device-simulator.json";
pub(crate) const BROWSER_SETTINGS: &str = "room-browser.json";

fn failed(path: &Path) -> impl FnOnce(io::Error) -> DeviceError {
    |source| DeviceError::Io {
        path: path.to_owned(),
        source,
    }
}

/// Whether `dir` is there, refusing a link or a file in its place.
fn is_real_dir(dir: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "not a directory",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// `<data_dir>/device-simulator`.
pub(crate) fn simulator_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("device-simulator")
}

/// `<data_dir>/browsers`, with one profile per room in it.
pub(crate) fn browsers_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("browsers")
}

/// Removes the profile in `dir`, if it is there.
pub(crate) fn wipe(dir: &Path) -> Result<(), DeviceError> {
    // A process that is just ending may still write into it.
    let mut attempts = 0;
    loop {
        if !is_real_dir(dir).map_err(failed(dir))? {
            return Ok(());
        }
        match fs::remove_dir_all(dir) {
            Ok(()) => return Ok(()),
            Err(_) if attempts < 20 => {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => return Err(failed(dir)(e)),
        }
    }
}

/// Creates `dir` (0700) if it is missing, refusing a link in its place.
fn private_dir(dir: &Path) -> Result<(), DeviceError> {
    if is_real_dir(dir).map_err(failed(dir))? {
        return Ok(());
    }
    match DirBuilder::new().mode(0o700).create(dir) {
        // Created meanwhile by another caller.
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            is_real_dir(dir).map(drop).map_err(failed(dir))
        }
        result => result.map_err(failed(dir)),
    }
}

/// Leaves `dir` as an empty profile directory (0700).
pub(crate) fn prepare(dir: &Path) -> Result<(), DeviceError> {
    if let Some(parent) = dir.parent() {
        private_dir(parent)?;
    }
    wipe(dir)?;
    DirBuilder::new()
        .mode(0o700)
        .create(dir)
        .map_err(failed(dir))
}

#[derive(Serialize, Deserialize, Default)]
struct Settings {
    enabled: bool,
}

fn settings_path(data_dir: &Path, name: &str) -> PathBuf {
    data_dir.join("integrations").join(name)
}

/// Whether a switch is on; off when nothing was saved.
pub(crate) fn load_enabled(data_dir: &Path, name: &str) -> Result<bool, DeviceError> {
    let path = settings_path(data_dir, name);
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(&path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(failed(&path)(e)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_SETTINGS_BYTES)
        .read_to_end(&mut bytes)
        .map_err(failed(&path))?;
    let settings: Settings = serde_json::from_slice(&bytes).map_err(|e| failed(&path)(e.into()))?;
    Ok(settings.enabled)
}

/// Saves a switch (0600): a temporary file, flushed, then renamed.
pub(crate) fn save_enabled(data_dir: &Path, name: &str, enabled: bool) -> Result<(), DeviceError> {
    let path = settings_path(data_dir, name);
    let dir = data_dir.join("integrations");
    private_dir(&dir)?;
    let mut suffix = [0u8; 8];
    getrandom::fill(&mut suffix).map_err(|e| failed(&path)(io::Error::other(e)))?;
    let suffix: String = suffix.iter().map(|b| format!("{b:02x}")).collect();
    let tmp = dir.join(format!(".{name}.tmp-{suffix}"));
    let json = serde_json::to_vec(&Settings { enabled }).map_err(|e| failed(&path)(e.into()))?;
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(&json)?;
        file.sync_all()?;
        fs::rename(&tmp, &path)?;
        File::open(&dir)?.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(failed(&path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn keeps_private_files_and_refuses_links() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path();
        let name = SIMULATOR_SETTINGS;
        assert!(!load_enabled(data, name).unwrap());
        save_enabled(data, name, true).unwrap();
        assert!(load_enabled(data, name).unwrap());
        assert!(!load_enabled(data, BROWSER_SETTINGS).unwrap());
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&settings_path(data, name)), 0o600);

        let dir = simulator_dir(data);
        prepare(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);
        fs::write(dir.join("Cookies"), "x").unwrap();
        prepare(&dir).unwrap();
        assert!(!dir.join("Cookies").exists());
        wipe(&dir).unwrap();
        assert!(!dir.exists());

        let elsewhere = data.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("keep"), "x").unwrap();
        std::os::unix::fs::symlink(&elsewhere, &dir).unwrap();
        assert!(prepare(&dir).is_err());
        assert!(wipe(&dir).is_err());
        assert!(elsewhere.join("keep").exists());
    }

    #[test]
    fn creates_a_private_parent_and_refuses_a_linked_one() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = browsers_dir(tmp.path());
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        prepare(&parent.join("1")).unwrap();
        prepare(&parent.join("2")).unwrap();
        assert_eq!((mode(&parent), mode(&parent.join("1"))), (0o700, 0o700));
        wipe(&parent).unwrap();

        let elsewhere = tmp.path().join("elsewhere");
        fs::create_dir_all(elsewhere.join("1")).unwrap();
        fs::write(elsewhere.join("1/keep"), "x").unwrap();
        std::os::unix::fs::symlink(&elsewhere, &parent).unwrap();
        assert!(prepare(&parent.join("1")).is_err());
        assert!(wipe(&parent).is_err());
        assert!(elsewhere.join("1/keep").exists());
    }
}
