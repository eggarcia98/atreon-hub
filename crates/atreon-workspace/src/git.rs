//! Thin wrapper around the system `git` binary.
//!
//! Commands always use an absolute executable path, explicit argument
//! vectors and a controlled environment. Machine-readable output
//! (`--porcelain`, `-z`) is parsed instead of human messages.

use std::env;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Minimum supported Git version (for `worktree list --porcelain -z`).
pub const MIN_GIT_VERSION: (u32, u32) = (2, 36);

/// Environment variables passed through to Git. Everything else is cleared.
const PASSTHROUGH_ENV: &[&str] = &["HOME", "PATH", "USER", "LOGNAME", "SSH_AUTH_SOCK"];

/// Errors from running Git.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("git executable not found in PATH")]
    NotFound,
    #[error("could not run {program}: {source}")]
    Spawn {
        program: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("git {args} failed ({status}): {stderr}")]
    Failed {
        args: String,
        status: String,
        stderr: String,
    },
    #[error("git {found} is too old; version {}.{} or newer is required", MIN_GIT_VERSION.0, MIN_GIT_VERSION.1)]
    TooOld { found: String },
    #[error("unexpected git output: {0}")]
    Parse(String),
}

/// One entry of `git worktree list --porcelain -z`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorktreeEntry {
    pub path: PathBuf,
    pub head: Option<String>,
    /// Full ref name, for example `refs/heads/ai/room-1`.
    pub branch: Option<String>,
    pub detached: bool,
    pub locked: bool,
    /// The reason given to `git worktree lock --reason`, if any.
    pub lock_reason: Option<String>,
    pub prunable: bool,
    pub bare: bool,
}

/// Resolved Git executable.
#[derive(Debug, Clone)]
pub struct Git {
    program: PathBuf,
    version: String,
}

impl Git {
    /// Finds `git` in `PATH`, resolves it to an absolute path once, and
    /// checks its version.
    pub fn discover() -> Result<Self, GitError> {
        let path = env::var_os("PATH").ok_or(GitError::NotFound)?;
        let program = env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join("git"))
            .find(|candidate| candidate.is_file())
            .ok_or(GitError::NotFound)?;
        Self::at(program)
    }

    /// Uses a specific Git executable.
    pub fn at(program: PathBuf) -> Result<Self, GitError> {
        let mut git = Self {
            program,
            version: String::new(),
        };
        let out = git.output(None, &["--version"])?;
        let text = String::from_utf8_lossy(&out).trim().to_owned();
        let version = text
            .strip_prefix("git version ")
            .ok_or_else(|| GitError::Parse(text.clone()))?
            .to_owned();
        let mut parts = version.split(|c: char| !c.is_ascii_digit());
        let major: u32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let minor: u32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        if (major, minor) < MIN_GIT_VERSION {
            return Err(GitError::TooOld { found: version });
        }
        git.version = version;
        Ok(git)
    }

    /// Absolute path of the executable.
    pub fn program(&self) -> &Path {
        &self.program
    }

    /// Version string, for example `2.43.0`.
    pub fn version(&self) -> &str {
        &self.version
    }

    fn command(&self, dir: Option<&Path>) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.env_clear();
        for key in PASSTHROUGH_ENV {
            if let Some(value) = env::var_os(key) {
                cmd.env(key, value);
            }
        }
        cmd.env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null());
        if let Some(dir) = dir {
            cmd.arg("-C").arg(dir);
        }
        cmd
    }

    fn run<S: AsRef<OsStr>>(&self, dir: Option<&Path>, args: &[S]) -> Result<Output, GitError> {
        let mut cmd = self.command(dir);
        cmd.args(args);
        cmd.output().map_err(|source| GitError::Spawn {
            program: self.program.clone(),
            source,
        })
    }

    fn describe<S: AsRef<OsStr>>(args: &[S]) -> String {
        args.iter()
            .map(|a| a.as_ref().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Runs Git and returns stdout; a non-zero exit is an error.
    pub fn output<S: AsRef<OsStr>>(
        &self,
        dir: Option<&Path>,
        args: &[S],
    ) -> Result<Vec<u8>, GitError> {
        let out = self.run(dir, args)?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(GitError::Failed {
                args: Self::describe(args),
                status: out.status.to_string(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            })
        }
    }

    /// Runs Git where exit status 1 means "no" and 0 means "yes"; anything
    /// else is an error.
    pub fn check<S: AsRef<OsStr>>(&self, dir: Option<&Path>, args: &[S]) -> Result<bool, GitError> {
        let out = self.run(dir, args)?;
        match out.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(GitError::Failed {
                args: Self::describe(args),
                status: out.status.to_string(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            }),
        }
    }

    /// Runs Git and returns trimmed UTF-8 stdout.
    pub fn text<S: AsRef<OsStr>>(
        &self,
        dir: Option<&Path>,
        args: &[S],
    ) -> Result<String, GitError> {
        let out = self.output(dir, args)?;
        String::from_utf8(out)
            .map(|s| s.trim_end_matches('\n').to_owned())
            .map_err(|e| GitError::Parse(e.to_string()))
    }

    // ----- typed helpers ----------------------------------------------------

    /// `git clone -- <url> <dest>`.
    pub fn clone_repo(&self, url: &str, dest: &Path) -> Result<(), GitError> {
        let args: [&OsStr; 5] = [
            "clone".as_ref(),
            "--quiet".as_ref(),
            "--".as_ref(),
            url.as_ref(),
            dest.as_os_str(),
        ];
        self.output(None, &args).map(drop)
    }

    /// Resolves `rev` to a full commit ID, or `None` if it does not exist.
    pub fn resolve_commit(&self, repo: &Path, rev: &str) -> Result<Option<String>, GitError> {
        let spec = format!("{rev}^{{commit}}");
        let out = self.run(
            Some(repo),
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &spec,
            ],
        )?;
        match out.status.code() {
            Some(0) => Ok(Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())),
            Some(1) => Ok(None),
            _ => Err(GitError::Failed {
                args: format!("rev-parse --verify {spec}"),
                status: out.status.to_string(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            }),
        }
    }

    /// The remote's default branch as recorded at clone time
    /// (`refs/remotes/origin/HEAD`), for example `origin/main`; `None` when
    /// the clone has no such reference.
    pub fn default_branch(&self, repo: &Path) -> Result<Option<String>, GitError> {
        let args = [
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ];
        let out = self.run(Some(repo), &args)?;
        match out.status.code() {
            Some(0) => {
                let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                Ok((!name.is_empty()).then_some(name))
            }
            Some(1) | Some(128) => Ok(None),
            _ => Err(GitError::Failed {
                args: Self::describe(&args),
                status: out.status.to_string(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            }),
        }
    }

    /// Whether `name` is a valid branch name (`git check-ref-format
    /// --branch`).
    pub fn valid_branch_name(&self, name: &str) -> Result<bool, GitError> {
        if name.starts_with('-') {
            return Ok(false);
        }
        Ok(self
            .run(None, &["check-ref-format", "--branch", name])?
            .status
            .success())
    }

    /// Whether `refs/heads/<branch>` exists.
    pub fn branch_exists(&self, repo: &Path, branch: &str) -> Result<bool, GitError> {
        let full = format!("refs/heads/{branch}");
        self.check(Some(repo), &["show-ref", "--verify", "--quiet", &full])
    }

    /// Parsed `git worktree list --porcelain -z`.
    pub fn worktrees(&self, repo: &Path) -> Result<Vec<WorktreeEntry>, GitError> {
        let out = self.output(Some(repo), &["worktree", "list", "--porcelain", "-z"])?;
        Ok(parse_worktree_list(&out))
    }

    /// Absolute Git directory of a worktree or repository.
    pub fn git_dir(&self, dir: &Path) -> Result<PathBuf, GitError> {
        self.text(Some(dir), &["rev-parse", "--absolute-git-dir"])
            .map(PathBuf::from)
    }

    /// NUL-separated output split into non-empty entries.
    pub fn nul_list<S: AsRef<OsStr>>(
        &self,
        dir: &Path,
        args: &[S],
    ) -> Result<Vec<OsString>, GitError> {
        let out = self.output(Some(dir), args)?;
        Ok(out
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| OsStr::from_bytes(s).to_owned())
            .collect())
    }
}

/// Parses `git worktree list --porcelain -z`: attributes are NUL-terminated
/// and records end with an empty attribute.
pub(crate) fn parse_worktree_list(bytes: &[u8]) -> Vec<WorktreeEntry> {
    let mut entries = Vec::new();
    let mut current: Option<WorktreeEntry> = None;
    for field in bytes.split(|b| *b == 0) {
        if field.is_empty() {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            continue;
        }
        let (key, value) = match field.iter().position(|b| *b == b' ') {
            Some(i) => (&field[..i], Some(&field[i + 1..])),
            None => (field, None),
        };
        if key == b"worktree" {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            current = Some(WorktreeEntry {
                path: PathBuf::from(OsStr::from_bytes(value.unwrap_or_default())),
                ..WorktreeEntry::default()
            });
            continue;
        }
        let Some(entry) = current.as_mut() else {
            continue;
        };
        let text = || value.map(|v| String::from_utf8_lossy(v).into_owned());
        match key {
            b"HEAD" => entry.head = text(),
            b"branch" => entry.branch = text(),
            b"detached" => entry.detached = true,
            b"locked" => {
                entry.locked = true;
                entry.lock_reason = text().filter(|r| !r.trim().is_empty());
            }
            b"prunable" => entry.prunable = true,
            b"bare" => entry.bare = true,
            _ => {}
        }
    }
    if let Some(entry) = current {
        entries.push(entry);
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_worktree_list() {
        let raw = b"worktree /r/base\0HEAD aaa\0branch refs/heads/main\0\0\
worktree /r/rooms/room-1/frontend\0HEAD bbb\0branch refs/heads/ai/room-1\0locked reason here\0\0\
worktree /r/other\0HEAD ccc\0detached\0prunable gitdir file points to non-existent location\0\0";
        let entries = parse_worktree_list(raw);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].path, PathBuf::from("/r/base"));
        assert_eq!(entries[0].branch.as_deref(), Some("refs/heads/main"));
        assert!(!entries[0].locked);
        assert_eq!(entries[1].branch.as_deref(), Some("refs/heads/ai/room-1"));
        assert!(entries[1].locked);
        assert_eq!(entries[1].lock_reason.as_deref(), Some("reason here"));
        assert!(entries[2].detached && entries[2].prunable);
        assert_eq!(entries[2].head.as_deref(), Some("ccc"));
        assert!(parse_worktree_list(b"").is_empty());
    }

    #[test]
    fn discovers_system_git() {
        let git = Git::discover().unwrap();
        assert!(git.program().is_absolute());
        assert!(!git.version().is_empty());
    }
}
