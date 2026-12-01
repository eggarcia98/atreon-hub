//! Pure domain types for Atreon Hub.
//!
//! This crate performs no I/O. It defines validated identifiers and the task
//! and run state machines described in `docs/SESSION_DESIGN.md`.

mod ids;
mod state;

pub use ids::{FindingId, IdError, InstanceId, InstanceName, RepoId, RunId, SessionId, TaskId};
pub use state::{
    OperationKind, OperationState, RepoState, RunEvent, RunState, SessionScope, TaskEvent,
    TaskKind, TaskState, TransitionError, UnknownState, WorktreeState, branch_slug,
};
