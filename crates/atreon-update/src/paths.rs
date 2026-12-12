//! Where an installed instance keeps its binary, web UI and update files.

use std::path::{Path, PathBuf};

/// Every path the update uses. The binary and web UI paths match
/// `atreon install`; the rest live in the instance's state folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub bin: PathBuf,
    pub bin_new: PathBuf,
    pub bin_prev: PathBuf,
    pub web: PathBuf,
    pub web_new: PathBuf,
    pub web_prev: PathBuf,
    /// `~/.local/state/atreon/<instance>/update`.
    pub dir: PathBuf,
    /// The exported source, recreated for every build.
    pub src: PathBuf,
    /// Cargo's target directory, kept between builds so they are
    /// incremental.
    pub target: PathBuf,
    /// Output of the last job.
    pub log: PathBuf,
    /// The last job.
    pub job: PathBuf,
    /// `~/.local/state/atreon/<instance>/backups`, shared with
    /// `atreon backup`.
    pub backups: PathBuf,
}

impl Paths {
    pub fn new(home: &Path, instance: &str) -> Self {
        let bin = home.join(".local/bin");
        let share = home.join(".local/share");
        let state = home.join(".local/state/atreon").join(instance);
        let dir = state.join("update");
        Self {
            bin: bin.join("atreon"),
            bin_new: bin.join("atreon.new"),
            bin_prev: bin.join("atreon.prev"),
            web: share.join("atreon-web"),
            web_new: share.join("atreon-web.new"),
            web_prev: share.join("atreon-web.prev"),
            src: dir.join("src"),
            target: dir.join("target"),
            log: dir.join("update.log"),
            job: dir.join("job.json"),
            backups: state.join("backups"),
            dir,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_install_layout() {
        let p = Paths::new(Path::new("/home/a"), "prod");
        assert_eq!(p.bin, Path::new("/home/a/.local/bin/atreon"));
        assert_eq!(p.bin_prev, Path::new("/home/a/.local/bin/atreon.prev"));
        assert_eq!(p.web, Path::new("/home/a/.local/share/atreon-web"));
        assert_eq!(
            p.web_prev,
            Path::new("/home/a/.local/share/atreon-web.prev")
        );
        assert_eq!(
            p.job,
            Path::new("/home/a/.local/state/atreon/prod/update/job.json")
        );
        assert_eq!(
            p.backups,
            Path::new("/home/a/.local/state/atreon/prod/backups")
        );
    }
}
