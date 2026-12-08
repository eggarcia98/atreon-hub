//! HTTP API for one instance.
//!
//! - `/api/v1/...` JSON endpoints, authenticated with the instance bearer
//!   token in the `Authorization` header.
//! - `/api/v1/runs/{id}/terminal`: terminal WebSocket, authenticated by its
//!   first message (browsers cannot set headers on WebSocket requests).
//! - Everything else: the built web UI, if a directory was given.
//!
//! See `docs/ARCHITECTURE.md` ("Connection and trust").

mod archive;
mod auth;
mod changes;
mod dto;
mod error;
mod files;
mod findings;
mod github;
mod integrations;
mod pastes;
mod ports;
mod routes;
mod sessions;
mod state;
mod terminal;

use std::future::Future;
use std::io;
use std::path::PathBuf;

use axum::Router;
use tokio::net::TcpListener;

pub use error::ApiError;
pub use sessions::spawn_session_linker;
pub use state::{AgentCli, AppState, InstanceInfo, Tools};

/// Builds the router: API routes plus the static UI (or a placeholder).
pub fn router(state: AppState, web_dir: Option<PathBuf>) -> Router {
    routes::router(state, web_dir)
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
