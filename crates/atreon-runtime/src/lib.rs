//! Run supervisor.
//!
//! The supervisor starts each agent in its own pseudo-terminal (PTY) and
//! process group, keeps an in-memory terminal emulator of its screen, writes
//! a raw output log, and lets clients attach, watch, take control, type,
//! resize and stop. Agents keep running when every client detaches.
//!
//! See "Launch and run" and "Terminal attachment" in
//! `docs/contributing/architecture.md`.

mod error;
mod pty;
mod supervisor;
mod terminal;

pub use error::RuntimeError;
pub use supervisor::{
    Activity, Attachment, LaunchRequest, Launched, RuntimeConfig, SignInRequest, Supervisor,
};
pub use terminal::{ClientId, Event, RunOutcome, Snapshot, TermSize};
