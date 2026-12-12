//! The update job record, `job.json`, written atomically (0600).

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// Exporting and building the target commit.
    Building,
    /// Built and staged; waiting until no session runs.
    Waiting,
    /// Taking the backup and swapping the files.
    Installing,
    /// Files swapped; the server is restarting on the new binary.
    Restarting,
    /// The server came back on the target commit.
    Succeeded,
    Failed,
    Cancelled,
}

impl JobState {
    /// Whether the job still holds the update slot.
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Building | Self::Waiting | Self::Installing | Self::Restarting
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    /// The client's idempotency key.
    pub id: String,
    pub repository: String,
    pub branch: String,
    /// The commit being installed.
    pub target: String,
    /// The commit that was running when the job started, if known.
    pub from: Option<String>,
    pub state: JobState,
    /// Stop running sessions instead of waiting for them.
    pub stop_sessions: bool,
    pub error: Option<String>,
    /// The backup taken before the swap.
    pub backup: Option<PathBuf>,
    /// RFC 3339.
    pub started_at: String,
    pub updated_at: String,
}

pub(crate) fn now() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

impl Job {
    pub fn new(
        id: String,
        repository: String,
        branch: String,
        target: String,
        from: Option<String>,
        stop_sessions: bool,
    ) -> Self {
        let at = now();
        Self {
            id,
            repository,
            branch,
            target,
            from,
            state: JobState::Building,
            stop_sessions,
            error: None,
            backup: None,
            started_at: at.clone(),
            updated_at: at,
        }
    }

    /// Moves to `state`, recording `error` for a failure.
    pub fn set(&mut self, state: JobState, error: Option<String>) {
        self.state = state;
        self.error = error;
        self.updated_at = now();
    }
}

/// Reads and writes `job.json`.
#[derive(Debug, Clone)]
pub struct JobStore {
    path: PathBuf,
}

impl JobStore {
    pub fn new(paths: &Paths) -> Self {
        Self {
            path: paths.job.clone(),
        }
    }

    /// The last job; `None` when there is none. A file that does not parse
    /// is an error and is never replaced silently.
    pub fn load(&self) -> io::Result<Option<Job>> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Writes `job` with a temporary file, flush and rename.
    pub fn save(&self, job: &Job) -> io::Result<()> {
        let dir = self.path.parent().unwrap_or(Path::new("/"));
        create_private_dir(dir)?;
        let tmp = dir.join(".job.json.tmp");
        let _ = fs::remove_file(&tmp);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(job).map_err(io::Error::other)?)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        fs::rename(&tmp, &self.path)
    }
}

/// Creates `dir` and its missing parents with mode 0700.
pub(crate) fn create_private_dir(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

/// Settles a job the previous server process left behind, given the
/// commit this process runs. Returns the job when it changed.
///
/// - `restarting`: succeeded when the running commit is the target,
///   failed otherwise (the new binary did not take over).
/// - `building`, `waiting` or `installing`: failed, interrupted by the
///   restart. Staged files are removed; installed and `.prev` files are
///   never touched.
pub fn reconcile(paths: &Paths, running: Option<&str>) -> io::Result<Option<Job>> {
    let store = JobStore::new(paths);
    let Some(mut job) = store.load()? else {
        return Ok(None);
    };
    match job.state {
        JobState::Restarting if running == Some(job.target.as_str()) => {
            job.set(JobState::Succeeded, None);
        }
        JobState::Restarting => {
            let running = running.unwrap_or("an unknown commit");
            job.set(
                JobState::Failed,
                Some(format!(
                    "the server restarted on {running} instead of {}",
                    job.target
                )),
            );
        }
        JobState::Building | JobState::Waiting | JobState::Installing => {
            crate::discard_staged(paths)?;
            job.set(
                JobState::Failed,
                Some("interrupted: the server stopped before the update finished".into()),
            );
        }
        JobState::Succeeded | JobState::Failed | JobState::Cancelled => return Ok(None),
    }
    store.save(&job)?;
    Ok(Some(job))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(state: JobState) -> Job {
        let mut j = Job::new(
            "k".into(),
            "atreon-hub".into(),
            "main".into(),
            "a".repeat(40),
            Some("b".repeat(40)),
            false,
        );
        j.state = state;
        j
    }

    #[test]
    fn save_load_round_trip_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(tmp.path(), "dev");
        let store = JobStore::new(&paths);
        assert_eq!(store.load().unwrap(), None);
        let j = job(JobState::Waiting);
        store.save(&j).unwrap();
        assert_eq!(store.load().unwrap(), Some(j));
        let mode = fs::metadata(&paths.job).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn reconcile_settles_unfinished_jobs() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(tmp.path(), "dev");
        let store = JobStore::new(&paths);
        let target = "a".repeat(40);

        store.save(&job(JobState::Restarting)).unwrap();
        let done = reconcile(&paths, Some(&target)).unwrap().unwrap();
        assert_eq!(done.state, JobState::Succeeded);
        assert_eq!(reconcile(&paths, Some(&target)).unwrap(), None);

        store.save(&job(JobState::Restarting)).unwrap();
        let failed = reconcile(&paths, Some(&"c".repeat(40))).unwrap().unwrap();
        assert_eq!(failed.state, JobState::Failed);

        fs::create_dir_all(paths.bin_new.parent().unwrap()).unwrap();
        fs::write(&paths.bin_new, b"staged").unwrap();
        fs::write(&paths.bin, b"installed").unwrap();
        store.save(&job(JobState::Waiting)).unwrap();
        let interrupted = reconcile(&paths, Some(&"b".repeat(40))).unwrap().unwrap();
        assert_eq!(interrupted.state, JobState::Failed);
        assert!(!paths.bin_new.exists());
        assert!(paths.bin.exists());
    }
}
