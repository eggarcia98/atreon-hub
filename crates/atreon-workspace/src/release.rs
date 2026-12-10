//! Release checks: decide whether a room worktree can be removed safely.
//! See "Rooms" in `docs/contributing/architecture.md`.

use std::fmt;
use std::path::{Path, PathBuf};

use atreon_core::{RepoId, RoomId};

use crate::fsops;
use crate::{Git, WorkspaceError, WorktreeEntry};

/// Maximum number of changed paths reported per worktree.
const MAX_REPORTED_CHANGES: usize = 10;

/// Files in a worktree's Git directory that mean an operation is unfinished.
const IN_PROGRESS_MARKERS: &[(&str, &str)] = &[
    ("MERGE_HEAD", "merge"),
    ("CHERRY_PICK_HEAD", "cherry-pick"),
    ("REVERT_HEAD", "revert"),
    ("BISECT_LOG", "bisect"),
    ("rebase-merge", "rebase"),
    ("rebase-apply", "rebase or am"),
];

/// A reason a worktree cannot be removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blocker {
    /// The path exists but is not a worktree this room created.
    UnexpectedPath,
    /// The room expects a worktree here, but Git does not list it.
    NotRegistered,
    /// Git lists the worktree but its directory is missing.
    Prunable,
    /// The worktree is locked with `git worktree lock`, with the reason
    /// given there, if any. Nothing removes a locked worktree; the
    /// operator unlocks it first.
    Locked {
        path: PathBuf,
        reason: Option<String>,
    },
    /// Tracked changes or untracked files (first entries of `git status`).
    Changes(Vec<String>),
    /// A merge, rebase, cherry-pick, revert or bisect is in progress.
    OperationInProgress(&'static str),
    /// HEAD is detached at a commit no local branch contains.
    DetachedUnreachable(String),
}

impl fmt::Display for Blocker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedPath => f.write_str("path exists but is not a worktree of this room"),
            Self::NotRegistered => f.write_str("Git does not list this worktree"),
            Self::Prunable => f.write_str("worktree directory is missing (Git marks it prunable)"),
            Self::Locked { path, reason } => {
                f.write_str("worktree is locked with git worktree lock")?;
                if let Some(reason) = reason {
                    // Text from the lock file: keep it on one short line.
                    let reason: String = reason
                        .chars()
                        .map(|c| if c.is_control() { ' ' } else { c })
                        .take(200)
                        .collect();
                    write!(f, " (reason: {})", reason.trim())?;
                }
                write!(
                    f,
                    ", so it is never removed; if it is no longer needed, run \
                     `git worktree unlock {}` and try again",
                    path.display()
                )
            }
            Self::Changes(entries) => {
                write!(
                    f,
                    "uncommitted changes or untracked files: {}",
                    entries.join(", ")
                )
            }
            Self::OperationInProgress(op) => write!(f, "a {op} is in progress"),
            Self::DetachedUnreachable(commit) => write!(
                f,
                "HEAD is detached at {commit}, which no local branch contains"
            ),
        }
    }
}

/// Result of checking one room worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeCheck {
    pub repo_id: RepoId,
    pub path: PathBuf,
    pub blockers: Vec<Blocker>,
    /// Ignored files and directories that removal will delete.
    pub ignored: Vec<PathBuf>,
}

/// Checks for every worktree a release would remove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleasePlan {
    pub room: RoomId,
    pub worktrees: Vec<WorktreeCheck>,
}

/// What deleting a room would do, and what blocks it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletePlan {
    pub room: RoomId,
    /// Worktrees that would be removed first, with their checks.
    pub release: ReleasePlan,
    /// The room's unfinished run, which must be stopped first.
    pub active_run: Option<atreon_core::RunId>,
    /// Entries in the room directory the hub did not create.
    pub unexpected: Vec<std::path::PathBuf>,
    /// The room is still being created.
    pub provisioning: bool,
}

impl DeletePlan {
    pub fn is_blocked(&self) -> bool {
        self.release.is_blocked()
            || self.active_run.is_some()
            || !self.unexpected.is_empty()
            || self.provisioning
    }

    /// One line per reason the deletion is blocked.
    pub fn describe_blockers(&self) -> String {
        let mut lines = Vec::new();
        if self.provisioning {
            lines.push("- the room is still being created".to_owned());
        }
        if let Some(run) = self.active_run {
            lines.push(format!("- run {run} is still active; stop it first"));
        }
        for path in &self.unexpected {
            lines.push(format!(
                "- {} was not created by the hub; move it out of the room directory",
                path.display()
            ));
        }
        if self.release.is_blocked() {
            lines.push(self.release.describe_blockers());
        }
        lines.join("\n")
    }
}

/// What discarding a pre-room would delete, and what still blocks it.
///
/// Unlike a release, changes and commits do not block: a pre-room is
/// short-lived and its worktrees are removed with `--force` (owner
/// decision). They are listed in [`WorktreeCheck::blockers`] as what will
/// be lost; [`Blocker::blocks_discard`] tells the two apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscardPlan {
    pub room: RoomId,
    pub worktrees: Vec<WorktreeCheck>,
    /// The pre-room's unfinished agent run or console.
    pub active_run: Option<atreon_core::RunId>,
    /// Entries in the pre-room directory the hub did not create.
    pub unexpected: Vec<PathBuf>,
    /// The pre-room is still being created.
    pub provisioning: bool,
}

impl DiscardPlan {
    pub fn is_blocked(&self) -> bool {
        self.active_run.is_some()
            || !self.unexpected.is_empty()
            || self.provisioning
            || self
                .worktrees
                .iter()
                .any(|w| w.blockers.iter().any(Blocker::blocks_discard))
    }

    /// One line per reason the discard is blocked.
    pub fn describe_blockers(&self) -> String {
        let mut lines = Vec::new();
        if self.provisioning {
            lines.push("- the pre-room is still being created".to_owned());
        }
        if let Some(run) = self.active_run {
            lines.push(format!("- run {run} is still active; stop it first"));
        }
        for path in &self.unexpected {
            lines.push(format!(
                "- {} was not created by the hub; move it out of the pre-room directory",
                path.display()
            ));
        }
        for w in &self.worktrees {
            for b in w.blockers.iter().filter(|b| b.blocks_discard()) {
                lines.push(format!("  {}: {b}", w.repo_id));
            }
        }
        lines.join("\n")
    }

    /// One line per change that discarding deletes.
    pub fn describe_losses(&self) -> String {
        self.worktrees
            .iter()
            .flat_map(|w| {
                w.blockers
                    .iter()
                    .filter(|b| !b.blocks_discard())
                    .map(move |b| format!("  {}: {b}", w.repo_id))
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Blocker {
    /// Whether this also stops a pre-room discard. Changes, unfinished Git
    /// operations and unreachable commits do not: the discard deletes them.
    /// Anything that means the path is not, or no longer, the worktree the
    /// hub created does.
    pub fn blocks_discard(&self) -> bool {
        !matches!(
            self,
            Self::Changes(_) | Self::OperationInProgress(_) | Self::DetachedUnreachable(_)
        )
    }
}

impl ReleasePlan {
    /// Whether any worktree has a blocker.
    pub fn is_blocked(&self) -> bool {
        self.worktrees.iter().any(|w| !w.blockers.is_empty())
    }

    /// One line per blocker, for messages and the room's last error.
    pub fn describe_blockers(&self) -> String {
        self.worktrees
            .iter()
            .flat_map(|w| {
                w.blockers
                    .iter()
                    .map(move |b| format!("  {}: {b}", w.repo_id))
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Inspects one worktree.
///
/// `registered` is Git's entry for `path`, if any. `expected` says whether
/// the room records this worktree as created.
pub(crate) fn check_worktree(
    git: &Git,
    repo_id: &RepoId,
    repo_path: &Path,
    path: &Path,
    registered: Option<&WorktreeEntry>,
    expected: bool,
) -> Result<WorktreeCheck, WorkspaceError> {
    let mut check = WorktreeCheck {
        repo_id: repo_id.clone(),
        path: path.to_owned(),
        blockers: Vec::new(),
        ignored: Vec::new(),
    };
    let Some(entry) = registered else {
        if expected {
            check.blockers.push(Blocker::NotRegistered);
        } else if fsops::exists(path)? {
            check.blockers.push(Blocker::UnexpectedPath);
        }
        return Ok(check);
    };
    if entry.prunable || !fsops::exists(path)? {
        check.blockers.push(Blocker::Prunable);
        return Ok(check);
    }
    if entry.locked {
        check.blockers.push(Blocker::Locked {
            path: path.to_owned(),
            reason: entry.lock_reason.clone(),
        });
    }

    let changes = git.nul_list(
        path,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
    )?;
    if !changes.is_empty() {
        let mut shown: Vec<String> = changes
            .iter()
            .take(MAX_REPORTED_CHANGES)
            .map(|c| c.to_string_lossy().into_owned())
            .collect();
        if changes.len() > MAX_REPORTED_CHANGES {
            shown.push(format!("… {} more", changes.len() - MAX_REPORTED_CHANGES));
        }
        check.blockers.push(Blocker::Changes(shown));
    }

    let git_dir = git.git_dir(path)?;
    for (marker, name) in IN_PROGRESS_MARKERS {
        if fsops::exists(&git_dir.join(marker))? {
            check.blockers.push(Blocker::OperationInProgress(name));
        }
    }

    if entry.detached {
        let head = entry
            .head
            .clone()
            .ok_or_else(|| WorkspaceError::Unexpected(format!("{}: no HEAD", path.display())))?;
        let containing = git.text(
            Some(repo_path),
            &["branch", "--contains", &head, "--format=%(refname)"],
        )?;
        if containing.trim().is_empty() {
            check.blockers.push(Blocker::DetachedUnreachable(head));
        }
    }

    check.ignored = git
        .nul_list(
            path,
            &[
                "ls-files",
                "--others",
                "--ignored",
                "--exclude-standard",
                "--directory",
                "-z",
            ],
        )?
        .into_iter()
        .map(PathBuf::from)
        .collect();
    Ok(check)
}
