//! Git clones, room worktrees, release checks and startup reconciliation.
//!
//! All Git work runs through the system `git` binary with explicit argument
//! vectors (see [`Git`]). Every multi-step operation records its intent in
//! the store first, so [`Workspace::reconcile`] can finish or fail it
//! truthfully after an interruption.

pub mod changes;
mod edit;
mod error;
mod fsops;
mod git;
mod release;
mod scripts;
mod workspace;

pub use error::WorkspaceError;
pub use git::{Git, GitError, WorktreeEntry};
pub use release::{Blocker, DeletePlan, DiscardPlan, ReleasePlan, WorktreeCheck};
pub use scripts::script_fingerprint;
pub use workspace::{BranchInfo, MemberRequest, ReconcileReport, RoomRequest, Workspace};
