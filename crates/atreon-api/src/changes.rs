//! A room's Git changes for review: list, earlier versions, and the
//! operator's accept, undo and reject actions (see
//! `atreon_workspace::changes`). Only files Git lists as changed can be read
//! or acted on.

use atreon_core::{RepoId, WorktreeState};
use atreon_workspace::changes::{self, ChangedFile, Original, Scope, WorktreeChanges};
use atreon_workspace::{Git, Workspace};
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::{Deserialize, Serialize};

use crate::routes::{blocking, repo_id, room_id};
use crate::{ApiError, AppState};

#[derive(Serialize)]
pub(crate) struct RepoChangesDto {
    repo_id: String,
    /// The worktree on the server.
    path: String,
    #[serde(flatten)]
    changes: WorktreeChanges,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ScopeDto {
    Uncommitted,
    Branch,
}

impl From<ScopeDto> for Scope {
    fn from(s: ScopeDto) -> Self {
        match s {
            ScopeDto::Uncommitted => Scope::Uncommitted,
            ScopeDto::Branch => Scope::Branch,
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct FileRef {
    repo: String,
    path: String,
    scope: ScopeDto,
}

#[derive(Serialize)]
pub(crate) struct RejectedDto {
    /// Where the rejected file was copied, when there was one.
    backup: Option<String>,
}

/// The room's worktrees that exist: (repo, path, base ref, base commit).
fn worktrees(
    ws: &Workspace,
    room: atreon_core::RoomId,
) -> Result<Vec<(RepoId, std::path::PathBuf, String, String)>, ApiError> {
    Ok(ws
        .room(room)?
        .members
        .into_iter()
        .filter(|m| m.state == WorktreeState::Created)
        .map(|m| {
            let path = ws.worktree_path(room, &m.repo_id);
            (m.repo_id, path, m.base_ref, m.base_commit)
        })
        .collect())
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<Vec<RepoChangesDto>>, ApiError> {
    blocking(&state, move |inner| {
        let room = room_id(id)?;
        let (git, trees): (Git, _) = {
            let ws = inner.workspace();
            (ws.git().clone(), worktrees(&ws, room)?)
        };
        // Git runs without the workspace lock: reading only.
        let mut out = Vec::new();
        for (repo, path, base_ref, base_commit) in trees {
            let changes = changes::changes(&git, &path, &base_ref, &base_commit)?;
            out.push(RepoChangesDto {
                repo_id: repo.as_str().to_string(),
                path: path.to_string_lossy().into_owned(),
                changes,
            });
        }
        Ok(Json(out))
    })
    .await
}

/// The worktree of `repo`, its current changes and the listed `path`.
fn locate(
    ws: &Workspace,
    room: atreon_core::RoomId,
    q: &FileRef,
) -> Result<(std::path::PathBuf, WorktreeChanges, ChangedFile), ApiError> {
    let repo = repo_id(&q.repo)?;
    let (_, path, base_ref, base_commit) = worktrees(ws, room)?
        .into_iter()
        .find(|(r, ..)| *r == repo)
        .ok_or_else(|| ApiError::not_found(format!("room {room} has no worktree of {repo}")))?;
    let changes = changes::changes(ws.git(), &path, &base_ref, &base_commit)?;
    let file = changes::find(&changes, q.scope.into(), &q.path)?.clone();
    Ok((path, changes, file))
}

pub(crate) async fn original(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Query(q): Query<FileRef>,
) -> Result<Json<Original>, ApiError> {
    blocking(&state, move |inner| {
        let room = room_id(id)?;
        let ws = inner.workspace();
        let (path, changes, file) = locate(&ws, room, &q)?;
        let rev = changes::source(&changes, q.scope.into())?;
        // A rename compares with the earlier path.
        let from = file.orig_path.as_deref().unwrap_or(&file.path);
        Ok(Json(changes::original(ws.git(), &path, &rev, from)?))
    })
    .await
}

pub(crate) async fn accept(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(q): Json<FileRef>,
) -> Result<Json<()>, ApiError> {
    blocking(&state, move |inner| {
        let room = room_id(id)?;
        let ws = inner.workspace();
        let (path, _, file) = locate(&ws, room, &q)?;
        changes::accept(ws.git(), &path, &file)?;
        Ok(Json(()))
    })
    .await
}

pub(crate) async fn unaccept(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(q): Json<FileRef>,
) -> Result<Json<()>, ApiError> {
    blocking(&state, move |inner| {
        let room = room_id(id)?;
        let ws = inner.workspace();
        let (path, _, file) = locate(&ws, room, &q)?;
        changes::unaccept(ws.git(), &path, &file)?;
        Ok(Json(()))
    })
    .await
}

fn stamp() -> String {
    let now = time::OffsetDateTime::now_utc();
    let mut suffix = [0u8; 3];
    let _ = getrandom::fill(&mut suffix);
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z-{}",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second(),
        suffix
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    )
}

pub(crate) async fn reject(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(q): Json<FileRef>,
) -> Result<Json<RejectedDto>, ApiError> {
    blocking(&state, move |inner| {
        let room = room_id(id)?;
        let ws = inner.workspace();
        let (path, changes, file) = locate(&ws, room, &q)?;
        let rev = changes::source(&changes, q.scope.into())?;
        let backup = ws
            .room_dir(room)
            .join(".atreon")
            .join("discarded")
            .join(changes::backup_name(&stamp(), &q.repo));
        let saved = changes::reject(ws.git(), &path, q.scope.into(), &rev, &file, &backup)?;
        Ok(Json(RejectedDto {
            backup: saved.map(|p| p.to_string_lossy().into_owned()),
        }))
    })
    .await
}
