//! Device simulator and room browser: their settings and the WebSockets of a
//! room.
//!
//! The stream authenticates like the terminal, with its first message
//! (`{"t":"auth","token":"..."}`, within 10 s). Text messages are JSON;
//! binary messages, server to client only, are a device id and a JPEG.
//! `atreon-devices` (`ClientMessage`) lists what a client may send.

use std::sync::Arc;
use std::time::Duration;

use atreon_core::{RoomId, RoomState};
use atreon_devices::{
    BROWSER_LIMIT, ClientMessage, DeviceError, LIMIT, Outgoing, RoomDevices, Viewer,
};
use axum::Json;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};

use crate::auth::token_matches;
use crate::routes::{blocking, room_id};
use crate::state::StateInner;
use crate::{ApiError, AppState};

/// Time allowed for the client's first (auth) message.
const AUTH_TIMEOUT: Duration = Duration::from_secs(10);

/// The longest message a client may send.
const MAX_MESSAGE_BYTES: usize = 128 * 1024;

impl From<DeviceError> for ApiError {
    fn from(e: DeviceError) -> Self {
        let message = e.to_string();
        match e {
            DeviceError::NotInstalled => {
                ApiError::new(StatusCode::CONFLICT, "not_installed", message)
            }
            DeviceError::Disabled
            | DeviceError::Limit(_)
            | DeviceError::BrowserDisabled
            | DeviceError::BrowserLimit { .. } => ApiError::conflict(message),
            DeviceError::Invalid(_) => ApiError::invalid(message),
            _ => ApiError::internal(message),
        }
    }
}

#[derive(Serialize)]
pub(crate) struct DeviceSimulatorDto {
    /// Chrome can be installed on this server.
    supported: bool,
    unsupported_reason: Option<String>,
    installed: bool,
    version: Option<String>,
    enabled: bool,
    limit: usize,
    /// Rooms holding devices now.
    rooms: Vec<RoomDevices>,
}

/// Runs Chrome for its version, so only on the blocking pool.
pub(crate) fn status(inner: &StateInner) -> DeviceSimulatorDto {
    let unsupported_reason = atreon_adapters::chrome_unsupported();
    DeviceSimulatorDto {
        supported: unsupported_reason.is_none(),
        unsupported_reason,
        installed: inner.devices.installed(),
        version: inner.devices.version(),
        enabled: inner.devices.enabled(),
        limit: LIMIT,
        rooms: inner.devices.rooms(),
    }
}

/// The room browser, in the same shape. Only on the blocking pool too.
pub(crate) fn browser_status(inner: &StateInner) -> DeviceSimulatorDto {
    let unsupported_reason = atreon_adapters::chrome_unsupported();
    DeviceSimulatorDto {
        supported: unsupported_reason.is_none(),
        unsupported_reason,
        installed: inner.browsers.installed(),
        version: inner.browsers.version(),
        enabled: inner.browsers.enabled(),
        limit: BROWSER_LIMIT,
        rooms: inner.browsers.rooms(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeviceSettings {
    enabled: bool,
}

pub(crate) async fn save(
    State(state): State<AppState>,
    Json(body): Json<DeviceSettings>,
) -> Result<Json<DeviceSimulatorDto>, ApiError> {
    blocking(&state, move |inner| {
        inner.devices.set_enabled(body.enabled)?;
        Ok(Json(status(inner)))
    })
    .await
}

pub(crate) async fn save_browser(
    State(state): State<AppState>,
    Json(body): Json<DeviceSettings>,
) -> Result<Json<DeviceSimulatorDto>, ApiError> {
    blocking(&state, move |inner| {
        inner.browsers.set_enabled(body.enabled)?;
        Ok(Json(browser_status(inner)))
    })
    .await
}

/// Which of a room's two streams a socket is.
#[derive(Clone, Copy)]
enum Stream {
    Devices,
    Browser,
}

pub(crate) async fn upgrade(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    serve(ws, state, id, Stream::Devices)
}

pub(crate) async fn upgrade_browser(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    serve(ws, state, id, Stream::Browser)
}

fn serve(ws: WebSocketUpgrade, state: AppState, id: String, stream: Stream) -> Response {
    ws.max_message_size(MAX_MESSAGE_BYTES)
        .max_frame_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| handle(socket, state, id, stream))
}

async fn fail(mut socket: WebSocket, message: &str) {
    let text = serde_json::json!({"t": "error", "message": message}).to_string();
    let _ = socket.send(Message::Text(text.into())).await;
    let _ = socket.close().await;
}

/// The title of a room that exists, and its state.
async fn room(state: &AppState, id: RoomId) -> Result<(String, RoomState), ApiError> {
    blocking(state, move |inner| {
        let room = inner.workspace().room(id)?;
        Ok((room.title, room.state))
    })
    .await
}

async fn handle(mut socket: WebSocket, state: AppState, id: String, kind: Stream) {
    let first = tokio::time::timeout(AUTH_TIMEOUT, socket.recv()).await;
    let authenticated = match first {
        Ok(Some(Ok(Message::Text(text)))) => matches!(
            serde_json::from_str::<ClientMessage>(&text),
            Ok(ClientMessage::Auth { token }) if token_matches(&state, &token)
        ),
        _ => false,
    };
    if !authenticated {
        return fail(socket, "missing or invalid token").await;
    }
    let Ok(id) = id
        .parse()
        .map_err(|_| ApiError::invalid("invalid room ID"))
        .and_then(room_id)
    else {
        return fail(socket, "invalid room ID").await;
    };
    let name = match room(&state, id).await {
        Ok((name, _)) => name,
        Err(e) => return fail(socket, &e.message).await,
    };

    let viewer = Arc::new(match kind {
        Stream::Devices => state.inner.devices.attach(id.get()),
        Stream::Browser => state.inner.browsers.attach(id.get()),
    });
    let (mut sink, mut stream) = socket.split();
    // Sending apart from reading: a slow link never delays input.
    let outgoing = viewer.clone();
    let mut writer = tokio::spawn(async move {
        while let Some(out) = outgoing.next().await {
            let message = match out {
                Outgoing::Text(text) => Message::Text(text.into()),
                Outgoing::Frame(frame) => Message::Binary(frame.as_slice().to_vec().into()),
            };
            if sink.send(message).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });
    loop {
        let incoming = tokio::select! {
            incoming = stream.next() => incoming,
            _ = &mut writer => break,
        };
        let text = match incoming {
            Some(Ok(Message::Text(text))) => text,
            Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Binary(_))) => continue,
            _ => break, // closed, failed or too large
        };
        match serde_json::from_str::<ClientMessage>(&text) {
            Ok(ClientMessage::Auth { .. }) => viewer.error("already authenticated"),
            Ok(ClientMessage::Open { profile, url }) => {
                open(&state, &viewer, id, &name, profile, url);
            }
            Ok(message) => viewer.handle(message),
            Err(e) => viewer.error(format!("invalid message: {e}")),
        }
    }
    viewer.detach();
    writer.abort();
}

/// Opens a device apart, so acknowledgements keep being read meanwhile.
fn open(
    state: &AppState,
    viewer: &Arc<Viewer>,
    id: RoomId,
    name: &str,
    profile: String,
    url: String,
) {
    // Reserved first: a room closed from here on takes the place away, and
    // one closed earlier is seen by the check below.
    let ticket = match viewer.reserve(name) {
        Ok(ticket) => ticket,
        Err(e) => return viewer.error(e.to_string()),
    };
    let (state, viewer) = (state.clone(), viewer.clone());
    tokio::spawn(async move {
        match room(&state, id).await {
            Ok((_, RoomState::Ready)) => {
                if let Err(e) = ticket.open(&profile, &url).await {
                    viewer.error(e.to_string());
                }
            }
            Ok((_, other)) => viewer.error(format!("the room is {other}, not ready")),
            Err(e) => viewer.error(e.message),
        }
    });
}
