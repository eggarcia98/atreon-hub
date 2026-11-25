use std::io;
use std::path::PathBuf;

/// Errors raised while loading or validating an instance.
#[derive(Debug, thiserror::Error)]
pub enum InstanceError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("config file {path} is invalid: {message}")]
    InvalidConfig { path: PathBuf, message: String },
    #[error("config file {0} already exists; refusing to overwrite it")]
    ConfigExists(PathBuf),
    #[error("path must be absolute and must not contain '.' or '..': {0}")]
    NotNormalizedAbsolute(PathBuf),
    #[error("path contains a symlink component: {0}")]
    SymlinkComponent(PathBuf),
    #[error("{path} must be owned by the current user (uid {expected}), found uid {found}")]
    WrongOwner {
        path: PathBuf,
        expected: u32,
        found: u32,
    },
    #[error(
        "{path} must not be accessible by group or others (mode {mode:o}); expected 0700 or 0600"
    )]
    PermissionsTooOpen { path: PathBuf, mode: u32 },
    #[error("{0} is not a regular file")]
    NotAFile(PathBuf),
    #[error("{0} is not a directory")]
    NotADirectory(PathBuf),
    #[error("managed root {root} overlaps excluded path {excluded}")]
    OverlapsExcluded { root: PathBuf, excluded: PathBuf },
    #[error("managed root {root} is inside a Git working tree ({git_dir} exists)")]
    InsideGitWorkTree { root: PathBuf, git_dir: PathBuf },
    #[error("managed root must not be the filesystem root or a top-level directory: {0}")]
    RootTooShallow(PathBuf),
    #[error("managed root {0} already exists and is not empty")]
    RootNotEmpty(PathBuf),
    #[error("managed root layout is incomplete: {0} is missing")]
    MissingLayout(PathBuf),
    #[error("instance at {0} is already in use by another process")]
    AlreadyLocked(PathBuf),
    #[error("could not generate random bytes: {0}")]
    Random(String),
}

impl InstanceError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
