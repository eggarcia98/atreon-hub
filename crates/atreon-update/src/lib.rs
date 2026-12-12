//! Updating an installed instance from a source branch (the developer
//! channel of the web UI's Update button).
//!
//! Everything runs as the instance user, on files in its home that
//! `atreon install` created: nothing here needs root.
//!
//! 1. [`build`] exports the target commit with `git archive` into a fresh
//!    directory, builds the server and the web UI, checks the binary
//!    reports the target commit, and stages `atreon.new` and
//!    `atreon-web.new`.
//! 2. [`install`] swaps the staged files in with renames, keeping the
//!    replaced ones as `atreon.prev` and `atreon-web.prev`.
//! 3. The server then exits with [`RESTART_EXIT_CODE`], and systemd starts
//!    it again on the new binary.
//!
//! The current job is kept in `job.json` so a restarted server can tell
//! whether the update took effect ([`reconcile`]).

mod build;
mod install;
mod job;
mod paths;

pub use build::{BuildError, Cancel, Toolchain, build};
pub use install::{InstallError, discard_staged, install, rollback};
pub use job::{Job, JobState, JobStore, reconcile};
pub use paths::Paths;

/// The exit status that asks systemd to start the server again: the unit
/// lists it in `SuccessExitStatus=` and `RestartForceExitStatus=`.
pub const RESTART_EXIT_CODE: u8 = 75;

/// Whether `s` is a full lowercase commit ID.
pub fn is_commit(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
