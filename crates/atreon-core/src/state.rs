//! Task and run state machines from `docs/SESSION_DESIGN.md`.
//!
//! Guards that need external facts (for example "no active run" before Close)
//! are checked by the caller; these types only define which transitions exist.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A requested transition that the state machine does not allow.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("cannot apply {event} to a {machine} in state {from}")]
pub struct TransitionError {
    pub machine: &'static str,
    pub from: &'static str,
    pub event: &'static str,
}

/// A stored state string that does not name a known state.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown {machine} state: {value:?}")]
pub struct UnknownState {
    pub machine: &'static str,
    pub value: String,
}

macro_rules! string_enum {
    ($name:ident, $machine:literal { $($variant:ident => $text:literal),+ $(,)? }) => {
        impl $name {
            /// Stable lowercase name used in storage and the API.
            pub fn as_str(&self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl FromStr for $name {
            type Err = UnknownState;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s {
                    $($text => Ok(Self::$variant),)+
                    other => Err(UnknownState { machine: $machine, value: other.to_owned() }),
                }
            }
        }
    };
}

/// Lifecycle state of a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Provisioning,
    Ready,
    Closed,
    Released,
    ProvisionFailed,
}

string_enum!(TaskState, "task" {
    Provisioning => "provisioning",
    Ready => "ready",
    Closed => "closed",
    Released => "released",
    ProvisionFailed => "provision_failed",
});

/// Events that move a task between states.
///
/// A failed or blocked release has no event: the task keeps its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskEvent {
    /// All worktrees and private files were verified.
    ProvisionSucceeded,
    /// A provisioning step failed or could not be confirmed.
    ProvisionFailed,
    /// The operator retries provisioning of missing worktrees.
    RetryProvision,
    /// The operator closes the task (caller verified: no active run).
    Close,
    /// The operator reopens a closed task.
    Reopen,
    /// Every remaining worktree was removed successfully.
    ReleaseCompleted,
}

impl TaskEvent {
    fn name(self) -> &'static str {
        match self {
            Self::ProvisionSucceeded => "provision_succeeded",
            Self::ProvisionFailed => "provision_failed",
            Self::RetryProvision => "retry_provision",
            Self::Close => "close",
            Self::Reopen => "reopen",
            Self::ReleaseCompleted => "release_completed",
        }
    }
}

impl TaskState {
    /// State of a newly created task.
    pub const INITIAL: Self = Self::Provisioning;

    /// Returns the next state, or an error if the transition is not allowed.
    pub fn apply(self, event: TaskEvent) -> Result<Self, TransitionError> {
        use TaskEvent as E;
        use TaskState as S;
        let next = match (self, event) {
            (S::Provisioning, E::ProvisionSucceeded) => S::Ready,
            (S::Provisioning, E::ProvisionFailed) => S::ProvisionFailed,
            (S::ProvisionFailed, E::RetryProvision) => S::Provisioning,
            (S::Ready, E::Close) => S::Closed,
            (S::Closed, E::Reopen) => S::Ready,
            (S::Closed | S::ProvisionFailed, E::ReleaseCompleted) => S::Released,
            _ => {
                return Err(TransitionError {
                    machine: "task",
                    from: self.as_str(),
                    event: event.name(),
                });
            }
        };
        Ok(next)
    }

    /// Whether an agent may be launched in this state.
    pub fn allows_launch(self) -> bool {
        self == Self::Ready
    }

    /// Whether a release may be attempted in this state.
    pub fn allows_release(self) -> bool {
        matches!(self, Self::Closed | Self::ProvisionFailed)
    }
}

/// State of one process execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Starting,
    Running,
    Succeeded,
    Failed,
    Stopped,
    Interrupted,
}

string_enum!(RunState, "run" {
    Starting => "starting",
    Running => "running",
    Succeeded => "succeeded",
    Failed => "failed",
    Stopped => "stopped",
    Interrupted => "interrupted",
});

/// Events that move a run between states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEvent {
    /// The process was spawned.
    Spawned,
    /// The process could not be spawned.
    SpawnFailed,
    /// The process exited on its own with this status code.
    Exited { success: bool },
    /// The process ended after an explicit operator Stop.
    StopCompleted,
    /// The server process ended while the run was unfinished.
    ServerLost,
}

impl RunEvent {
    fn name(self) -> &'static str {
        match self {
            Self::Spawned => "spawned",
            Self::SpawnFailed => "spawn_failed",
            Self::Exited { .. } => "exited",
            Self::StopCompleted => "stop_completed",
            Self::ServerLost => "server_lost",
        }
    }
}

impl RunState {
    /// State of a newly recorded run.
    pub const INITIAL: Self = Self::Starting;

    /// Returns the next state, or an error if the transition is not allowed.
    pub fn apply(self, event: RunEvent) -> Result<Self, TransitionError> {
        use RunEvent as E;
        use RunState as S;
        let next = match (self, event) {
            (S::Starting, E::Spawned) => S::Running,
            (S::Starting, E::SpawnFailed) => S::Failed,
            (S::Running, E::Exited { success: true }) => S::Succeeded,
            (S::Running, E::Exited { success: false }) => S::Failed,
            (S::Running, E::StopCompleted) => S::Stopped,
            (S::Starting | S::Running, E::ServerLost) => S::Interrupted,
            _ => {
                return Err(TransitionError {
                    machine: "run",
                    from: self.as_str(),
                    event: event.name(),
                });
            }
        };
        Ok(next)
    }

    /// Whether the run has finished and can never change again.
    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Starting | Self::Running)
    }
}

/// State of a repository in the managed catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoState {
    /// A clone was started and has not been confirmed.
    Cloning,
    /// The clone exists and was verified.
    Ready,
    /// The clone failed or was interrupted; the operator must inspect it.
    CloneFailed,
}

string_enum!(RepoState, "repository" {
    Cloning => "cloning",
    Ready => "ready",
    CloneFailed => "clone_failed",
});

/// Progress of one task worktree. Used to resume or reconcile provisioning
/// and release after a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeState {
    /// Recorded but not yet confirmed to exist.
    Pending,
    /// Created and verified with Git.
    Created,
    /// Removal was started and has not been confirmed.
    Removing,
    /// Removed by a release; the branch is kept.
    Removed,
}

string_enum!(WorktreeState, "worktree" {
    Pending => "pending",
    Created => "created",
    Removing => "removing",
    Removed => "removed",
});

/// Which task worktrees a session may use besides its anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionScope {
    /// Only the anchor worktree.
    Anchor,
    /// The anchor plus every other worktree of the task.
    Task,
}

string_enum!(SessionScope, "session scope" {
    Anchor => "anchor",
    Task => "task",
});

/// What kind of work a task is; it sets the default branch prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Feature,
    Bug,
    Task,
    Hotfix,
}

string_enum!(TaskKind, "task kind" {
    Feature => "feature",
    Bug => "bug",
    Task => "task",
    Hotfix => "hotfix",
});

impl TaskKind {
    /// Branch prefix (Conventional Commits types, plus `hotfix`).
    pub fn branch_prefix(self) -> &'static str {
        match self {
            Self::Feature => "feat",
            Self::Bug => "fix",
            Self::Task => "chore",
            Self::Hotfix => "hotfix",
        }
    }

    /// The default branch of a task: `<prefix>/<title as kebab case>`, with
    /// the ID in front when one is given, for example `feat/fix-login` or
    /// `feat/500-fix-login`. Without letters or digits in the title it is
    /// `<prefix>/task-<id>`, or `None` while the ID is unknown.
    pub fn default_branch(self, title: &str, id: Option<crate::TaskId>) -> Option<String> {
        let slug = branch_slug(title);
        let name = match (id, slug.is_empty()) {
            (Some(id), false) => format!("{id}-{slug}"),
            (None, false) => slug,
            (Some(id), true) => id.dir_name(),
            (None, true) => return None,
        };
        Some(format!("{}/{name}", self.branch_prefix()))
    }
}

/// Maximum length of the generated part of a branch name.
const MAX_SLUG: usize = 60;

/// Common accented Latin letters as their base letter (á → a, ñ → n).
fn fold_accent(c: char) -> char {
    match c.to_lowercase().next().unwrap_or(c) {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        'ý' | 'ÿ' => 'y',
        _ => c,
    }
}

/// Lowercase ASCII letters and digits of `title` (common accents folded), other runs collapsed into
/// single hyphens, trimmed to a word boundary within 60 characters.
pub fn branch_slug(title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars().map(fold_accent) {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let mut slug = slug.trim_end_matches('-').to_owned();
    if slug.len() > MAX_SLUG {
        slug.truncate(MAX_SLUG);
        if let Some(cut) = slug.rfind('-') {
            slug.truncate(cut);
        }
    }
    slug
}

/// Kind of journaled operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationKind {
    Clone,
    Provision,
    Release,
}

string_enum!(OperationKind, "operation kind" {
    Clone => "clone",
    Provision => "provision",
    Release => "release",
});

/// State of a journaled operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationState {
    Running,
    Succeeded,
    Failed,
}

string_enum!(OperationState, "operation" {
    Running => "running",
    Succeeded => "succeeded",
    Failed => "failed",
});

#[cfg(test)]
mod tests {
    use crate::TaskId;

    #[test]
    fn task_kinds_name_their_default_branches() {
        let id = Some(TaskId::new(7).unwrap());
        let b = |kind: TaskKind, title: &str, id| kind.default_branch(title, id).unwrap();
        assert_eq!(
            b(TaskKind::Feature, "Fix login timeout", None),
            "feat/fix-login-timeout"
        );
        assert_eq!(
            b(TaskKind::Feature, "Fix login timeout", id),
            "feat/7-fix-login-timeout"
        );
        assert_eq!(
            b(TaskKind::Bug, "  Crash on save!! ", None),
            "fix/crash-on-save"
        );
        assert_eq!(b(TaskKind::Task, "Update deps", None), "chore/update-deps");
        assert_eq!(b(TaskKind::Hotfix, "¿Qué pasó?", None), "hotfix/que-paso");
        assert_eq!(b(TaskKind::Feature, "日本語", id), "feat/task-7");
        assert_eq!(TaskKind::Feature.default_branch("日本語", None), None);
        let long = "word ".repeat(30);
        let branch = b(TaskKind::Feature, &long, None);
        assert!(branch.len() <= "feat/".len() + 60, "{branch}");
        assert!(!branch.ends_with('-'));
        assert_eq!("hotfix".parse::<TaskKind>().unwrap(), TaskKind::Hotfix);
    }

    use super::*;

    const TASK_STATES: [TaskState; 5] = [
        TaskState::Provisioning,
        TaskState::Ready,
        TaskState::Closed,
        TaskState::Released,
        TaskState::ProvisionFailed,
    ];
    const TASK_EVENTS: [TaskEvent; 6] = [
        TaskEvent::ProvisionSucceeded,
        TaskEvent::ProvisionFailed,
        TaskEvent::RetryProvision,
        TaskEvent::Close,
        TaskEvent::Reopen,
        TaskEvent::ReleaseCompleted,
    ];

    /// The full allowed set, copied from the task state table in SESSION_DESIGN.md.
    fn allowed_task(from: TaskState, event: TaskEvent) -> Option<TaskState> {
        use TaskEvent as E;
        use TaskState as S;
        Some(match (from, event) {
            (S::Provisioning, E::ProvisionSucceeded) => S::Ready,
            (S::Provisioning, E::ProvisionFailed) => S::ProvisionFailed,
            (S::ProvisionFailed, E::RetryProvision) => S::Provisioning,
            (S::Ready, E::Close) => S::Closed,
            (S::Closed, E::Reopen) => S::Ready,
            (S::Closed, E::ReleaseCompleted) => S::Released,
            (S::ProvisionFailed, E::ReleaseCompleted) => S::Released,
            _ => return None,
        })
    }

    #[test]
    fn task_transitions_match_design_table() {
        for from in TASK_STATES {
            for event in TASK_EVENTS {
                assert_eq!(
                    from.apply(event).ok(),
                    allowed_task(from, event),
                    "{from} + {event:?}"
                );
            }
        }
    }

    #[test]
    fn released_is_final() {
        for event in TASK_EVENTS {
            assert!(TaskState::Released.apply(event).is_err());
        }
    }

    #[test]
    fn launch_and_release_guards() {
        assert!(TaskState::Ready.allows_launch());
        assert!(!TaskState::Closed.allows_launch());
        assert!(TaskState::Closed.allows_release());
        assert!(TaskState::ProvisionFailed.allows_release());
        assert!(!TaskState::Ready.allows_release());
    }

    #[test]
    fn run_happy_paths() {
        let running = RunState::INITIAL.apply(RunEvent::Spawned).unwrap();
        assert_eq!(running, RunState::Running);
        assert_eq!(
            running.apply(RunEvent::Exited { success: true }),
            Ok(RunState::Succeeded)
        );
        assert_eq!(
            running.apply(RunEvent::Exited { success: false }),
            Ok(RunState::Failed)
        );
        assert_eq!(
            running.apply(RunEvent::StopCompleted),
            Ok(RunState::Stopped)
        );
        assert_eq!(
            running.apply(RunEvent::ServerLost),
            Ok(RunState::Interrupted)
        );
        assert_eq!(
            RunState::Starting.apply(RunEvent::ServerLost),
            Ok(RunState::Interrupted)
        );
        assert_eq!(
            RunState::Starting.apply(RunEvent::SpawnFailed),
            Ok(RunState::Failed)
        );
    }

    #[test]
    fn terminal_runs_never_change() {
        let events = [
            RunEvent::Spawned,
            RunEvent::SpawnFailed,
            RunEvent::Exited { success: true },
            RunEvent::StopCompleted,
            RunEvent::ServerLost,
        ];
        for state in [
            RunState::Succeeded,
            RunState::Failed,
            RunState::Stopped,
            RunState::Interrupted,
        ] {
            assert!(state.is_terminal());
            for event in events {
                assert!(state.apply(event).is_err(), "{state} + {event:?}");
            }
        }
    }

    #[test]
    fn state_strings_round_trip() {
        for s in TASK_STATES {
            assert_eq!(s.as_str().parse::<TaskState>(), Ok(s));
        }
        assert!("release_blocked".parse::<TaskState>().is_err());
        assert_eq!("interrupted".parse::<RunState>(), Ok(RunState::Interrupted));
        assert!("uncertain".parse::<RunState>().is_err());
    }
}
