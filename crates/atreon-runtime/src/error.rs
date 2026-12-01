use std::io;
use std::path::PathBuf;

use atreon_core::RunId;
use atreon_store::StoreError;

/// Errors raised by the supervisor.
#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: io::Error,
    },
    #[error("invalid launch request: {0}")]
    InvalidRequest(String),
    #[error("could not start {program}: {source}")]
    Spawn {
        program: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("run {0} does not exist")]
    RunNotFound(RunId),
    #[error("run {0} is not running in this server process")]
    RunNotLive(RunId),
    #[error("run {0} has already finished")]
    RunFinished(RunId),
    #[error("this client does not control run {0}; take control first")]
    NotController(RunId),
    #[error("terminal size must be between 1x1 and 1000x1000, got {rows}x{cols}")]
    InvalidSize { rows: u16, cols: u16 },
    #[error("run {0} did not exit after SIGKILL")]
    StopTimeout(RunId),
    #[error("the supervisor is shutting down")]
    ShuttingDown,
}

impl RuntimeError {
    pub(crate) fn io(context: impl Into<String>, source: io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }
}
