//! HTTP API for one instance.
//!
//! - `/api/v1/...` JSON endpoints, authenticated with the instance bearer
//!   token in the `Authorization` header.
//! - `/api/v1/runs/{id}/terminal`: terminal WebSocket, authenticated by its
//!   first message (browsers cannot set headers on WebSocket requests).
//! - `/api/v1/rooms/{id}/devices/stream`: the device simulator's WebSocket,
//!   authenticated the same way.
//! - `/api/v1/rooms/{id}/browser/stream`: the WebSocket of the room's desktop
//!   browser, with the same messages and frames.
//! - Everything else: the built web UI, if a directory was given.
//!
//! The room docs site ([`docs_router`]) is a separate, read-only router
//! served on its own port.
//!
//! See `docs/ARCHITECTURE.md` ("Connection and trust").

mod agents;
mod archive;
mod auth;
mod changes;
mod devices;
mod docs;
mod dto;
mod error;
mod files;
mod findings;
mod github;
mod integrations;
mod pastes;
mod ports;
mod routes;
mod scripts;
mod sessions;
mod settings;
mod state;
mod terminal;
mod update;

use std::future::Future;
use std::io;
use std::path::PathBuf;

use axum::Router;
use tokio::net::TcpListener;

pub use error::ApiError;
pub use sessions::spawn_session_linker;
pub use settings::sync_plan_skill;
pub use state::{AgentCli, AppState, InstanceInfo, Tools, UpdateChannel};

/// Builds the router: API routes plus the static UI (or a placeholder).
pub fn router(state: AppState, web_dir: Option<PathBuf>) -> Router {
    routes::router(state, web_dir)
}

/// The read-only room docs site, for its own loopback listener; see
/// `docs/room-docs.md`.
pub fn docs_router(state: AppState) -> Router {
    docs::router(state)
}

/// Serves `router` on `listener` until `shutdown` completes.
pub async fn serve(
    listener: TcpListener,
    router: Router,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown)
        .await
}
