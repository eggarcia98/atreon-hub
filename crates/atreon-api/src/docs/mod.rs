//! The room docs site: a read-only, server-rendered view of every room's
//! plan, on its own loopback port (`[docs]` in the instance config).
//!
//! It has no token because it is meant to be published through a reverse
//! tunnel (for example Cloudflare Tunnel) that authenticates readers (for
//! example Cloudflare Access). It never exposes the API, terminals, files
//! or anything that changes state: only GET pages built from SQLite room
//! records and the rooms' `.atreon/` documents. Pages carry no scripts, and
//! a strict Content-Security-Policy blocks anything they did not come with.
//! See `docs/room-docs.md`.

mod markdown;
mod page;

use std::sync::LazyLock;

use atreon_findings::FindingEntry;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use time::OffsetDateTime;

use crate::routes::blocking;
use crate::state::AppState;
use page::{RoomDetail, RoomSummary};

const CSP: &str = "default-src 'none'; style-src 'self'; font-src 'self'; img-src 'self'; \
                   base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

const CSS: &str = include_str!("assets/docs.css");

/// The stylesheet plus the `w0`…`w100` width classes of progress bars
/// (inline styles are blocked by the policy).
static STYLESHEET: LazyLock<String> = LazyLock::new(|| {
    let mut css = String::from(CSS);
    for n in 0..=100 {
        css.push_str(&format!(".w{n}{{width:{n}%}}"));
    }
    css
});

const FONTS: [(&str, &[u8]); 5] = [
    (
        "plex-sans-400.woff2",
        include_bytes!("assets/ibm-plex-sans-latin-400-normal.woff2"),
    ),
    (
        "plex-sans-400-italic.woff2",
        include_bytes!("assets/ibm-plex-sans-latin-400-italic.woff2"),
    ),
    (
        "plex-sans-600.woff2",
        include_bytes!("assets/ibm-plex-sans-latin-600-normal.woff2"),
    ),
    (
        "plex-mono-400.woff2",
        include_bytes!("assets/ibm-plex-mono-latin-400-normal.woff2"),
    ),
    (
        "plex-mono-500.woff2",
        include_bytes!("assets/ibm-plex-mono-latin-500-normal.woff2"),
    ),
];

/// The docs site router. Serve it on its own loopback listener.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/rooms/{dir}", get(room))
        .route("/assets/docs.css", get(stylesheet))
        .route("/assets/{file}", get(font))
        .fallback(not_found)
        .layer(axum::middleware::map_response(secure))
        .with_state(state)
}

async fn secure(mut res: Response) -> Response {
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    if !h.contains_key(header::CACHE_CONTROL) {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    res
}

fn summaries(inner: &crate::state::StateInner) -> Result<Vec<RoomSummary>, crate::ApiError> {
    let ws = inner.workspace();
    let mut rooms: Vec<RoomSummary> = ws
        .rooms()?
        .into_iter()
        // Pre-rooms are short-lived conversations, not documented work.
        .filter(|record| !record.pre_room)
        .map(|record| {
            let plan = ws.room_files(record.id).plan().map_err(|e| match e {
                atreon_findings::FilesError::InvalidPlan(why) => why,
                other => other.to_string(),
            });
            RoomSummary { record, plan }
        })
        .collect();
    rooms.sort_by_key(|r| std::cmp::Reverse(r.record.id));
    Ok(rooms)
}

fn error_page(state: &AppState, status: StatusCode, title: &str, text: &str) -> Response {
    (
        status,
        Html(page::message(
            &state.inner.instance.name.to_string(),
            &[],
            title,
            text,
        )),
    )
        .into_response()
}

async fn index(State(state): State<AppState>) -> Response {
    let name = state.inner.instance.name.to_string();
    match blocking(&state, summaries).await {
        Ok(rooms) => Html(page::index(&name, &rooms, OffsetDateTime::now_utc())).into_response(),
        Err(e) => error_page(
            &state,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Rooms could not be read",
            &e.message,
        ),
    }
}

async fn room(State(state): State<AppState>, Path(dir): Path<String>) -> Response {
    let name = state.inner.instance.name.to_string();
    let result = blocking(&state, move |inner| {
        let rooms = summaries(inner)?;
        let Some(pos) = rooms.iter().position(|r| r.record.dir == dir) else {
            return Ok((rooms, None));
        };
        let ws = inner.workspace();
        let record = &rooms[pos].record;
        let files = ws.room_files(record.id);
        let members: Vec<_> = record.members.iter().map(|m| m.repo_id.clone()).collect();
        let detail = RoomDetail {
            findings: files
                .findings(&members)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|e| match e {
                    FindingEntry::Valid(f) => Some(f),
                    FindingEntry::Invalid { .. } => None,
                })
                .collect(),
        };
        Ok((rooms, Some((pos, detail))))
    })
    .await;
    match result {
        Ok((rooms, Some((pos, detail)))) => Html(page::room(
            &name,
            &rooms,
            &rooms[pos],
            &detail,
            OffsetDateTime::now_utc(),
        ))
        .into_response(),
        Ok((rooms, None)) => (
            StatusCode::NOT_FOUND,
            Html(page::message(
                &name,
                &rooms,
                "Room not found",
                "No room has this folder name. It may have been deleted.",
            )),
        )
            .into_response(),
        Err(e) => error_page(
            &state,
            StatusCode::INTERNAL_SERVER_ERROR,
            "The room could not be read",
            &e.message,
        ),
    }
}

async fn stylesheet() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=300"),
        ],
        STYLESHEET.as_str(),
    )
        .into_response()
}

async fn font(Path(file): Path<String>) -> Response {
    match FONTS.iter().find(|(name, _)| *name == file) {
        Some((_, bytes)) => (
            [
                (header::CONTENT_TYPE, "font/woff2"),
                (header::CACHE_CONTROL, "public, max-age=604800, immutable"),
            ],
            *bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn not_found(State(state): State<AppState>) -> Response {
    error_page(
        &state,
        StatusCode::NOT_FOUND,
        "Page not found",
        "This site only has the room list and one page per room.",
    )
}
