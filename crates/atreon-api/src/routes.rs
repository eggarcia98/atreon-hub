//! REST routes.

use std::path::PathBuf;

use crate::dto::{SignInDto, StartSignIn};
use atreon_adapters::{ClaudeCode, Prompts, SessionMode};
use atreon_core::{RepoId, RoomId, RoomKind, RunId, SessionId, SessionScope};
use atreon_runtime::{LaunchRequest, Launched, SignInRequest, TermSize};
use atreon_workspace::{MemberRequest, RoomRequest};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse};
use axum::routing::{delete, get, post};
use axum::{Json, Router, middleware};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;

use crate::dto::{
    BranchDto, CreateRepository, CreateRoom, CreateSkill, CreatedSkillDto, DeletePlanDto,
    DeleteRoom, DeleteSkill, DiscardPlanDto, DiscardRoom, DiscardWorktreeDto, InstanceDto, Launch,
    OpenConsole, ReleasePlanDto, RepositoryDto, RetryClone, RoomDto, RunDto, SessionDto,
    SkillChangeDto, SkillDetailDto, SkillDto, SkillRootDto, SkillsDto, ToolDto, UpdateSkill,
};
use crate::state::{AgentCli, StateInner};
use crate::{
    ApiError, AppState, agents, auth, changes, devices, files, findings, integrations, pastes,
    ports, scripts, settings, terminal, update,
};

/// Room for a [`files::MAX_FILE_BYTES`] file escaped in JSON.
const FILE_BODY_LIMIT: usize = 8 * 1024 * 1024;

pub(crate) fn router(state: AppState, web_dir: Option<PathBuf>) -> Router {
    let api = Router::new()
        .route("/instance", get(instance))
        .route("/settings", get(settings::get).put(settings::put))
        .route(
            "/settings/instructions",
            axum::routing::put(settings::put_instructions),
        )
        .route("/system/update", get(update::status).post(update::start))
        .route("/system/update/check", post(update::check))
        .route("/system/update/stop-sessions", post(update::stop_sessions))
        .route("/system/update/cancel", post(update::cancel))
        .route("/system/update/roll-back", post(update::roll_back))
        .route("/system/update/log", get(update::log))
        .route(
            "/repositories",
            get(list_repositories).post(create_repository),
        )
        .route(
            "/repositories/{id}",
            delete(remove_repository).put(edit_repository),
        )
        .route("/repositories/{id}/github", get(github_repository))
        .route("/repositories/{id}/fetch", post(fetch_repository))
        .route("/repositories/{id}/branches", get(list_branches))
        .route("/repositories/{id}/retry", post(retry_clone))
        .route("/rooms", get(list_rooms).post(create_room))
        .route("/activity", get(activity))
        .route("/attention", get(attention))
        .route("/pull-requests", get(pull_requests))
        .route("/rooms/{id}", get(get_room).delete(delete_room))
        .route("/rooms/{id}/delete-plan", get(delete_plan))
        .route("/rooms/{id}/discard-plan", get(discard_plan))
        .route("/rooms/{id}/discard", post(discard_room))
        .route("/rooms/{id}/close", post(close_room))
        .route("/rooms/{id}/reopen", post(reopen_room))
        .route("/rooms/{id}/retry", post(retry_room))
        .route("/rooms/{id}/release-plan", get(release_plan))
        .route("/rooms/{id}/release", post(release_room))
        .route("/rooms/{id}/runs", get(list_runs).post(launch))
        .route("/rooms/{id}/sessions", get(list_sessions))
        .route("/rooms/{id}/ports", get(room_ports))
        .route("/rooms/{id}/scripts", get(scripts::list))
        .route("/rooms/{id}/changes", get(changes::list))
        .route("/rooms/{id}/changes/original", get(changes::original))
        .route("/rooms/{id}/changes/accept", post(changes::accept))
        .route("/rooms/{id}/changes/unaccept", post(changes::unaccept))
        .route("/rooms/{id}/changes/reject", post(changes::reject))
        .route("/rooms/{id}/sessions/titles", get(session_titles))
        .route("/rooms/{id}/console", post(open_console))
        .route(
            "/rooms/{id}/findings",
            get(findings::list_findings).post(findings::create_finding),
        )
        .route(
            "/rooms/{id}/findings/{finding}/status",
            post(findings::set_finding_status),
        )
        .route(
            "/rooms/{id}/handoff/preview",
            post(findings::preview_handoff),
        )
        .route("/integrations", get(integrations::list))
        .route(
            "/integrations/azure-devops",
            axum::routing::put(integrations::save_azure).delete(integrations::remove_azure),
        )
        .route(
            "/integrations/azure-devops/test",
            post(integrations::test_azure),
        )
        .route(
            "/integrations/device-simulator",
            axum::routing::put(devices::save),
        )
        .route(
            "/integrations/room-browser",
            axum::routing::put(devices::save_browser),
        )
        .route(
            "/rooms/{id}/azure",
            get(integrations::room_azure).post(integrations::link),
        )
        .route("/rooms/{id}/azure/refresh", post(integrations::refresh))
        .route(
            "/rooms/{id}/azure/{item}",
            axum::routing::delete(integrations::unlink),
        )
        .route("/tools", get(list_tools))
        .route(
            "/tools/{name}/sign-in",
            get(get_sign_in).post(start_sign_in),
        )
        .route("/tools/{name}/sign-in/stop", post(stop_sign_in))
        .route(
            "/tools/{name}/install",
            get(get_install).post(start_install),
        )
        .route("/tools/{name}/install/stop", post(stop_install))
        .route("/agents", get(agents::list))
        .route("/agents/{tool}/subagents", post(agents::create))
        .route("/agents/{tool}/defaults", post(agents::install_defaults))
        .route(
            "/agents/{tool}/subagents/{name}",
            get(agents::get).put(agents::update).delete(agents::delete),
        )
        .route(
            "/agents/{tool}/subagents/{name}/enabled",
            axum::routing::put(agents::set_enabled),
        )
        .route(
            "/agents/{tool}/orchestrator",
            axum::routing::put(agents::set_orchestrator),
        )
        .route("/skills", get(list_skills).post(create_skill))
        .route(
            "/skills/{name}",
            get(get_skill).put(update_skill).delete(delete_skill),
        )
        .route("/runs/{id}", get(get_run))
        .route("/runs/{id}/stop", post(stop_run))
        .route("/runs/{id}/seen", post(run_seen))
        .route(
            "/runs/{id}/paste",
            post(pastes::paste_image).layer(DefaultBodyLimit::max(pastes::MAX_PASTE_BYTES)),
        )
        .route("/files/places", get(files::places))
        .route("/files/list", get(files::list_dir))
        .route("/files/entry", post(files::create_entry))
        .route(
            "/files/file",
            get(files::read_file)
                .put(files::write_file)
                .layer(DefaultBodyLimit::max(FILE_BODY_LIMIT)),
        )
        .route("/files/download", post(files::download_link))
        .route("/files/search", get(files::search))
        // The upload streams its body and enforces its own limit.
        .route(
            "/files/upload",
            post(files::upload).layer(DefaultBodyLimit::disable()),
        )
        // Applies to every route above; the terminal route below
        // authenticates with its first WebSocket message instead.
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_token,
        ))
        .route("/runs/{id}/terminal", get(terminal::upgrade))
        // The same, for the device simulator's screens and input.
        .route("/rooms/{id}/devices/stream", get(devices::upgrade))
        // And for a room's browser.
        .route("/rooms/{id}/browser/stream", get(devices::upgrade_browser))
        // A one-time link made by POST /files/download; the browser opens it
        // without the token, so it can save the file as it arrives.
        .route("/files/download/{ticket}", get(files::download))
        .fallback(api_not_found);

    let app = Router::new().nest("/api/v1", api).with_state(state);
    match web_dir {
        Some(dir) => {
            let index = dir.join("index.html");
            // Responses without their own policy are revalidated on every
            // load (a cheap 304 when unchanged), so a browser or the desktop
            // app never keeps the previous UI after an upgrade.
            app.fallback_service(ServeDir::new(dir).fallback(ServeFile::new(index)))
                .layer(SetResponseHeaderLayer::if_not_present(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("no-cache"),
                ))
        }
        None => app.fallback(ui_not_built),
    }
}

async fn api_not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", "no such API endpoint")
}

async fn ui_not_built() -> impl IntoResponse {
    Html(
        "<!doctype html><title>Atreon Hub</title>\
         <p>The web UI is not built. Run <code>pnpm web:build</code> \
         and start the server with <code>--web-dir apps/web/dist</code>.</p>",
    )
}

/// Runs blocking work (Git, SQLite, process control) off the async threads.
pub(crate) async fn blocking<T, F>(state: &AppState, f: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&StateInner) -> Result<T, ApiError> + Send + 'static,
{
    let inner = state.inner.clone();
    tokio::task::spawn_blocking(move || f(&inner))
        .await
        .map_err(|e| ApiError::internal(format!("request task failed: {e}")))?
}

pub(crate) fn room_id(id: u64) -> Result<RoomId, ApiError> {
    RoomId::new(id).map_err(|e| ApiError::invalid(e.to_string()))
}

pub(crate) fn repo_id(id: &str) -> Result<RepoId, ApiError> {
    RepoId::new(id).map_err(|e| ApiError::invalid(e.to_string()))
}

/// `room` (the default) or `anchor`.
pub(crate) fn parse_scope(raw: Option<&str>) -> Result<SessionScope, ApiError> {
    match raw {
        None => Ok(SessionScope::Room),
        Some(raw) => raw
            .parse()
            .map_err(|e: atreon_core::UnknownState| ApiError::invalid(e.to_string())),
    }
}

pub(crate) fn run_id(id: &str) -> Result<RunId, ApiError> {
    id.parse()
        .map_err(|e: atreon_core::IdError| ApiError::invalid(e.to_string()))
}

fn room_dto(inner: &StateInner, room: RoomId) -> Result<RoomDto, ApiError> {
    let ws = inner.workspace();
    let record = ws.room(room)?;
    Ok(RoomDto::new(&ws, record)?)
}

// ----- instance --------------------------------------------------------------

async fn instance(State(state): State<AppState>) -> Result<Json<InstanceDto>, ApiError> {
    blocking(&state, |inner| {
        let mut dto = InstanceDto::from(&inner.instance);
        dto.docs_url = settings::effective_docs_url(inner);
        Ok(Json(dto))
    })
    .await
}

// ----- repositories ------------------------------------------------------------

async fn list_repositories(
    State(state): State<AppState>,
) -> Result<Json<Vec<RepositoryDto>>, ApiError> {
    blocking(&state, |inner| {
        let ws = inner.workspace();
        let repos = ws.repositories()?;
        Ok(Json(
            repos
                .into_iter()
                .map(|r| RepositoryDto::new(r, &ws))
                .collect(),
        ))
    })
    .await
}

async fn create_repository(
    State(state): State<AppState>,
    Json(body): Json<CreateRepository>,
) -> Result<(StatusCode, Json<RepositoryDto>), ApiError> {
    blocking(&state, move |inner| {
        let id = match body.id.as_deref().map(str::trim) {
            Some(id) if !id.is_empty() => repo_id(id)?,
            _ => RepoId::from_remote_url(&body.url).map_err(|e| {
                ApiError::invalid(format!(
                    "could not derive a repository ID from the URL ({e}); provide one"
                ))
            })?,
        };
        let mut ws = inner.workspace();
        let rec = ws.clone_repository(id, &body.url, body.frontend)?;
        Ok((StatusCode::CREATED, Json(RepositoryDto::new(rec, &ws))))
    })
    .await
}

async fn retry_clone(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RetryClone>,
) -> Result<Json<RepositoryDto>, ApiError> {
    blocking(&state, move |inner| {
        let id = repo_id(&id)?;
        let url = body.url.as_deref().map(str::trim).filter(|u| !u.is_empty());
        let mut ws = inner.workspace();
        let rec = ws.retry_clone(&id, url)?;
        Ok(Json(RepositoryDto::new(rec, &ws)))
    })
    .await
}

fn github_preview(
    inner: &StateInner,
    id: &RepoId,
) -> Result<crate::github::RepositoryPreview, ApiError> {
    let repo = inner
        .workspace()
        .store()
        .repository(id)?
        .ok_or_else(|| ApiError::not_found(format!("Repository {id} does not exist")))?;
    crate::github::repository_preview(&inner.tools.home, &repo.remote_url)
        .map_err(ApiError::invalid)
}

async fn github_repository(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<crate::github::RepositoryPreview>, ApiError> {
    blocking(&state, move |inner| {
        github_preview(inner, &repo_id(&id)?).map(Json)
    })
    .await
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EditRepository {
    id: String,
    base: Option<String>,
    github_url: Option<String>,
}

async fn edit_repository(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<EditRepository>,
) -> Result<Json<RepositoryDto>, ApiError> {
    blocking(&state, move |inner| {
        let old = repo_id(&id)?;
        let new = repo_id(&body.id)?;
        // The updater uses a configured ID and keeps the path while building.
        if old != new && matches!(&inner.instance.update, crate::state::UpdateChannel::Developer { repository, .. } if repository == &old) {
            return Err(ApiError::conflict("Change the instance's update source before renaming its repository.".into()));
        }
        if let Some(url) = &body.github_url
            && github_preview(inner, &old)?.url != *url {
            return Err(ApiError::conflict("GitHub changed since the preview. Read from GitHub again.".into()));
        }
        let mut ws = inner.workspace();
        let record = ws.edit_repository(&old, &new, body.base.as_deref(), body.github_url.as_deref())?;
        Ok(Json(RepositoryDto::new(record, &ws)))
    })
    .await
}

async fn remove_repository(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    blocking(&state, move |inner| {
        inner.workspace().remove_repository(&repo_id(&id)?)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

async fn fetch_repository(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    blocking(&state, move |inner| {
        inner.workspace().fetch_repository(&repo_id(&id)?)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

async fn list_branches(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<crate::dto::RepoBranchDto>>, ApiError> {
    blocking(&state, move |inner| {
        let branches = inner.workspace().branches(&repo_id(&id)?)?;
        Ok(Json(branches.into_iter().map(Into::into).collect()))
    })
    .await
}

// ----- rooms -------------------------------------------------------------------

async fn list_rooms(State(state): State<AppState>) -> Result<Json<Vec<RoomDto>>, ApiError> {
    blocking(&state, |inner| {
        let ws = inner.workspace();
        let mut out = Vec::new();
        for room in ws.rooms()? {
            out.push(RoomDto::new(&ws, room)?);
        }
        Ok(Json(out))
    })
    .await
}

/// What each live run appears to be doing (`working`, `waiting`, `idle`),
/// by run ID, judged from terminal timing only.
async fn activity(
    State(state): State<AppState>,
) -> Result<Json<std::collections::BTreeMap<String, &'static str>>, ApiError> {
    blocking(&state, |inner| {
        let sup = &inner.supervisor;
        Ok(Json(
            sup.live_runs()
                .into_iter()
                .filter_map(|id| Some((id.to_string(), sup.activity(id)?.as_str())))
                .collect(),
        ))
    })
    .await
}

#[derive(serde::Serialize)]
struct Attention {
    activity: &'static str,
    bells: u64,
}

/// One snapshot for the sidebar and sound notifications across all rooms.
async fn attention(
    State(state): State<AppState>,
) -> Result<Json<std::collections::BTreeMap<String, Attention>>, ApiError> {
    blocking(&state, |inner| {
        let sup = &inner.supervisor;
        Ok(Json(
            sup.live_runs()
                .into_iter()
                .filter_map(|id| {
                    let (activity, bells) = sup.attention(id)?;
                    Some((
                        id.to_string(),
                        Attention {
                            activity: activity.as_str(),
                            bells,
                        },
                    ))
                })
                .collect(),
        ))
    })
    .await
}

/// The newest pull request of every existing room worktree's branch, read
/// with `gh` (see `github.rs`).
async fn pull_requests(
    State(state): State<AppState>,
) -> Result<Json<crate::github::PullRequests>, ApiError> {
    blocking(&state, |inner| {
        let lookups: Vec<_> = {
            let ws = inner.workspace();
            ws.rooms()?
                .into_iter()
                .flat_map(|t| {
                    let ws = &ws;
                    t.members.into_iter().filter_map(move |m| {
                        // A pre-room's detached worktree has no branch.
                        let branch = m.branch?;
                        let worktree = ws.worktree_path(t.id, &m.repo_id);
                        worktree.is_dir().then(|| crate::github::Lookup {
                            room: t.id.get(),
                            repo_id: m.repo_id.to_string(),
                            branch,
                            worktree,
                        })
                    })
                })
                .collect()
        };
        Ok(Json(crate::github::pull_requests(
            &inner.tools.home,
            lookups,
        )))
    })
    .await
}

async fn create_room(
    State(state): State<AppState>,
    Json(body): Json<CreateRoom>,
) -> Result<(StatusCode, Json<RoomDto>), ApiError> {
    blocking(&state, move |inner| {
        let members = body
            .repositories
            .iter()
            .map(|m| {
                Ok(MemberRequest {
                    repo_id: repo_id(&m.repo_id)?,
                    base_ref: m.base_ref.clone(),
                })
            })
            .collect::<Result<Vec<_>, ApiError>>()?;
        let request = RoomRequest {
            id: body.id.map(room_id).transpose()?,
            title: body.title,
            kind: match body.kind.as_deref() {
                None | Some("") => RoomKind::Feature,
                Some(kind) => kind
                    .parse()
                    .map_err(|e: atreon_core::UnknownState| ApiError::invalid(e.to_string()))?,
            },
            branch: body.branch,
            existing_branch: body.existing_branch,
            pre_room: body.pre_room,
        };
        let room = inner.workspace().create_room_with(&request, &members)?;
        Ok((StatusCode::CREATED, Json(room_dto(inner, room.id)?)))
    })
    .await
}

async fn get_room(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<RoomDto>, ApiError> {
    blocking(&state, move |inner| {
        Ok(Json(room_dto(inner, room_id(id)?)?))
    })
    .await
}

fn delete_plan_dto(
    ws: &atreon_workspace::Workspace,
    room: RoomId,
) -> Result<DeletePlanDto, ApiError> {
    let record = ws.room(room)?;
    let plan = ws.plan_delete(room)?;
    let members: Vec<RepoId> = record.members.iter().map(|m| m.repo_id.clone()).collect();
    let findings = ws
        .room_files(room)
        .findings(&members)
        .map(|f| f.len())
        .unwrap_or(0);
    // Running sessions do not block: the deletion stops them first.
    let active_runs = plan.active_run.is_some();
    let mut plan = plan;
    plan.active_run = None;
    let blockers: Vec<String> = if plan.is_blocked() {
        plan.describe_blockers()
            .lines()
            .map(str::to_owned)
            .collect()
    } else {
        Vec::new()
    };
    let release: ReleasePlanDto = plan.release.into();
    Ok(DeletePlanDto {
        room_id: room.get(),
        title: record.title.clone(),
        state: record.state.to_string(),
        blocked: !blockers.is_empty(),
        blockers,
        active_runs,
        worktrees: release.worktrees,
        findings,
        sessions: ws.store().sessions_for_room(room)?.len(),
        runs: ws.store().runs_for_room(room)?.len(),
        branches: record
            .members
            .iter()
            .filter_map(|m| {
                Some(BranchDto {
                    repo_id: m.repo_id.to_string(),
                    branch: m.branch.clone()?,
                })
            })
            .collect(),
    })
}

async fn delete_plan(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<DeletePlanDto>, ApiError> {
    blocking(&state, move |inner| {
        Ok(Json(delete_plan_dto(&inner.workspace(), room_id(id)?)?))
    })
    .await
}

async fn delete_room(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(body): Json<DeleteRoom>,
) -> Result<StatusCode, ApiError> {
    blocking(&state, move |inner| {
        let room = room_id(id)?;
        if body.confirm.trim() != room.to_string() {
            return Err(ApiError::invalid(format!(
                "type the room ID ({room}) to confirm the deletion"
            )));
        }
        if body.stop_runs {
            // The agent run and the console, one at a time (a room has at
            // most one of each). The workspace is not held while waiting.
            for _ in 0..4 {
                let Some(run) = inner.workspace().store().any_active_run(room)? else {
                    break;
                };
                inner.supervisor.stop(run)?;
            }
        }
        inner.workspace().delete_room(room)?;
        inner.close_browsers(room.get());
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

async fn discard_plan(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<DiscardPlanDto>, ApiError> {
    blocking(&state, move |inner| {
        let ws = inner.workspace();
        let room = room_id(id)?;
        let record = ws.room(room)?;
        let mut plan = ws.plan_discard(room)?;
        // Running sessions do not block: the discard stops them first.
        let active_runs = plan.active_run.take().is_some();
        let blockers: Vec<String> = if plan.is_blocked() {
            plan.describe_blockers()
                .lines()
                .map(str::to_owned)
                .collect()
        } else {
            Vec::new()
        };
        let display = |p: &std::path::Path| p.display().to_string();
        Ok(Json(DiscardPlanDto {
            room_id: room.get(),
            title: record.title,
            blocked: !blockers.is_empty(),
            blockers,
            active_runs,
            worktrees: plan
                .worktrees
                .iter()
                .map(|w| DiscardWorktreeDto {
                    repo_id: w.repo_id.to_string(),
                    path: display(&w.path),
                    losses: w
                        .blockers
                        .iter()
                        .filter(|b| !b.blocks_discard())
                        .map(ToString::to_string)
                        .collect(),
                    ignored: w.ignored.iter().map(|p| display(p)).collect(),
                })
                .collect(),
        }))
    })
    .await
}

/// Discards a pre-room, whatever changes it holds (see
/// `Workspace::discard_pre_room`).
async fn discard_room(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(body): Json<DiscardRoom>,
) -> Result<StatusCode, ApiError> {
    blocking(&state, move |inner| {
        let room = room_id(id)?;
        if !inner.workspace().room(room)?.pre_room {
            return Err(atreon_workspace::WorkspaceError::NotPreRoom(room).into());
        }
        if body.stop_runs {
            // The agent run and the console, one at a time (a pre-room has
            // at most one of each). The workspace is not held while waiting.
            for _ in 0..4 {
                let Some(run) = inner.workspace().store().any_active_run(room)? else {
                    break;
                };
                inner.supervisor.stop(run)?;
            }
        }
        inner.workspace().discard_pre_room(room)?;
        inner.close_browsers(room.get());
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

async fn close_room(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<RoomDto>, ApiError> {
    blocking(&state, move |inner| {
        let id = room_id(id)?;
        inner.workspace().close_room(id)?;
        inner.close_browsers(id.get());
        Ok(Json(room_dto(inner, id)?))
    })
    .await
}

async fn reopen_room(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<RoomDto>, ApiError> {
    blocking(&state, move |inner| {
        let id = room_id(id)?;
        inner.workspace().reopen_room(id)?;
        Ok(Json(room_dto(inner, id)?))
    })
    .await
}

async fn retry_room(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<RoomDto>, ApiError> {
    blocking(&state, move |inner| {
        let id = room_id(id)?;
        inner.workspace().retry_provision(id)?;
        Ok(Json(room_dto(inner, id)?))
    })
    .await
}

async fn release_plan(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<ReleasePlanDto>, ApiError> {
    blocking(&state, move |inner| {
        let plan = inner.workspace().plan_release(room_id(id)?)?;
        Ok(Json(plan.into()))
    })
    .await
}

async fn release_room(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<RoomDto>, ApiError> {
    blocking(&state, move |inner| {
        let id = room_id(id)?;
        inner.workspace().release_room(id)?;
        inner.close_browsers(id.get());
        Ok(Json(room_dto(inner, id)?))
    })
    .await
}

// ----- runs ----------------------------------------------------------------------

async fn list_runs(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<Vec<RunDto>>, ApiError> {
    blocking(&state, move |inner| {
        let id = room_id(id)?;
        let ws = inner.workspace();
        ws.room(id)?;
        let runs = ws.store().runs_for_room(id)?;
        Ok(Json(runs.into_iter().map(Into::into).collect()))
    })
    .await
}

/// TCP ports the room's processes listen on (see `ports`).
async fn room_ports(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<Vec<ports::PortDto>>, ApiError> {
    blocking(&state, move |inner| {
        let id = room_id(id)?;
        let (dir, runs) = {
            let ws = inner.workspace();
            ws.room(id)?;
            let mut runs = ports::Runs {
                agents: Default::default(),
                consoles: Default::default(),
            };
            for r in ws.store().runs_for_room(id)? {
                let Some(pid) = r.pid.and_then(|p| u32::try_from(p).ok()) else {
                    continue;
                };
                if r.state.is_terminal() {
                    continue;
                }
                if r.console {
                    runs.consoles.insert(pid);
                } else {
                    runs.agents.insert(pid);
                }
            }
            (ws.room_dir(id), runs)
        };
        // Reading /proc happens without the workspace lock.
        Ok(Json(ports::room_ports(&dir, &runs)))
    })
    .await
}

async fn launch(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(body): Json<Launch>,
) -> Result<(StatusCode, Json<RunDto>), ApiError> {
    blocking(&state, move |inner| launch_blocking(inner, id, body)).await
}

/// Resolves the tool, anchor, scope and session for a launch request, builds
/// the native command and hands it to the supervisor.
fn launch_blocking(
    inner: &StateInner,
    id: u64,
    body: Launch,
) -> Result<(StatusCode, Json<RunDto>), ApiError> {
    let room = room_id(id)?;
    let size = TermSize::new(body.rows, body.cols)?;
    let ws = inner.workspace();
    let record = ws.room(room)?;

    // New session, or the exact session to resume.
    let resume = match body.resume_session.as_deref() {
        Some(raw) => {
            let sid: SessionId = raw
                .parse()
                .map_err(|e: atreon_core::IdError| ApiError::invalid(e.to_string()))?;
            let session = ws
                .store()
                .session(sid)?
                .filter(|s| s.room_id == room)
                .ok_or_else(|| {
                    ApiError::new(
                        StatusCode::NOT_FOUND,
                        "not_found",
                        "no such session in this room",
                    )
                })?;
            if session.tool != body.tool {
                return Err(ApiError::invalid(format!(
                    "session {sid} belongs to {}, not {}",
                    session.tool, body.tool
                )));
            }
            Some(session)
        }
        None => None,
    };
    let anchor = match (&resume, body.anchor.as_deref()) {
        (Some(s), None) => s.anchor_repo.clone(),
        (Some(s), Some(a)) if s.anchor_repo.as_str() == a => s.anchor_repo.clone(),
        (Some(s), Some(_)) => {
            return Err(ApiError::invalid(format!(
                "a resumed session keeps its anchor ({})",
                s.anchor_repo
            )));
        }
        (None, Some(a)) => repo_id(a)?,
        (None, None) => return Err(ApiError::invalid("anchor is required")),
    };
    let scope = match (&resume, body.scope.as_deref()) {
        (Some(s), None) => s.scope,
        (Some(s), Some(raw)) if s.scope.as_str() == raw => s.scope,
        (Some(s), Some(_)) => {
            return Err(ApiError::invalid(format!(
                "a resumed session keeps its scope ({})",
                s.scope
            )));
        }
        (None, raw) => parse_scope(raw)?,
    };

    // The anchor and, for a room-wide scope, every other worktree are
    // verified against the registry and Git before use.
    let cwd = ws.launch_dir(room, &anchor)?;
    let extra_dirs = match scope {
        SessionScope::Anchor => Vec::new(),
        SessionScope::Room => record
            .members
            .iter()
            .filter(|m| m.repo_id != anchor)
            .map(|m| ws.launch_dir(room, &m.repo_id))
            .collect::<Result<Vec<_>, _>>()?,
    };

    // A confirmed handoff becomes the first message of the new session, or
    // of the resumed one (only tools with exact-ID resume get this far).
    let initial = match body.handoff_prompt.as_deref() {
        Some(confirmed) => Some(findings::confirmed_handoff(
            &ws,
            room,
            &body.tool,
            &anchor,
            scope,
            body.handoff_describe_repositories,
            confirmed,
        )?),
        None => None,
    };
    let members: Vec<RepoId> = record.members.iter().map(|m| m.repo_id.clone()).collect();
    let append_system = match &inner.tools.agent_cli {
        Some(cli) if body.agent_instructions && record.pre_room => Some(
            atreon_findings::pre_room_instructions(&cli.program, &record.dir, &members),
        ),
        Some(cli)
            if body.agent_instructions
                && matches!(
                    body.tool.as_str(),
                    atreon_adapters::CLAUDE_CODE | atreon_adapters::CODEX
                ) =>
        {
            let template = settings::Settings::load(&ws.root().data_dir())?
                .agent_instructions
                .unwrap_or_else(atreon_findings::default_instructions);
            let scripts_due = match scope {
                SessionScope::Anchor => ws.scripts_due(room, std::slice::from_ref(&anchor)),
                SessionScope::Room => ws.scripts_due(room, &members),
            };
            // Azure DevOps is taught by the global `atreon-azure` skill.
            Some(atreon_findings::agent_instructions(
                &cli.program,
                &record.dir,
                &members,
                &scripts_due,
                &template,
            ))
        }
        _ => None,
    };
    let prompts = Prompts {
        append_system,
        initial,
    };

    let (mut command, native_session_id) = match body.tool.as_str() {
        atreon_adapters::SHELL => {
            if resume.is_some() {
                return Err(ApiError::invalid("the shell has no conversation to resume"));
            }
            let mode = SessionMode::New {
                native_id: String::new(),
            };
            (
                inner
                    .tools
                    .shell
                    .command(&mode, &prompts)
                    .map_err(adapter_error)?,
                None,
            )
        }
        atreon_adapters::CLAUDE_CODE => {
            let claude = inner.claude().map_err(|why| {
                ApiError::new(StatusCode::CONFLICT, "tool_unavailable", why.clone())
            })?;
            // Re-detect so the version that actually runs is recorded.
            let claude = claude.refresh().map_err(adapter_error)?;
            match &resume {
                Some(session) => {
                    let native_id = session.native_session_id.clone().ok_or_else(|| {
                        ApiError::new(
                            StatusCode::CONFLICT,
                            "conflict",
                            "this session has no recorded native ID to resume",
                        )
                    })?;
                    (
                        claude
                            .command(&SessionMode::Resume { native_id }, &extra_dirs, &prompts)
                            .map_err(adapter_error)?,
                        None,
                    )
                }
                None => {
                    let native_id = ClaudeCode::new_session_id();
                    (
                        claude
                            .command(
                                &SessionMode::New {
                                    native_id: native_id.clone(),
                                },
                                &extra_dirs,
                                &prompts,
                            )
                            .map_err(adapter_error)?,
                        Some(native_id),
                    )
                }
            }
        }
        atreon_adapters::CODEX => {
            let codex = inner.codex().map_err(|why| {
                ApiError::new(StatusCode::CONFLICT, "tool_unavailable", why.clone())
            })?;
            // Re-detect so the version that actually runs is recorded.
            let codex = codex.refresh().map_err(adapter_error)?;
            // The native ID of a new Codex session is linked afterwards
            // from Codex's session files (see `sessions::link_native`).
            let mode = match &resume {
                Some(session) => SessionMode::Resume {
                    native_id: session.native_session_id.clone().ok_or_else(|| {
                        ApiError::new(
                            StatusCode::CONFLICT,
                            "conflict",
                            "this Codex session has not been linked to its conversation yet; \
                             send a first message in it, or start a new session",
                        )
                    })?,
                },
                None => SessionMode::New {
                    native_id: String::new(),
                },
            };
            (
                codex
                    .command(&mode, &extra_dirs, &prompts)
                    .map_err(adapter_error)?,
                None,
            )
        }
        atreon_adapters::OPENCODE => {
            let opencode = inner.opencode().map_err(|why| {
                ApiError::new(StatusCode::CONFLICT, "tool_unavailable", why.clone())
            })?;
            let opencode = opencode.refresh().map_err(adapter_error)?;
            // Like Codex, a new session's native ID is linked afterwards.
            let mode = match &resume {
                Some(session) => SessionMode::Resume {
                    native_id: session.native_session_id.clone().ok_or_else(|| {
                        ApiError::new(
                            StatusCode::CONFLICT,
                            "conflict",
                            "this OpenCode session has not been linked to its conversation \
                             yet; send a first message in it, or start a new session",
                        )
                    })?,
                },
                None => SessionMode::New {
                    native_id: String::new(),
                },
            };
            (
                opencode
                    .command(&mode, &extra_dirs, &prompts)
                    .map_err(adapter_error)?,
                None,
            )
        }
        other => {
            return Err(ApiError::invalid(format!(
                "unsupported tool {other:?}; available: {}, {}, {}, {}",
                atreon_adapters::CLAUDE_CODE,
                atreon_adapters::CODEX,
                atreon_adapters::OPENCODE,
                atreon_adapters::SHELL
            )));
        }
    };

    // Lets `atreon finding` and `atreon plan` find this instance from the
    // agent, and record which tool saved a plan change.
    if let Some(cli) = &inner.tools.agent_cli {
        command
            .env
            .push(("ATREON_CONFIG".into(), cli.config.clone().into_os_string()));
        command
            .env
            .push(("ATREON_TOOL".into(), body.tool.clone().into()));
        command.env.extend(browser_env(cli));
    }

    let launched = inner.supervisor.launch(LaunchRequest {
        room,
        tool: body.tool.clone(),
        anchor,
        scope,
        session: resume.as_ref().map(|s| s.id),
        native_session_id,
        tool_version: command.version.clone(),
        idempotency_key: body.idempotency_key,
        program: command.program,
        args: command.args,
        cwd,
        env: command.env,
        size,
        console: false,
    })?;
    let run = ws
        .store()
        .run(launched.run_id())?
        .ok_or_else(|| ApiError::internal("launched run is not recorded"))?;
    let status = match launched {
        Launched::Started(_) => StatusCode::CREATED,
        Launched::Existing(_) => StatusCode::OK,
    };
    Ok((status, Json(RunDto::detailed(run, ws.store()))))
}

/// `BROWSER` for a run: `<atreon> open-url`, so a tool that opens a link
/// hands it to the operator's browser instead of failing on the server.
/// Tools split `BROWSER` on `:` (several browsers) and on whitespace (the
/// command and its arguments), so a path with either is not offered.
fn browser_env(cli: &AgentCli) -> Option<(std::ffi::OsString, std::ffi::OsString)> {
    let program = cli.program.to_str()?;
    if !cli.program.is_absolute() || program.contains(':') || program.contains(char::is_whitespace)
    {
        return None;
    }
    Some(("BROWSER".into(), format!("{program} open-url").into()))
}

async fn open_console(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(body): Json<OpenConsole>,
) -> Result<(StatusCode, Json<RunDto>), ApiError> {
    blocking(&state, move |inner| open_console_blocking(inner, id, body)).await
}

/// Starts the room's console: the login shell in one verified room
/// worktree, recorded as its own session. It runs beside the agent run; a
/// room has at most one of each.
fn open_console_blocking(
    inner: &StateInner,
    id: u64,
    body: OpenConsole,
) -> Result<(StatusCode, Json<RunDto>), ApiError> {
    let room = room_id(id)?;
    let size = TermSize::new(body.rows, body.cols)?;
    let anchor = repo_id(&body.anchor)?;
    let ws = inner.workspace();
    let cwd = ws.launch_dir(room, &anchor)?;
    let mode = SessionMode::New {
        native_id: String::new(),
    };
    let mut command = inner
        .tools
        .shell
        .command(&mode, &Prompts::default())
        .map_err(adapter_error)?;
    if let Some(cli) = &inner.tools.agent_cli {
        command
            .env
            .push(("ATREON_CONFIG".into(), cli.config.clone().into_os_string()));
        command.env.extend(browser_env(cli));
    }
    let launched = inner.supervisor.launch(LaunchRequest {
        room,
        tool: atreon_adapters::SHELL.into(),
        anchor,
        scope: SessionScope::Anchor,
        session: None,
        native_session_id: None,
        tool_version: command.version.clone(),
        idempotency_key: body.idempotency_key,
        program: command.program,
        args: command.args,
        cwd,
        env: command.env,
        size,
        console: true,
    })?;
    let run = ws
        .store()
        .run(launched.run_id())?
        .ok_or_else(|| ApiError::internal("launched run is not recorded"))?;
    let status = match launched {
        Launched::Started(_) => StatusCode::CREATED,
        Launched::Existing(_) => StatusCode::OK,
    };
    Ok((status, Json(RunDto::detailed(run, ws.store()))))
}

fn adapter_error(e: atreon_adapters::AdapterError) -> ApiError {
    match e {
        atreon_adapters::AdapterError::Unsupported { .. }
        | atreon_adapters::AdapterError::InvalidPrompt { .. } => ApiError::invalid(e.to_string()),
        _ => ApiError::new(StatusCode::CONFLICT, "tool_unavailable", e.to_string()),
    }
}

/// The global skills each agent can see, read from their folders.
async fn list_skills(State(state): State<AppState>) -> Result<Json<SkillsDto>, ApiError> {
    blocking(&state, |inner| {
        let home = &inner.tools.home;
        let roots = atreon_adapters::skill_roots(home, inner.tools.config_home.as_deref());
        let skills = atreon_adapters::scan_skills(home, &roots);
        Ok(Json(SkillsDto {
            roots: roots
                .into_iter()
                .map(|r| SkillRootDto {
                    path: r.display,
                    tools: r.tools,
                    exists: r.exists,
                })
                .collect(),
            skills: skills
                .into_iter()
                .map(|s| SkillDto {
                    name: s.name,
                    description: s.description,
                    locations: s.locations,
                    tools: s.tools,
                    problems: s.problems,
                })
                .collect(),
        }))
    })
    .await
}

/// Writes a new skill to the folders of the agents the operator chose.
/// Never replaces an existing skill.
async fn create_skill(
    State(state): State<AppState>,
    Json(body): Json<CreateSkill>,
) -> Result<(StatusCode, Json<CreatedSkillDto>), ApiError> {
    blocking(&state, move |inner| {
        let skill = atreon_adapters::NewSkill {
            name: body.name.trim(),
            description: &body.description,
            body: &body.body,
            tools: &body.tools,
        };
        let locations = atreon_adapters::add_skill(
            &inner.tools.home,
            inner.tools.config_home.as_deref(),
            &skill,
        )
        .map_err(skill_error)?;
        Ok((StatusCode::CREATED, Json(CreatedSkillDto { locations })))
    })
    .await
}

/// One skill with every copy, to edit it.
async fn get_skill(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<SkillDetailDto>, ApiError> {
    blocking(&state, move |inner| {
        let detail = atreon_adapters::read_skill(
            &inner.tools.home,
            inner.tools.config_home.as_deref(),
            &name,
        )
        .map_err(skill_error)?;
        Ok(Json(detail.into()))
    })
    .await
}

/// Saves a skill's description and instructions in every copy, and gives
/// it to the chosen agents only. Refused if a copy changed since it was
/// opened.
async fn update_skill(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<UpdateSkill>,
) -> Result<Json<SkillChangeDto>, ApiError> {
    blocking(&state, move |inner| {
        let update = atreon_adapters::SkillUpdate {
            description: &body.description,
            body: &body.body,
            tools: &body.tools,
            version: &body.version,
        };
        let change = atreon_adapters::update_skill(
            &inner.tools.home,
            inner.tools.config_home.as_deref(),
            &name,
            &update,
        )
        .map_err(skill_error)?;
        Ok(Json(change.into()))
    })
    .await
}

/// Deletes every copy of a skill in the service user's home. Refused if a
/// copy changed since the operator confirmed.
async fn delete_skill(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<DeleteSkill>,
) -> Result<Json<SkillChangeDto>, ApiError> {
    blocking(&state, move |inner| {
        let change = atreon_adapters::delete_skill(
            &inner.tools.home,
            inner.tools.config_home.as_deref(),
            &name,
            &body.version,
        )
        .map_err(skill_error)?;
        Ok(Json(change.into()))
    })
    .await
}

pub(crate) fn skill_error(e: atreon_adapters::SkillError) -> ApiError {
    use atreon_adapters::SkillError;
    match e {
        SkillError::Invalid(_) => ApiError::invalid(e.to_string()),
        SkillError::Exists { .. } | SkillError::Changed(_) => {
            ApiError::new(StatusCode::CONFLICT, "conflict", e.to_string())
        }
        SkillError::NotFound(_) => ApiError::new(StatusCode::NOT_FOUND, "not_found", e.to_string()),
        SkillError::Io { .. } => ApiError::internal(e.to_string()),
    }
}

/// The native sign-in command of an installed agent.
fn sign_in_command(
    inner: &StateInner,
    name: &str,
) -> Result<atreon_adapters::LaunchCommand, ApiError> {
    let unavailable =
        |why: &String| ApiError::new(StatusCode::CONFLICT, "tool_unavailable", why.clone());
    match name {
        atreon_adapters::CLAUDE_CODE => match &inner.claude() {
            Ok(c) => Ok(c.sign_in_command()),
            Err(why) => Err(unavailable(why)),
        },
        atreon_adapters::CODEX => match &inner.codex() {
            Ok(c) => Ok(c.sign_in_command()),
            Err(why) => Err(unavailable(why)),
        },
        atreon_adapters::OPENCODE => match &inner.opencode() {
            Ok(o) => Ok(o.sign_in_command()),
            Err(why) => Err(unavailable(why)),
        },
        _ => Err(ApiError::not_found(format!("no agent named {name:?}"))),
    }
}

fn sign_in_dto(inner: &StateInner, name: &str) -> Result<SignInDto, ApiError> {
    let (run, outcome) = inner
        .supervisor
        .sign_in_status(name)
        .ok_or_else(|| ApiError::not_found(format!("no sign-in for {name}")))?;
    Ok(SignInDto {
        tool: name.to_owned(),
        run: run.to_string(),
        running: outcome.is_none(),
        exit_code: outcome.and_then(|o| o.exit_code),
    })
}

/// Starts an agent's native sign-in in a terminal of its own, in the
/// service user's home and outside any room. The agent writes its
/// credentials itself; the hub never reads them. Returns the running one
/// if there is one.
async fn start_sign_in(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<StartSignIn>,
) -> Result<(StatusCode, Json<SignInDto>), ApiError> {
    blocking(&state, move |inner| {
        let size = TermSize::new(body.rows, body.cols)?;
        let command = sign_in_command(inner, &name)?;
        let launched = inner.supervisor.sign_in(SignInRequest {
            tool: name.clone(),
            program: command.program,
            args: command.args,
            cwd: inner.tools.home.clone(),
            env: command.env,
            size,
        })?;
        let status = match launched {
            Launched::Started(_) => StatusCode::CREATED,
            Launched::Existing(_) => StatusCode::OK,
        };
        Ok((status, Json(sign_in_dto(inner, &name)?)))
    })
    .await
}

async fn get_sign_in(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<SignInDto>, ApiError> {
    blocking(&state, move |inner| Ok(Json(sign_in_dto(inner, &name)?))).await
}

async fn stop_sign_in(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<SignInDto>, ApiError> {
    blocking(&state, move |inner| {
        inner.supervisor.stop_sign_in(&name)?;
        Ok(Json(sign_in_dto(inner, &name)?))
    })
    .await
}

/// The terminal slot of an install, apart from the agent's sign-in.
fn install_slot(name: &str) -> String {
    format!("install:{name}")
}

fn install_dto(inner: &StateInner, name: &str) -> Result<SignInDto, ApiError> {
    let (run, outcome) = inner
        .supervisor
        .sign_in_status(&install_slot(name))
        .ok_or_else(|| ApiError::not_found(format!("no install for {name}")))?;
    Ok(SignInDto {
        tool: name.to_owned(),
        run: run.to_string(),
        running: outcome.is_none(),
        exit_code: outcome.and_then(|o| o.exit_code),
    })
}

/// Runs a tool's official installer for the service user, in a terminal of
/// its own like a sign-in. Refused when the tool is already available.
async fn start_install(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<StartSignIn>,
) -> Result<(StatusCode, Json<SignInDto>), ApiError> {
    blocking(&state, move |inner| {
        let size = TermSize::new(body.rows, body.cols)?;
        let unknown = || ApiError::not_found(format!("no installer for {name:?}"));
        let installer = atreon_adapters::Installer::for_tool(&name).ok_or_else(unknown)?;
        let installed = match name.as_str() {
            atreon_adapters::CLAUDE_CODE => inner.claude().is_ok(),
            atreon_adapters::CODEX => inner.codex().is_ok(),
            atreon_adapters::OPENCODE => inner.opencode().is_ok(),
            atreon_adapters::GOOGLE_CHROME => inner.devices.installed(),
            _ => return Err(unknown()),
        };
        let slot = install_slot(&name);
        let running = inner
            .supervisor
            .sign_in_status(&slot)
            .is_some_and(|(_, outcome)| outcome.is_none());
        if installed && !running {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "already_installed",
                format!("{name} is already installed; it updates itself or with its own command"),
            ));
        }
        if name == atreon_adapters::GOOGLE_CHROME
            && !running
            && let Some(why) = atreon_adapters::chrome_unsupported()
        {
            return Err(ApiError::new(StatusCode::CONFLICT, "unsupported", why));
        }
        let command = installer.command(&inner.tools.home);
        let launched = inner.supervisor.sign_in(SignInRequest {
            tool: slot,
            program: command.program,
            args: command.args,
            cwd: inner.tools.home.clone(),
            env: command.env,
            size,
        })?;
        let status = match launched {
            Launched::Started(_) => StatusCode::CREATED,
            Launched::Existing(_) => StatusCode::OK,
        };
        Ok((status, Json(install_dto(inner, &name)?)))
    })
    .await
}

async fn get_install(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<SignInDto>, ApiError> {
    blocking(&state, move |inner| Ok(Json(install_dto(inner, &name)?))).await
}

async fn stop_install(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<SignInDto>, ApiError> {
    blocking(&state, move |inner| {
        inner.supervisor.stop_sign_in(&install_slot(&name))?;
        Ok(Json(install_dto(inner, &name)?))
    })
    .await
}

async fn list_tools(State(state): State<AppState>) -> Result<Json<Vec<ToolDto>>, ApiError> {
    blocking(&state, |inner| {
        let claude = match &inner.claude() {
            // Re-detect so the reported version and credentials are current.
            Ok(c) => match c.refresh() {
                Ok(fresh) => fresh.status(),
                Err(e) => unavailable(atreon_adapters::CLAUDE_CODE, e.to_string()),
            },
            Err(why) => unavailable(atreon_adapters::CLAUDE_CODE, why.clone()),
        };
        let codex = match &inner.codex() {
            Ok(c) => match c.refresh() {
                Ok(fresh) => fresh.status(),
                Err(e) => unavailable(atreon_adapters::CODEX, e.to_string()),
            },
            Err(why) => unavailable(atreon_adapters::CODEX, why.clone()),
        };
        let opencode = match &inner.opencode() {
            Ok(o) => match o.refresh() {
                Ok(fresh) => fresh.status(),
                Err(e) => unavailable(atreon_adapters::OPENCODE, e.to_string()),
            },
            Err(why) => unavailable(atreon_adapters::OPENCODE, why.clone()),
        };
        Ok(Json(vec![
            claude.into(),
            codex.into(),
            opencode.into(),
            inner.tools.shell.status().into(),
        ]))
    })
    .await
}

fn unavailable(name: &'static str, problem: String) -> atreon_adapters::ToolStatus {
    atreon_adapters::ToolStatus {
        name,
        available: false,
        program: None,
        version: None,
        tested: false,
        credentials_found: None,
        supports_resume: false,
        supports_extra_dirs: false,
        supports_initial_prompt: false,
        supports_system_prompt: false,
        problem: Some(problem),
    }
}

async fn list_sessions(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<Vec<SessionDto>>, ApiError> {
    blocking(&state, move |inner| {
        let room = room_id(id)?;
        let ws = inner.workspace();
        ws.room(room)?;
        let runs = ws.store().runs_for_room(room)?;
        let sessions = ws.store().sessions_for_room(room)?;
        let out = sessions
            .into_iter()
            .map(|s| {
                let mine: Vec<_> = runs.iter().filter(|r| r.session_id == s.id).collect();
                SessionDto {
                    id: s.id.to_string(),
                    tool: s.tool,
                    anchor_repo: s.anchor_repo.to_string(),
                    scope: s.scope.to_string(),
                    native_session_id: s.native_session_id,
                    created_at: s.created_at,
                    runs: mine.len(),
                    // Runs are ordered newest first.
                    last_run: mine.first().map(|r| (*r).clone().into()),
                }
            })
            .collect();
        Ok(Json(out))
    })
    .await
}

/// The title each agent gave its conversations in this room, by session
/// ID, read from the agents' own records (see each adapter). Separate from
/// the session list because OpenCode is asked with a command. Sessions
/// without a title are left out.
async fn session_titles(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<std::collections::BTreeMap<String, String>>, ApiError> {
    blocking(&state, move |inner| {
        let room = room_id(id)?;
        // Read the catalog under the lock, the agents' records without it.
        let linked: Vec<_> = {
            let ws = inner.workspace();
            ws.room(room)?;
            ws.store()
                .sessions_for_room(room)?
                .into_iter()
                .filter_map(|s| {
                    let native = s.native_session_id?;
                    let cwd = ws.worktree_path(room, &s.anchor_repo);
                    Some((s.id.to_string(), s.tool, native, cwd, s.created_at))
                })
                .collect()
        };
        let (claude, codex, opencode) = (inner.claude(), inner.codex(), inner.opencode());
        let mut opencode_dirs: std::collections::BTreeMap<
            std::path::PathBuf,
            Vec<(String, String)>,
        > = Default::default();
        let mut out = std::collections::BTreeMap::new();
        for (session, tool, native, cwd, created_at) in linked {
            let title = match tool.as_str() {
                atreon_adapters::CLAUDE_CODE => claude
                    .as_ref()
                    .ok()
                    .and_then(|c| c.conversation_title(&native)),
                atreon_adapters::CODEX => codex.as_ref().ok().and_then(|c| {
                    let started = time::OffsetDateTime::parse(
                        &created_at,
                        &time::format_description::well_known::Rfc3339,
                    )
                    .ok()?;
                    c.conversation_title(&native, started)
                }),
                atreon_adapters::OPENCODE => opencode.as_ref().ok().and_then(|oc| {
                    let titles = opencode_dirs
                        .entry(cwd.clone())
                        .or_insert_with(|| oc.conversation_titles(&cwd));
                    titles
                        .iter()
                        .find(|(id, _)| *id == native)
                        .map(|(_, t)| t.clone())
                }),
                _ => None,
            };
            if let Some(title) = title {
                out.insert(session, title);
            }
        }
        Ok(Json(out))
    })
    .await
}

async fn get_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RunDto>, ApiError> {
    blocking(&state, move |inner| {
        let id = run_id(&id)?;
        let ws = inner.workspace();
        let record = ws
            .store()
            .run(id)?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "not_found", "no such run"))?;
        Ok(Json(RunDto::detailed(record, ws.store())))
    })
    .await
}

/// The operator opened or interacted with a run's view: its finished work
/// no longer waits for review. Only changes the activity shown.
async fn run_seen(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    blocking(&state, move |inner| {
        inner.supervisor.mark_seen(run_id(&id)?)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

async fn stop_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RunDto>, ApiError> {
    blocking(&state, move |inner| {
        let id = run_id(&id)?;
        inner.supervisor.stop(id)?;
        let record = inner
            .workspace()
            .store()
            .run(id)?
            .ok_or_else(|| ApiError::internal("stopped run is not recorded"))?;
        Ok(Json(record.into()))
    })
    .await
}

#[cfg(test)]
mod browser_tests {
    use super::*;

    fn cli(program: &str) -> AgentCli {
        AgentCli {
            program: PathBuf::from(program),
            config: PathBuf::from("/etc/atreon.toml"),
        }
    }

    #[test]
    fn browser_is_the_open_url_command() {
        assert_eq!(
            browser_env(&cli("/home/u/.local/bin/atreon")),
            Some((
                "BROWSER".into(),
                "/home/u/.local/bin/atreon open-url".into()
            ))
        );
    }

    #[test]
    fn paths_tools_would_split_are_not_offered() {
        for bad in [
            "/opt/my tools/atreon",
            "/a:b/atreon",
            "/usr/bin/atreon (deleted)",
            "atreon",
        ] {
            assert_eq!(browser_env(&cli(bad)), None, "{bad}");
        }
    }
}
