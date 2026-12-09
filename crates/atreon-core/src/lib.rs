//! Pure domain types for Atreon Hub.
//!
//! This crate performs no I/O. It defines validated identifiers and the room
//! and run state machines described in `docs/concepts.md` and `docs/contributing/architecture.md`.

mod ids;
mod state;

pub use ids::{FindingId, IdError, InstanceId, InstanceName, RepoId, RoomId, RunId, SessionId};
pub use state::{
    OperationKind, OperationState, RepoState, RoomEvent, RoomKind, RoomState, RunEvent, RunState,
    SessionScope, TransitionError, UnknownState, WorktreeState, branch_slug, room_dir_slug,
};
