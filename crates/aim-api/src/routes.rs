//! REST routes.

use std::path::PathBuf;

use aim_core::{RepoId, RunId, TaskId};
use aim_runtime::{LaunchRequest, Launched, TermSize};
use aim_workspace::MemberRequest;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse};
use axum::routing::{get, post};
use axum::{Json, Router, middleware};
use tower_http::services::{ServeDir, ServeFile};

use crate::dto::{
    CreateRepository, CreateTask, InstanceDto, Launch, ReleasePlanDto, RepositoryDto, RunDto,
    TaskDto,
};
use crate::state::StateInner;
use crate::{ApiError, AppState, auth, terminal};

/// Name of the only tool available before native adapters exist.
const SHELL_TOOL: &str = "shell";

pub(crate) fn router(state: AppState, web_dir: Option<PathBuf>) -> Router {
    let api = Router::new()
        .route("/instance", get(instance))
        .route(
            "/repositories",
            get(list_repositories).post(create_repository),
        )
        .route("/repositories/{id}/fetch", post(fetch_repository))
        .route("/tasks", get(list_tasks).post(create_task))
        .route("/tasks/{id}", get(get_task))
        .route("/tasks/{id}/close", post(close_task))
        .route("/tasks/{id}/reopen", post(reopen_task))
        .route("/tasks/{id}/retry", post(retry_task))
        .route("/tasks/{id}/release-plan", get(release_plan))
        .route("/tasks/{id}/release", post(release_task))
        .route("/tasks/{id}/runs", get(list_runs).post(launch))
        .route("/runs/{id}", get(get_run))
        .route("/runs/{id}/stop", post(stop_run))
        // Applies to every route above; the terminal route below
        // authenticates with its first WebSocket message instead.
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_token,
        ))
        .route("/runs/{id}/terminal", get(terminal::upgrade))
        .fallback(api_not_found);

    let app = Router::new().nest("/api/v1", api).with_state(state);
    match web_dir {
        Some(dir) => {
            let index = dir.join("index.html");
            app.fallback_service(ServeDir::new(dir).fallback(ServeFile::new(index)))
        }
        None => app.fallback(ui_not_built),
    }
}

async fn api_not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", "no such API endpoint")
}

async fn ui_not_built() -> impl IntoResponse {
    Html(
        "<!doctype html><title>AI Session Manager</title>\
         <p>The web UI is not built. Run <code>pnpm web:build</code> \
         and start the server with <code>--web-dir apps/web/dist</code>.</p>",
    )
}

/// Runs blocking work (Git, SQLite, process control) off the async threads.
async fn blocking<T, F>(state: &AppState, f: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&StateInner) -> Result<T, ApiError> + Send + 'static,
{
    let inner = state.inner.clone();
    tokio::task::spawn_blocking(move || f(&inner))
        .await
        .map_err(|e| ApiError::internal(format!("request task failed: {e}")))?
}

fn task_id(id: u64) -> Result<TaskId, ApiError> {
    TaskId::new(id).map_err(|e| ApiError::invalid(e.to_string()))
}

fn repo_id(id: &str) -> Result<RepoId, ApiError> {
    RepoId::new(id).map_err(|e| ApiError::invalid(e.to_string()))
}

fn run_id(id: &str) -> Result<RunId, ApiError> {
    id.parse()
        .map_err(|e: aim_core::IdError| ApiError::invalid(e.to_string()))
}

fn task_dto(inner: &StateInner, task: TaskId) -> Result<TaskDto, ApiError> {
    let ws = inner.workspace();
    let record = ws.task(task)?;
    let active = ws.store().active_run(task)?.map(|r| r.to_string());
    Ok(TaskDto::new(&ws, record, active))
}

// ----- instance --------------------------------------------------------------

async fn instance(State(state): State<AppState>) -> Json<InstanceDto> {
    Json(InstanceDto::from(&state.inner.instance))
}

// ----- repositories ------------------------------------------------------------

async fn list_repositories(
    State(state): State<AppState>,
) -> Result<Json<Vec<RepositoryDto>>, ApiError> {
    blocking(&state, |inner| {
        let repos = inner.workspace().repositories()?;
        Ok(Json(repos.into_iter().map(Into::into).collect()))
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
        let rec = inner
            .workspace()
            .clone_repository(id, &body.url, body.frontend)?;
        Ok((StatusCode::CREATED, Json(rec.into())))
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

// ----- tasks -------------------------------------------------------------------

async fn list_tasks(State(state): State<AppState>) -> Result<Json<Vec<TaskDto>>, ApiError> {
    blocking(&state, |inner| {
        let ws = inner.workspace();
        let mut out = Vec::new();
        for task in ws.tasks()? {
            let active = ws.store().active_run(task.id)?.map(|r| r.to_string());
            out.push(TaskDto::new(&ws, task, active));
        }
        Ok(Json(out))
    })
    .await
}

async fn create_task(
    State(state): State<AppState>,
    Json(body): Json<CreateTask>,
) -> Result<(StatusCode, Json<TaskDto>), ApiError> {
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
        let task = inner.workspace().create_task(&body.title, &members)?;
        Ok((StatusCode::CREATED, Json(task_dto(inner, task.id)?)))
    })
    .await
}

async fn get_task(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<TaskDto>, ApiError> {
    blocking(&state, move |inner| {
        Ok(Json(task_dto(inner, task_id(id)?)?))
    })
    .await
}

async fn close_task(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<TaskDto>, ApiError> {
    blocking(&state, move |inner| {
        let id = task_id(id)?;
        inner.workspace().close_task(id)?;
        Ok(Json(task_dto(inner, id)?))
    })
    .await
}

async fn reopen_task(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<TaskDto>, ApiError> {
    blocking(&state, move |inner| {
        let id = task_id(id)?;
        inner.workspace().reopen_task(id)?;
        Ok(Json(task_dto(inner, id)?))
    })
    .await
}

async fn retry_task(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<TaskDto>, ApiError> {
    blocking(&state, move |inner| {
        let id = task_id(id)?;
        inner.workspace().retry_provision(id)?;
        Ok(Json(task_dto(inner, id)?))
    })
    .await
}

async fn release_plan(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<ReleasePlanDto>, ApiError> {
    blocking(&state, move |inner| {
        let plan = inner.workspace().plan_release(task_id(id)?)?;
        Ok(Json(plan.into()))
    })
    .await
}

async fn release_task(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<TaskDto>, ApiError> {
    blocking(&state, move |inner| {
        let id = task_id(id)?;
        inner.workspace().release_task(id)?;
        Ok(Json(task_dto(inner, id)?))
    })
    .await
}

// ----- runs ----------------------------------------------------------------------

async fn list_runs(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<Vec<RunDto>>, ApiError> {
    blocking(&state, move |inner| {
        let id = task_id(id)?;
        let ws = inner.workspace();
        ws.task(id)?;
        let runs = ws.store().runs_for_task(id)?;
        Ok(Json(runs.into_iter().map(Into::into).collect()))
    })
    .await
}

async fn launch(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(body): Json<Launch>,
) -> Result<(StatusCode, Json<RunDto>), ApiError> {
    blocking(&state, move |inner| {
        let task = task_id(id)?;
        let anchor = repo_id(&body.anchor)?;
        if body.tool != SHELL_TOOL {
            return Err(ApiError::invalid(format!(
                "unsupported tool {:?}; available: {SHELL_TOOL}",
                body.tool
            )));
        }
        let size = TermSize::new(body.rows, body.cols)?;
        let ws = inner.workspace();
        let cwd = ws.launch_dir(task, &anchor)?;
        let shell = &inner.shell;
        let launched = inner.supervisor.launch(LaunchRequest {
            task,
            tool: SHELL_TOOL.into(),
            anchor,
            idempotency_key: body.idempotency_key,
            program: shell.program.clone(),
            args: shell.args.clone(),
            cwd,
            env: shell.env.clone(),
            size,
        })?;
        let record = ws
            .store()
            .run(launched.run_id())?
            .ok_or_else(|| ApiError::internal("launched run is not recorded"))?;
        let status = match launched {
            Launched::Started(_) => StatusCode::CREATED,
            Launched::Existing(_) => StatusCode::OK,
        };
        Ok((status, Json(record.into())))
    })
    .await
}

async fn get_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RunDto>, ApiError> {
    blocking(&state, move |inner| {
        let id = run_id(&id)?;
        let record = inner
            .workspace()
            .store()
            .run(id)?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "not_found", "no such run"))?;
        Ok(Json(record.into()))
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
