//! Terminal WebSocket.
//!
//! Protocol (JSON text messages; terminal bytes are base64):
//!
//! ```text
//! client → {"type":"auth","token":"..."}            (must be first, within 10 s)
//! server → {"type":"snapshot","seq":N,"rows":R,"cols":C,"data":"...",
//!           "controller":"me"|"other"|null,"outcome":null|{...}}
//! server → {"type":"output","seq":N,"data":"..."}
//! server → {"type":"resized","rows":R,"cols":C}
//! server → {"type":"control","controller":"me"|"other"|null}
//! server → {"type":"exited","outcome":{...}}         (then the server closes)
//! server → {"type":"error","message":"..."}
//! client → {"type":"input","data":"..."}
//! client → {"type":"resize","rows":R,"cols":C}
//! client → {"type":"take_control"}
//! client → {"type":"release_control"}
//! ```

use std::time::Duration;

use atreon_core::RunId;
use atreon_runtime::{Attachment, ClientId, Event, RunOutcome, TermSize};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::auth::token_matches;

/// Time allowed for the client's first (auth) message.
const AUTH_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClientMessage {
    Auth { token: String },
    Input { data: String },
    Resize { rows: u16, cols: u16 },
    TakeControl,
    ReleaseControl,
}

#[derive(Serialize)]
struct OutcomeDto {
    state: String,
    exit_code: Option<i32>,
    exit_signal: Option<i32>,
}

impl From<&RunOutcome> for OutcomeDto {
    fn from(o: &RunOutcome) -> Self {
        Self {
            state: o.state.to_string(),
            exit_code: o.exit_code,
            exit_signal: o.exit_signal,
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ServerMessage<'a> {
    Snapshot {
        seq: u64,
        rows: u16,
        cols: u16,
        data: String,
        controller: Option<&'a str>,
        outcome: Option<OutcomeDto>,
    },
    Output {
        seq: u64,
        data: String,
    },
    Resized {
        rows: u16,
        cols: u16,
    },
    Control {
        controller: Option<&'a str>,
    },
    Exited {
        outcome: OutcomeDto,
    },
    Error {
        message: String,
    },
}

fn controller_label(controller: Option<ClientId>, me: ClientId) -> Option<&'static str> {
    controller.map(|c| if c == me { "me" } else { "other" })
}

pub(crate) async fn upgrade(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    ws.on_upgrade(move |socket| handle(socket, state, id))
}

async fn send(socket: &mut WebSocket, msg: &ServerMessage<'_>) -> bool {
    match serde_json::to_string(msg) {
        Ok(text) => socket.send(Message::Text(text.into())).await.is_ok(),
        Err(_) => false,
    }
}

async fn fail(mut socket: WebSocket, message: impl Into<String>) {
    let _ = send(
        &mut socket,
        &ServerMessage::Error {
            message: message.into(),
        },
    )
    .await;
    let _ = socket.close().await;
}

async fn handle(mut socket: WebSocket, state: AppState, id: String) {
    // 1. Authenticate with the first message.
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

    // 2. Attach and send the snapshot.
    let Ok(run) = id.parse::<RunId>() else {
        return fail(socket, "invalid run ID").await;
    };
    let mut attachment = match state.inner.supervisor.attach(run) {
        Ok(a) => a,
        Err(e) => return fail(socket, e.to_string()).await,
    };
    let me = attachment.client();
    let snap = &attachment.snapshot;
    let snapshot = ServerMessage::Snapshot {
        seq: snap.seq,
        rows: snap.size.rows,
        cols: snap.size.cols,
        data: B64.encode(&snap.data),
        controller: controller_label(snap.controller, me),
        outcome: snap.outcome.as_ref().map(Into::into),
    };
    if !send(&mut socket, &snapshot).await {
        return;
    }
    let Some(mut events) = attachment.events.take() else {
        // The run already finished; the snapshot carries its outcome.
        let _ = socket.close().await;
        return;
    };

    // 3. Relay events to the client and client messages to the run.
    let (mut sink, mut stream) = socket.split();
    loop {
        tokio::select! {
            event = events.recv() => {
                let Some(event) = event else {
                    // Queue overflow: this client fell behind.
                    let msg = ServerMessage::Error {
                        message: "client fell behind; reconnect for a fresh snapshot".into(),
                    };
                    if let Ok(text) = serde_json::to_string(&msg) {
                        let _ = sink.send(Message::Text(text.into())).await;
                    }
                    break;
                };
                let finished = matches!(event, Event::Exited(_));
                let msg = match &event {
                    Event::Output { seq, data } => ServerMessage::Output {
                        seq: *seq,
                        data: B64.encode(data),
                    },
                    Event::Resized(size) => ServerMessage::Resized {
                        rows: size.rows,
                        cols: size.cols,
                    },
                    Event::ControlChanged(c) => ServerMessage::Control {
                        controller: controller_label(*c, me),
                    },
                    Event::Exited(outcome) => ServerMessage::Exited {
                        outcome: outcome.into(),
                    },
                };
                let Ok(text) = serde_json::to_string(&msg) else { break };
                if sink.send(Message::Text(text.into())).await.is_err() || finished {
                    break;
                }
            }
            incoming = stream.next() => {
                let text = match incoming {
                    Some(Ok(Message::Text(text))) => text,
                    Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Binary(_))) => continue,
                    _ => break, // closed or failed
                };
                if let Some(message) = apply(&attachment, &text) {
                    let msg = ServerMessage::Error { message };
                    let Ok(text) = serde_json::to_string(&msg) else { break };
                    if sink.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
            }
        }
    }
    let _ = sink.close().await;
    // Dropping the attachment detaches the client and releases control.
    drop(attachment);
}

/// Applies one client message. Returns an error message to send back, if
/// any; errors never end the connection.
fn apply(attachment: &Attachment, text: &str) -> Option<String> {
    let result = match serde_json::from_str::<ClientMessage>(text) {
        Ok(ClientMessage::Input { data }) => match B64.decode(data) {
            Ok(bytes) => attachment.input(&bytes).map_err(|e| e.to_string()),
            Err(e) => Err(format!("invalid input data: {e}")),
        },
        Ok(ClientMessage::Resize { rows, cols }) => TermSize::new(rows, cols)
            .and_then(|size| attachment.resize(size))
            .map_err(|e| e.to_string()),
        Ok(ClientMessage::TakeControl) => attachment.take_control().map_err(|e| e.to_string()),
        Ok(ClientMessage::ReleaseControl) => {
            attachment.release_control();
            Ok(())
        }
        Ok(ClientMessage::Auth { .. }) => Err("already authenticated".into()),
        Err(e) => Err(format!("invalid message: {e}")),
    };
    result.err()
}
