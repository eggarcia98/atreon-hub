use std::io;
use std::path::PathBuf;

use atreon_core::{RepoId, RepoState, RunId, TaskId, TaskState};
use atreon_store::StoreError;

use crate::{GitError, ReleasePlan};

/// Errors raised by workspace operations.
#[derive(Debug, thiserror::Error)]
pub enum WorkspaceError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Git(#[from] GitError),
    #[error(transparent)]
    Files(#[from] atreon_findings::FilesError),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("repository {0} is not in the catalog")]
    RepositoryNotFound(RepoId),
    #[error("repository {id} is {state}, not ready")]
    RepositoryNotReady { id: RepoId, state: RepoState },
    #[error("base ref {base_ref:?} does not resolve to a commit in repository {repo}")]
    BaseRefNotFound { repo: RepoId, base_ref: String },
    #[error("unexpected existing path {0}; it will not be overwritten or adopted")]
    PathExists(PathBuf),
    #[error("branch {branch} already exists in repository {repo}; it will not be reused")]
    BranchExists { repo: RepoId, branch: String },
    #[error("task {0} does not exist")]
    TaskNotFound(TaskId),
    #[error("task {task} is {state}; cannot {action}")]
    InvalidTaskState {
        task: TaskId,
        state: TaskState,
        action: &'static str,
    },
    #[error("task {task} has an active run ({run}); stop it first")]
    ActiveRun { task: TaskId, run: RunId },
    #[error("{0}")]
    Unexpected(String),
    #[error("provisioning task {task} failed: {message}")]
    ProvisionFailed { task: TaskId, message: String },
    #[error("release of task {} is blocked:\n{}", .0.task, .0.describe_blockers())]
    ReleaseBlocked(Box<ReleasePlan>),
    #[error("deleting task {task} is blocked:\n{reasons}")]
    DeleteBlocked { task: TaskId, reasons: String },
    #[error("releasing task {task} failed: {message}")]
    ReleaseFailed { task: TaskId, message: String },
}

impl WorkspaceError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
