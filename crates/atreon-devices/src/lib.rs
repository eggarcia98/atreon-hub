//! Device simulator: headless Google Chrome on the server, showing
//! `http://localhost:<port>` as a phone would. The server streams its
//! screen and sends input; there is no debugging port, only a pipe.
//!
//! The room browser ([`Browsers`]) uses the same parts for one desktop
//! browser per room, each in a Chrome of its own.

mod browsers;
mod cdp;
mod chrome;
mod device;
mod manager;
mod profile;
mod protocol;

#[cfg(any(test, feature = "fake"))]
pub mod fake;

pub use browsers::{BROWSER_LIMIT, Browsers};
pub use chrome::{Chrome, Connection, Launcher, Process};
pub use device::{Custom, Insets, address};
pub use manager::{LIMIT, Manager, Outgoing, RoomDevices, Ticket, Viewer};
pub use protocol::{ClientMessage, TouchPoint};

/// Why a simulator request was refused or failed.
#[derive(Debug, thiserror::Error)]
pub enum DeviceError {
    #[error("the device simulator is turned off")]
    Disabled,
    #[error("Google Chrome is not installed on this server")]
    NotInstalled,
    #[error("At most {0} devices at once. Close one first.")]
    Limit(usize),
    #[error("the room browser is turned off")]
    BrowserDisabled,
    #[error("At most {limit} rooms can have a browser open (in use by {rooms}). Close one first.")]
    BrowserLimit { limit: usize, rooms: String },
    #[error("{0}")]
    Invalid(String),
    #[error("Chrome stopped")]
    Stopped,
    #[error("Chrome did not answer in time ({0})")]
    Timeout(&'static str),
    #[error("Chrome: {0}")]
    Chrome(String),
    #[error("{path}: {source}")]
    Io {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
}

#[cfg(test)]
mod tests;
