//! Pure domain types for AI Session Manager.
//!
//! This crate performs no I/O. It defines validated identifiers and the task
//! and run state machines described in `docs/SESSION_DESIGN.md`.

mod ids;
mod state;

pub use ids::{FindingId, IdError, InstanceId, InstanceName, RepoId, RunId, SessionId, TaskId};
pub use state::{
    OperationKind, OperationState, RepoState, RunEvent, RunState, SessionScope, TaskEvent,
    TaskState, TransitionError, UnknownState, WorktreeState,
};
