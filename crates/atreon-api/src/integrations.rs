//! Integrations: Azure DevOps settings and the work items linked to rooms.
//!
//! Azure calls run on the blocking pool without holding the workspace lock.

use atreon_azure::{AzureError, Client, Settings, SettingsStatus, Snapshot};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use crate::routes::{blocking, room_id};
use crate::state::StateInner;
use crate::{ApiError, AppState};

impl From<AzureError> for ApiError {
    fn from(e: AzureError) -> Self {
        let message = e.to_string();
        match e {
            AzureError::NotConfigured => {
                ApiError::new(StatusCode::CONFLICT, "not_configured", message)
            }
            AzureError::Invalid(_) => ApiError::invalid(message),
            AzureError::Unauthorized => {
                ApiError::new(StatusCode::BAD_GATEWAY, "azure_unauthorized", message)
            }
            AzureError::Http(_) | AzureError::Network(_) | AzureError::Parse(_) => {
                ApiError::new(StatusCode::BAD_GATEWAY, "azure_error", message)
            }
            AzureError::Io { .. } => ApiError::internal(message),
        }
    }
}

#[derive(Serialize)]
pub(crate) struct IntegrationsDto {
    /// `None` when Azure DevOps is not set up.
    azure_devops: Option<SettingsStatus>,
}

#[derive(Deserialize)]
pub(crate) struct AzureSettingsBody {
    organization: String,
    project: String,
    /// Leave out to keep the saved token.
    #[serde(default)]
    pat: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct TestDto {
    work_item_types: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct LinkBody {
    id: u32,
    #[serde(default)]
    tree: bool,
}

fn data_dir(inner: &StateInner) -> std::path::PathBuf {
    inner.workspace().root().data_dir()
}

/// The body merged with the saved token when it leaves the token out.
fn settings_from(inner: &StateInner, body: AzureSettingsBody) -> Result<Settings, ApiError> {
    let pat = match body
        .pat
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
    {
        Some(pat) => pat,
        None => Settings::load(&data_dir(inner))?
            .map(|s| s.pat)
            .ok_or_else(|| ApiError::invalid("enter a personal access token"))?,
    };
    let settings = Settings {
        organization: Settings::normalize_organization(&body.organization),
        project: body.project.trim().to_owned(),
        pat,
    };
    settings.validate()?;
    Ok(settings)
}

pub(crate) async fn list(State(state): State<AppState>) -> Result<Json<IntegrationsDto>, ApiError> {
    blocking(&state, |inner| {
        Ok(Json(IntegrationsDto {
            azure_devops: Settings::load(&data_dir(inner))?.map(|s| s.status()),
        }))
    })
    .await
}

pub(crate) async fn save_azure(
    State(state): State<AppState>,
    Json(body): Json<AzureSettingsBody>,
) -> Result<Json<SettingsStatus>, ApiError> {
    blocking(&state, move |inner| {
        let settings = settings_from(inner, body)?;
        settings.save(&data_dir(inner))?;
        Ok(Json(settings.status()))
    })
    .await
}

pub(crate) async fn remove_azure(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    blocking(&state, |inner| {
        Settings::remove(&data_dir(inner))?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

/// Tests the given values (the saved token when the body leaves it out)
/// without saving them.
pub(crate) async fn test_azure(
    State(state): State<AppState>,
    Json(body): Json<AzureSettingsBody>,
) -> Result<Json<TestDto>, ApiError> {
    blocking(&state, move |inner| {
        let settings = settings_from(inner, body)?;
        let work_item_types = Client::new(&settings)?.check()?;
        Ok(Json(TestDto { work_item_types }))
    })
    .await
}

/// The room's `.atreon/` directory, after checking the room exists.
fn room_private_dir(inner: &StateInner, id: u64) -> Result<std::path::PathBuf, ApiError> {
    let room = room_id(id)?;
    let ws = inner.workspace();
    ws.room(room)?;
    Ok(ws.private_dir(room))
}

pub(crate) async fn room_azure(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<Option<Snapshot>>, ApiError> {
    blocking(&state, move |inner| {
        Ok(Json(Snapshot::load(&room_private_dir(inner, id)?)?))
    })
    .await
}

pub(crate) async fn link(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(body): Json<LinkBody>,
) -> Result<Json<Snapshot>, ApiError> {
    blocking(&state, move |inner| {
        let dir = room_private_dir(inner, id)?;
        let settings = Settings::require(&data_dir(inner))?;
        let client = Client::new(&settings)?;
        let snapshot = Snapshot::fetch(
            &client,
            &settings.organization,
            &settings.project,
            body.id,
            body.tree,
        )?;
        snapshot.save(&dir)?;
        Ok(Json(snapshot))
    })
    .await
}

pub(crate) async fn refresh(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<Snapshot>, ApiError> {
    blocking(&state, move |inner| {
        let dir = room_private_dir(inner, id)?;
        let old = Snapshot::load(&dir)?
            .ok_or_else(|| ApiError::not_found("this room has no linked work item".into()))?;
        let settings = Settings::require(&data_dir(inner))?;
        let client = Client::new(&settings)?;
        let snapshot = Snapshot::fetch(
            &client,
            &settings.organization,
            &settings.project,
            old.root,
            old.tree,
        )?;
        snapshot.save(&dir)?;
        Ok(Json(snapshot))
    })
    .await
}

pub(crate) async fn unlink(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<StatusCode, ApiError> {
    blocking(&state, move |inner| {
        Snapshot::remove(&room_private_dir(inner, id)?)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}
