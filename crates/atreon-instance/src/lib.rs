//! Instance configuration and isolation checks.
//!
//! See `docs/administration.md` ("Instances"). Every check
//! fails closed: if isolation cannot be established, startup is refused.

mod config;
mod error;
mod fsutil;
mod lock;
mod root;

pub use config::{
    ApiToken, Config, DocsSection, InstanceSection, PathsSection, ServerSection, UpdateSection,
};
pub use error::InstanceError;
pub use lock::InstanceLock;
pub use root::ManagedRoot;
