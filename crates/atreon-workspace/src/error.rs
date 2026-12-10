use std::io;
use std::path::PathBuf;

use atreon_core::{RepoId, RepoState, RoomId, RoomState, RunId};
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
    #[error(
        "branch {branch} already exists in repository {repo}; start the room from the existing branch to work on it"
    )]
    BranchExists { repo: RepoId, branch: String },
    #[error(
        "branch {branch} is not in repository {repo}, locally or as origin/{branch}; fetch the repository if it is new"
    )]
    BranchNotFound { repo: RepoId, branch: String },
    #[error("branch {branch} of repository {repo} is already checked out in {path}")]
    BranchInUse {
        repo: RepoId,
        branch: String,
        path: PathBuf,
    },
    #[error("room {0} does not exist")]
    RoomNotFound(RoomId),
    #[error("room {room} is {state}; cannot {action}")]
    InvalidRoomState {
        room: RoomId,
        state: RoomState,
        action: &'static str,
    },
    #[error("room {room} has an active run ({run}); stop it first")]
    ActiveRun { room: RoomId, run: RunId },
    #[error("{0}")]
    Unexpected(String),
    #[error("provisioning room {room} failed: {message}")]
    ProvisionFailed { room: RoomId, message: String },
    #[error("release of room {} is blocked:\n{}", .0.room, .0.describe_blockers())]
    ReleaseBlocked(Box<ReleasePlan>),
    #[error("deleting room {room} is blocked:\n{reasons}")]
    DeleteBlocked { room: RoomId, reasons: String },
    #[error("releasing room {room} failed: {message}")]
    ReleaseFailed { room: RoomId, message: String },
    #[error("room {room} is a pre-room; discard it instead ({action} is for rooms)")]
    PreRoom { room: RoomId, action: &'static str },
    #[error("room {0} is not a pre-room; only pre-rooms can be discarded")]
    NotPreRoom(RoomId),
    #[error("discarding pre-room {room} is blocked:\n{reasons}")]
    DiscardBlocked { room: RoomId, reasons: String },
}

impl WorkspaceError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
