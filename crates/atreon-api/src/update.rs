//! Updating the instance from the web UI (developer channel): which build
//! runs, which commits `origin/<branch>` of the configured source
//! repository has that it lacks, and the job that builds and installs one.
//!
//! A job runs on its own thread: build and stage (see `atreon-update`),
//! wait until no session runs (or stop them when asked), back up the
//! database and config, swap the files, then ask the server to exit with
//! the restart code so systemd starts the new binary.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use atreon_core::RepoId;
use atreon_update::{Cancel, Job, JobState, JobStore, Paths, Toolchain};
use atreon_workspace::Git;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use crate::routes::blocking;
use crate::state::{StateInner, UpdateChannel};
use crate::{ApiError, AppState};

/// At most this many commits are listed; `ahead` still counts them all.
const MAX_COMMITS: usize = 50;
/// The most log text one request returns.
const LOG_CHUNK: u64 = 64 * 1024;
/// How often a waiting job looks at the sessions again.
const WAIT_POLL: Duration = Duration::from_secs(2);

#[derive(Serialize)]
pub(crate) struct UpdateStatusDto {
    version: String,
    commit: Option<String>,
    dirty: bool,
    /// `developer` or `unavailable`.
    channel: &'static str,
    /// Why updating is unavailable.
    reason: Option<String>,
    repository: Option<String>,
    branch: Option<String>,
    /// The current or last job.
    job: Option<Job>,
    /// A previous version is kept, so Roll back is possible.
    can_roll_back: bool,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct CommitDto {
    commit: String,
    subject: String,
    author: String,
    /// Committer date, RFC 3339.
    date: String,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct CheckDto {
    /// The commit `origin/<branch>` points at after the fetch.
    target: String,
    up_to_date: bool,
    /// Commits in `target` that the running build lacks; `None` when the
    /// running commit is unknown or not in the repository.
    ahead: Option<u32>,
    /// Newest first: those commits, or the latest ones on the branch when
    /// `ahead` is unknown.
    commits: Vec<CommitDto>,
    /// The running commit, when the repository has it.
    current: Option<CommitDto>,
}

#[derive(Deserialize)]
pub(crate) struct StartUpdate {
    /// Idempotency key: the same key returns the same job.
    key: String,
    /// The commit the operator saw in the check; refused if the branch
    /// moved since.
    target: String,
    /// Stop running sessions instead of waiting for them.
    #[serde(default)]
    stop_sessions: bool,
}

#[derive(Deserialize)]
pub(crate) struct RollBack {
    key: String,
    #[serde(default)]
    stop_sessions: bool,
}

#[derive(Deserialize)]
pub(crate) struct LogQuery {
    #[serde(default)]
    offset: u64,
}

#[derive(Serialize)]
pub(crate) struct LogDto {
    text: String,
    /// Where the next request starts.
    offset: u64,
}

/// What the developer channel needs, cloned out of the state.
#[derive(Clone)]
struct Source {
    repository: RepoId,
    branch: String,
    paths: Paths,
    config: PathBuf,
}

pub(crate) async fn status(State(state): State<AppState>) -> Json<UpdateStatusDto> {
    let i = &state.inner.instance;
    let (channel, reason, repository, branch, can_roll_back) = match &i.update {
        UpdateChannel::Developer {
            repository,
            branch,
            paths,
            ..
        } => (
            "developer",
            None,
            Some(repository.to_string()),
            Some(branch.clone()),
            paths.bin_prev.is_file() && paths.web_prev.is_dir(),
        ),
        UpdateChannel::Unavailable(why) => ("unavailable", Some(why.clone()), None, None, false),
    };
    Json(UpdateStatusDto {
        version: i.version.clone(),
        commit: i.commit.clone(),
        dirty: i.dirty,
        channel,
        reason,
        repository,
        branch,
        job: state.inner.updater.job().clone(),
        can_roll_back,
    })
}

/// Fetches the source repository (never touching its base checkout), then
/// compares `origin/<branch>` with the running commit.
pub(crate) async fn check(State(state): State<AppState>) -> Result<Json<CheckDto>, ApiError> {
    let source = developer_source(&state)?;
    let running = state.inner.instance.commit.clone();
    blocking(&state, move |inner| {
        let (git, path) = fetch(inner, &source.repository)?;
        compare(&git, &path, &source.branch, running.as_deref()).map(Json)
    })
    .await
}

/// Starts building and installing `target`.
pub(crate) async fn start(
    State(state): State<AppState>,
    Json(body): Json<StartUpdate>,
) -> Result<(StatusCode, Json<Job>), ApiError> {
    let source = developer_source(&state)?;
    check_key(&body.key)?;
    if !atreon_update::is_commit(&body.target) {
        return Err(ApiError::invalid("target must be a full commit ID"));
    }
    if let Some(existing) = same_or_busy(&state.inner, &body.key)? {
        return Ok((StatusCode::OK, Json(existing)));
    }
    let running = state.inner.instance.commit.clone();
    let inner = state.inner.clone();
    blocking(&state, move |s| {
        // The branch must still point where the operator saw it.
        let (git, path) = repository(s, &source.repository)?;
        let tip = branch_tip(&git, &path, &source.branch)?;
        if tip != body.target {
            return Err(ApiError::conflict(format!(
                "origin/{} moved to {tip}; check for updates again",
                source.branch
            )));
        }
        let job = Job::new(
            body.key,
            source.repository.to_string(),
            source.branch.clone(),
            body.target,
            running,
            body.stop_sessions,
        );
        begin(&inner, &source, job.clone())?;
        let cancel = Cancel::default();
        *inner
            .updater
            .cancel
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(cancel.clone());
        let thread_inner = inner.clone();
        std::thread::Builder::new()
            .name("atreon-update".into())
            .spawn(move || run_job(&thread_inner, &source, path, git, cancel))
            .map_err(|e| ApiError::internal(format!("could not start the update: {e}")))?;
        Ok((StatusCode::ACCEPTED, Json(job)))
    })
    .await
}

/// Lets a waiting (or still building) job stop the running sessions.
pub(crate) async fn stop_sessions(State(state): State<AppState>) -> Result<Json<Job>, ApiError> {
    let source = developer_source(&state)?;
    update_active(&state.inner, &source, |job| {
        if matches!(job.state, JobState::Building | JobState::Waiting) {
            job.stop_sessions = true;
            Ok(())
        } else {
            Err(ApiError::conflict(
                "the update is past waiting for sessions".into(),
            ))
        }
    })
    .map(Json)
}

/// Cancels a job that is building or waiting; installed files are untouched.
pub(crate) async fn cancel(State(state): State<AppState>) -> Result<Json<Job>, ApiError> {
    let source = developer_source(&state)?;
    let job = update_active(&state.inner, &source, |job| {
        if matches!(job.state, JobState::Building | JobState::Waiting) {
            Ok(())
        } else {
            Err(ApiError::conflict(
                "the update is already installing and cannot be cancelled".into(),
            ))
        }
    })?;
    if let Some(cancel) = state
        .inner
        .updater
        .cancel
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
    {
        cancel.cancel();
    }
    Ok(Json(job))
}

/// Puts the previous version back and restarts on it.
pub(crate) async fn roll_back(
    State(state): State<AppState>,
    Json(body): Json<RollBack>,
) -> Result<(StatusCode, Json<Job>), ApiError> {
    let source = developer_source(&state)?;
    check_key(&body.key)?;
    if let Some(existing) = same_or_busy(&state.inner, &body.key)? {
        return Ok((StatusCode::OK, Json(existing)));
    }
    let running = state.inner.instance.commit.clone();
    let inner = state.inner.clone();
    blocking(&state, move |s| {
        let paths = &source.paths;
        if !(paths.bin_prev.is_file() && paths.web_prev.is_dir()) {
            return Err(ApiError::conflict("no previous version is kept".into()));
        }
        let live = live_runs(s);
        if live > 0 && !body.stop_sessions {
            return Err(ApiError::conflict(format!(
                "{live} session(s) are running; stop them or choose to stop them"
            )));
        }
        let target = binary_commit(&paths.bin_prev).ok_or_else(|| {
            ApiError::conflict(format!(
                "{} does not report its commit; roll back with the command line",
                paths.bin_prev.display()
            ))
        })?;
        let mut job = Job::new(
            body.key,
            source.repository.to_string(),
            source.branch.clone(),
            target,
            running,
            body.stop_sessions,
        );
        job.set(JobState::Installing, None);
        begin(&inner, &source, job)?;
        let mut log = open_log(&source.paths, true)?;
        let _ = writeln!(log, "==> roll back to the previous version");
        stop_all(s, &mut log);
        let result = backup(s, &source, &mut log).and_then(|dir| {
            atreon_update::rollback(paths)
                .map(|()| dir)
                .map_err(|e| e.to_string())
        });
        let job = finish_install(&inner, &source, result, &mut log);
        Ok((StatusCode::ACCEPTED, Json(job)))
    })
    .await
}

/// The job log from `offset`, at most [`LOG_CHUNK`] bytes.
pub(crate) async fn log(
    State(state): State<AppState>,
    Query(q): Query<LogQuery>,
) -> Result<Json<LogDto>, ApiError> {
    let source = developer_source(&state)?;
    blocking(&state, move |_| {
        let mut file = match File::open(&source.paths.log) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Json(LogDto {
                    text: String::new(),
                    offset: 0,
                }));
            }
            Err(e) => return Err(ApiError::internal(format!("could not read the log: {e}"))),
        };
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        // A new job truncated the log: start over.
        let from = if q.offset > len { 0 } else { q.offset };
        file.seek(SeekFrom::Start(from))
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let mut buf = Vec::new();
        file.take(LOG_CHUNK)
            .read_to_end(&mut buf)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        // Never split a UTF-8 character across two chunks.
        let mut end = buf.len();
        while end > 0 && std::str::from_utf8(&buf[..end]).is_err() && buf.len() - end < 4 {
            end -= 1;
        }
        if end == 0 {
            end = buf.len();
        }
        Ok(Json(LogDto {
            text: String::from_utf8_lossy(&buf[..end]).into_owned(),
            offset: from + end as u64,
        }))
    })
    .await
}

// ----- job -------------------------------------------------------------------

fn check_key(key: &str) -> Result<(), ApiError> {
    let ok = !key.is_empty()
        && key.len() <= 100
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok {
        Ok(())
    } else {
        Err(ApiError::invalid(
            "key must be 1-100 letters, digits, - or _",
        ))
    }
}

/// The job with this key, or a conflict while another job is active.
fn same_or_busy(inner: &StateInner, key: &str) -> Result<Option<Job>, ApiError> {
    match inner.updater.job().as_ref() {
        Some(job) if job.id == key => Ok(Some(job.clone())),
        Some(job) if job.state.is_active() => Err(ApiError::conflict(format!(
            "another update is {}",
            state_text(job.state)
        ))),
        _ => Ok(None),
    }
}

fn state_text(state: JobState) -> &'static str {
    match state {
        JobState::Building => "building",
        JobState::Waiting => "waiting for sessions to finish",
        JobState::Installing => "installing",
        JobState::Restarting => "restarting the server",
        JobState::Succeeded => "done",
        JobState::Failed => "failed",
        JobState::Cancelled => "cancelled",
    }
}

/// Records a new job (checking again that none is active) and truncates
/// the log.
fn begin(inner: &StateInner, source: &Source, job: Job) -> Result<(), ApiError> {
    let mut slot = inner.updater.job();
    if let Some(current) = slot.as_ref()
        && current.state.is_active()
    {
        return Err(ApiError::conflict(format!(
            "another update is {}",
            state_text(current.state)
        )));
    }
    JobStore::new(&source.paths)
        .save(&job)
        .map_err(|e| ApiError::internal(format!("could not record the update: {e}")))?;
    open_log(&source.paths, true)?;
    *slot = Some(job);
    Ok(())
}

/// Changes the active job with `f` and saves it.
fn update_active(
    inner: &StateInner,
    source: &Source,
    f: impl FnOnce(&mut Job) -> Result<(), ApiError>,
) -> Result<Job, ApiError> {
    let mut slot = inner.updater.job();
    let job = slot
        .as_mut()
        .filter(|j| j.state.is_active())
        .ok_or_else(|| ApiError::conflict("no update is running".into()))?;
    f(job)?;
    JobStore::new(&source.paths)
        .save(job)
        .map_err(|e| ApiError::internal(format!("could not record the update: {e}")))?;
    Ok(job.clone())
}

/// Moves the job to `state` and saves it; returns the job as saved.
fn transition(inner: &StateInner, source: &Source, state: JobState, error: Option<String>) -> Job {
    let mut slot = inner.updater.job();
    let job = slot.as_mut().expect("an update job is recorded");
    job.set(state, error);
    if let Err(e) = JobStore::new(&source.paths).save(job) {
        eprintln!("warning: could not record the update: {e}");
    }
    job.clone()
}

fn open_log(paths: &Paths, truncate: bool) -> Result<File, ApiError> {
    if let Some(dir) = paths.log.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|e| ApiError::internal(format!("could not create {}: {e}", dir.display())))?;
    }
    OpenOptions::new()
        .create(true)
        .append(!truncate)
        .write(true)
        .truncate(truncate)
        .mode(0o600)
        .open(&paths.log)
        .map_err(|e| ApiError::internal(format!("could not open the update log: {e}")))
}

/// The job thread: build, wait, install, restart.
fn run_job(inner: &Arc<StateInner>, source: &Source, repo: PathBuf, git: Git, cancel: Cancel) {
    let mut log = match open_log(&source.paths, false) {
        Ok(f) => f,
        Err(e) => {
            transition(inner, source, JobState::Failed, Some(e.message));
            return;
        }
    };
    let target = inner
        .updater
        .job()
        .as_ref()
        .map(|j| j.target.clone())
        .unwrap_or_default();
    let built = Toolchain::discover()
        .map(|tools| Toolchain {
            git: git.program().to_path_buf(),
            ..tools
        })
        .and_then(|tools| {
            atreon_update::build(&tools, &repo, &target, &source.paths, &mut log, &cancel)
        });
    match built {
        Ok(()) => {}
        Err(atreon_update::BuildError::Cancelled) => {
            let _ = writeln!(log, "Cancelled.");
            let _ = atreon_update::discard_staged(&source.paths);
            transition(inner, source, JobState::Cancelled, None);
            return;
        }
        Err(e) => {
            let _ = writeln!(log, "Build failed: {e}");
            let _ = atreon_update::discard_staged(&source.paths);
            transition(inner, source, JobState::Failed, Some(e.to_string()));
            return;
        }
    }

    transition(inner, source, JobState::Waiting, None);
    let mut last = usize::MAX;
    loop {
        if cancel.is_cancelled() {
            let _ = writeln!(log, "Cancelled.");
            let _ = atreon_update::discard_staged(&source.paths);
            transition(inner, source, JobState::Cancelled, None);
            return;
        }
        let stop = inner
            .updater
            .job()
            .as_ref()
            .is_some_and(|j| j.stop_sessions);
        if stop {
            stop_all(inner, &mut log);
        }
        let live = live_runs(inner);
        if live == 0 {
            break;
        }
        if live != last {
            let _ = writeln!(log, "Waiting for {live} running session(s) to finish.");
            last = live;
        }
        std::thread::sleep(WAIT_POLL);
    }

    // No cancel from here on: the files are about to change.
    transition(inner, source, JobState::Installing, None);
    let result = backup(inner, source, &mut log).and_then(|dir| {
        let _ = writeln!(log, "==> install {}", target);
        atreon_update::install(&source.paths)
            .map(|()| dir)
            .map_err(|e| e.to_string())
    });
    finish_install(inner, source, result, &mut log);
}

/// Records the backup, then either restarts or fails the job.
fn finish_install(
    inner: &StateInner,
    source: &Source,
    result: Result<PathBuf, String>,
    log: &mut File,
) -> Job {
    match result {
        Ok(dir) => {
            if let Some(job) = inner.updater.job().as_mut() {
                job.backup = Some(dir);
            }
            let _ = writeln!(log, "Restarting the server.");
            let job = transition(inner, source, JobState::Restarting, None);
            inner.updater.request_restart();
            job
        }
        Err(e) => {
            let _ = writeln!(log, "Install failed: {e}");
            transition(inner, source, JobState::Failed, Some(e))
        }
    }
}

/// Runs that have not ended.
fn live_runs(inner: &StateInner) -> usize {
    inner
        .supervisor
        .live_runs()
        .into_iter()
        .filter(|run| matches!(inner.supervisor.outcome(*run), Ok(None)))
        .count()
}

fn stop_all(inner: &StateInner, log: &mut File) {
    for run in inner.supervisor.live_runs() {
        if matches!(inner.supervisor.outcome(run), Ok(None)) {
            let _ = writeln!(log, "Stopping run {run}.");
            if let Err(e) = inner.supervisor.stop(run) {
                let _ = writeln!(log, "warning: could not stop run {run}: {e}");
            }
        }
    }
}

/// A consistent copy of the database and the config in a new backup folder.
fn backup(inner: &StateInner, source: &Source, log: &mut File) -> Result<PathBuf, String> {
    let t = time::OffsetDateTime::now_utc();
    let stamp = format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    );
    let dir = source.paths.backups.join(format!("{stamp}-update"));
    let _ = writeln!(log, "==> back up to {}", dir.display());
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&source.paths.backups)
        .map_err(|e| format!("could not create {}: {e}", source.paths.backups.display()))?;
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let db = inner.workspace().root().database_path();
    atreon_store::backup_database(&db, &dir.join("manager.db"))
        .map_err(|e| format!("database backup failed: {e}"))?;
    let copy = dir.join("config.toml");
    fs::copy(&source.config, &copy).map_err(|e| format!("could not copy the config: {e}"))?;
    fs::set_permissions(&copy, std::os::unix::fs::PermissionsExt::from_mode(0o600))
        .map_err(|e| format!("could not protect the config copy: {e}"))?;
    Ok(dir)
}

/// The commit an installed binary reports in `--version`, if any.
fn binary_commit(bin: &Path) -> Option<String> {
    let out = std::process::Command::new(bin)
        .arg("--version")
        .env_clear()
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.split(|c: char| !c.is_ascii_hexdigit())
        .find(|w| atreon_update::is_commit(w))
        .map(str::to_owned)
}

// ----- source repository -------------------------------------------------------

fn developer_source(state: &AppState) -> Result<Source, ApiError> {
    match &state.inner.instance.update {
        UpdateChannel::Developer {
            repository,
            branch,
            paths,
            config,
        } => Ok(Source {
            repository: repository.clone(),
            branch: branch.clone(),
            paths: (**paths).clone(),
            config: config.clone(),
        }),
        UpdateChannel::Unavailable(why) => Err(ApiError::new(
            StatusCode::CONFLICT,
            "update_unavailable",
            why.clone(),
        )),
    }
}

fn repository(inner: &StateInner, repo: &RepoId) -> Result<(Git, PathBuf), ApiError> {
    let ws = inner.workspace();
    Ok((ws.git().clone(), ws.repository_path(repo)))
}

/// Fetches `origin` (the base checkout itself is never changed).
fn fetch(inner: &StateInner, repo: &RepoId) -> Result<(Git, PathBuf), ApiError> {
    inner.workspace().fetch_repository(repo)?;
    repository(inner, repo)
}

fn branch_tip(git: &Git, repo: &Path, branch: &str) -> Result<String, ApiError> {
    if !git.valid_branch_name(branch).map_err(git_error)? {
        return Err(ApiError::invalid(format!(
            "update.branch {branch:?} is not a valid branch name"
        )));
    }
    git.text(
        Some(repo),
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/remotes/origin/{branch}^{{commit}}"),
        ],
    )
    .map_err(|_| {
        ApiError::conflict(format!(
            "the source repository has no branch origin/{branch}"
        ))
    })
}

fn git_error(e: atreon_workspace::GitError) -> ApiError {
    ApiError::internal(e.to_string())
}

/// Compares `origin/<branch>` in the clone at `repo` with `running`.
pub(crate) fn compare(
    git: &Git,
    repo: &std::path::Path,
    branch: &str,
    running: Option<&str>,
) -> Result<CheckDto, ApiError> {
    let target = branch_tip(git, repo, branch)?;
    let known = match running {
        Some(c) => git
            .check(Some(repo), &["cat-file", "-e", &format!("{c}^{{commit}}")])
            .unwrap_or(false)
            .then_some(c),
        None => None,
    };
    let range = match known {
        Some(c) => format!("{c}..{target}"),
        None => target.clone(),
    };
    let ahead = match known {
        Some(_) => Some(
            git.text(Some(repo), &["rev-list", "--count", &range])
                .map_err(git_error)?
                .parse::<u32>()
                .map_err(|e| ApiError::internal(format!("unexpected rev-list output: {e}")))?,
        ),
        None => None,
    };
    let commits = log_commits(git, repo, &[&format!("--max-count={MAX_COMMITS}"), &range])?;
    // The running commit itself, so the page can show where it stands.
    let current = match known {
        Some(c) => log_commits(git, repo, &["--max-count=1", c])?
            .into_iter()
            .next(),
        None => None,
    };
    Ok(CheckDto {
        up_to_date: running == Some(target.as_str()) || ahead == Some(0),
        target,
        ahead,
        commits,
        current,
    })
}

/// `git log` with `args` (a count and a revision), newest first.
fn log_commits(git: &Git, repo: &Path, args: &[&str]) -> Result<Vec<CommitDto>, ApiError> {
    let format = "--format=%H%x1f%s%x1f%an%x1f%cI%x1e";
    let mut argv = vec!["log", "--no-color", format];
    argv.extend_from_slice(args);
    argv.push("--");
    let log = git.text(Some(repo), &argv).map_err(git_error)?;
    Ok(log
        .split('\u{1e}')
        .filter_map(|record| {
            let mut f = record.trim_start_matches('\n').split('\u{1f}');
            Some(CommitDto {
                commit: f.next().filter(|c| !c.is_empty())?.to_owned(),
                subject: f.next()?.to_owned(),
                author: f.next()?.to_owned(),
                date: f.next()?.trim().to_owned(),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn run(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    #[test]
    fn lists_commits_the_running_build_lacks() {
        let tmp = tempfile::tempdir().unwrap();
        let origin = tmp.path().join("origin");
        std::fs::create_dir(&origin).unwrap();
        run(&origin, &["init", "--quiet", "-b", "main"]);
        run(
            &origin,
            &["commit", "--quiet", "--allow-empty", "-m", "first"],
        );
        let first = run(&origin, &["rev-parse", "HEAD"]);
        run(tmp.path(), &["clone", "--quiet", "origin", "clone"]);
        let clone = tmp.path().join("clone");
        run(
            &origin,
            &["commit", "--quiet", "--allow-empty", "-m", "second"],
        );
        run(
            &origin,
            &["commit", "--quiet", "--allow-empty", "-m", "third"],
        );
        let third = run(&origin, &["rev-parse", "HEAD"]);
        run(&clone, &["fetch", "--quiet", "origin"]);

        let git = Git::discover().unwrap();
        let check = compare(&git, &clone, "main", Some(&first)).unwrap();
        assert_eq!(check.target, third);
        assert_eq!(check.ahead, Some(2));
        assert!(!check.up_to_date);
        let subjects: Vec<_> = check.commits.iter().map(|c| c.subject.as_str()).collect();
        assert_eq!(subjects, ["third", "second"]);
        assert_eq!(check.current.as_ref().unwrap().subject, "first");

        let current = compare(&git, &clone, "main", Some(&third)).unwrap();
        assert!(current.up_to_date);
        assert_eq!(current.ahead, Some(0));
        assert!(current.commits.is_empty());

        let unknown = compare(&git, &clone, "main", Some(&"0".repeat(40))).unwrap();
        assert_eq!(unknown.ahead, None);
        assert_eq!(unknown.current, None);
        assert_eq!(unknown.commits.len(), 3);

        assert!(compare(&git, &clone, "missing", Some(&first)).is_err());
    }
}
