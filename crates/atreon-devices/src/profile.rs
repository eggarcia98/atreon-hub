//! What the simulator keeps on disk: Chrome's throwaway profile and the
//! on/off setting.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::DeviceError;

const MAX_SETTINGS_BYTES: u64 = 4 * 1024;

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
pub(crate) fn profile_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("device-simulator")
}

/// Removes the profile, if it is there.
pub(crate) fn wipe(data_dir: &Path) -> Result<(), DeviceError> {
    let dir = profile_dir(data_dir);
    // A process that is just ending may still write into it.
    let mut attempts = 0;
    loop {
        if !is_real_dir(&dir).map_err(failed(&dir))? {
            return Ok(());
        }
        match fs::remove_dir_all(&dir) {
            Ok(()) => return Ok(()),
            Err(_) if attempts < 20 => {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => return Err(failed(&dir)(e)),
        }
    }
}

/// An empty profile directory (0700).
pub(crate) fn prepare(data_dir: &Path) -> Result<PathBuf, DeviceError> {
    wipe(data_dir)?;
    let dir = profile_dir(data_dir);
    DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(failed(&dir))?;
    Ok(dir)
}

#[derive(Serialize, Deserialize, Default)]
struct Settings {
    enabled: bool,
}

fn settings_path(data_dir: &Path) -> PathBuf {
    data_dir.join("integrations").join("device-simulator.json")
}

/// Whether the simulator is on; off when nothing was saved.
pub(crate) fn load_enabled(data_dir: &Path) -> Result<bool, DeviceError> {
    let path = settings_path(data_dir);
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

/// Saves the setting (0600): a temporary file, flushed, then renamed.
pub(crate) fn save_enabled(data_dir: &Path, enabled: bool) -> Result<(), DeviceError> {
    let path = settings_path(data_dir);
    let dir = data_dir.join("integrations");
    if !is_real_dir(&dir).map_err(failed(&dir))? {
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(failed(&dir))?;
    }
    let mut suffix = [0u8; 8];
    getrandom::fill(&mut suffix).map_err(|e| failed(&path)(io::Error::other(e)))?;
    let suffix: String = suffix.iter().map(|b| format!("{b:02x}")).collect();
    let tmp = dir.join(format!(".device-simulator.json.tmp-{suffix}"));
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
        assert!(!load_enabled(data).unwrap());
        save_enabled(data, true).unwrap();
        assert!(load_enabled(data).unwrap());
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&settings_path(data)), 0o600);

        let dir = prepare(data).unwrap();
        assert_eq!(mode(&dir), 0o700);
        fs::write(dir.join("Cookies"), "x").unwrap();
        assert!(!prepare(data).unwrap().join("Cookies").exists());
        wipe(data).unwrap();
        assert!(!dir.exists());

        let elsewhere = data.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("keep"), "x").unwrap();
        std::os::unix::fs::symlink(&elsewhere, &dir).unwrap();
        assert!(prepare(data).is_err());
        assert!(wipe(data).is_err());
        assert!(elsewhere.join("keep").exists());
    }
}
