//! Integrations: Azure DevOps settings and the work items linked to rooms.
//!
//! Azure calls run on the blocking pool without holding the workspace lock.

use atreon_azure::{AzureError, Client, RoomLinks, Settings, SettingsStatus, Snapshot};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use crate::devices::{self, DeviceSimulatorDto};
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
    azure_devops: Option<AzureDto>,
    device_simulator: DeviceSimulatorDto,
    room_browser: DeviceSimulatorDto,
}

#[derive(Serialize)]
pub(crate) struct AzureDto {
    #[serde(flatten)]
    status: SettingsStatus,
    /// Folders of the `atreon-azure` skill the hub wrote; empty when it is
    /// not installed.
    skill_locations: Vec<String>,
    /// Why the skill could not be written by this save.
    #[serde(skip_serializing_if = "Option::is_none")]
    skill_error: Option<String>,
}

fn skill_locations(inner: &StateInner) -> Vec<String> {
    atreon_adapters::managed_skill_locations(
        &inner.tools.home,
        inner.tools.config_home.as_deref(),
        atreon_azure::SKILL_NAME,
    )
}

/// Writes or rewrites the global `atreon-azure` skill, which teaches every
/// agent the `atreon azure` commands.
fn install_skill(inner: &StateInner) -> Result<Vec<String>, String> {
    let Some(cli) = &inner.tools.agent_cli else {
        return Err("the atreon command is not available to agents on this instance".into());
    };
    let body = atreon_azure::skill_body(&cli.program);
    atreon_adapters::install_managed_skill(
        &inner.tools.home,
        inner.tools.config_home.as_deref(),
        &atreon_adapters::ManagedSkill {
            name: atreon_azure::SKILL_NAME,
            description: atreon_azure::SKILL_DESCRIPTION,
            body: &body,
        },
    )
    .map_err(|e| e.to_string())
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
            device_simulator: devices::status(inner),
            room_browser: devices::browser_status(inner),
            azure_devops: Settings::load(&data_dir(inner))?.map(|s| AzureDto {
                status: s.status(),
                skill_locations: skill_locations(inner),
                skill_error: None,
            }),
        }))
    })
    .await
}

pub(crate) async fn save_azure(
    State(state): State<AppState>,
    Json(body): Json<AzureSettingsBody>,
) -> Result<Json<AzureDto>, ApiError> {
    blocking(&state, move |inner| {
        let settings = settings_from(inner, body)?;
        settings.save(&data_dir(inner))?;
        // The connection is saved even when the skill cannot be written.
        let (skill_locations, skill_error) = match install_skill(inner) {
            Ok(locations) => (locations, None),
            Err(e) => (skill_locations(inner), Some(e)),
        };
        Ok(Json(AzureDto {
            status: settings.status(),
            skill_locations,
            skill_error,
        }))
    })
    .await
}

pub(crate) async fn remove_azure(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    blocking(&state, |inner| {
        Settings::remove(&data_dir(inner))?;
        // Only the copies the hub wrote; a skill of the operator's stays.
        atreon_adapters::remove_managed_skill(
            &inner.tools.home,
            inner.tools.config_home.as_deref(),
            atreon_azure::SKILL_NAME,
        )
        .map_err(|e| ApiError::internal(e.to_string()))?;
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
) -> Result<Json<RoomLinks>, ApiError> {
    blocking(&state, move |inner| {
        Ok(Json(RoomLinks::load(&room_private_dir(inner, id)?)?))
    })
    .await
}

/// Adds a link (or reads an already linked item again); other links stay.
pub(crate) async fn link(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(body): Json<LinkBody>,
) -> Result<Json<RoomLinks>, ApiError> {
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
        let mut links = RoomLinks::load(&dir)?;
        links.put(snapshot)?;
        links.save(&dir)?;
        Ok(Json(links))
    })
    .await
}

/// Reads every linked work item again.
pub(crate) async fn refresh(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<RoomLinks>, ApiError> {
    blocking(&state, move |inner| {
        let dir = room_private_dir(inner, id)?;
        let mut links = RoomLinks::load(&dir)?;
        if links.links.is_empty() {
            return Err(ApiError::not_found(
                "this room has no linked work item".into(),
            ));
        }
        let settings = Settings::require(&data_dir(inner))?;
        let client = Client::new(&settings)?;
        let roots: Vec<(u32, bool)> = links.links.iter().map(|l| (l.root, l.tree)).collect();
        for (root, tree) in roots {
            links.put(Snapshot::fetch(
                &client,
                &settings.organization,
                &settings.project,
                root,
                tree,
            )?)?;
        }
        links.save(&dir)?;
        Ok(Json(links))
    })
    .await
}

/// Removes one link; nothing changes in Azure DevOps.
pub(crate) async fn unlink(
    State(state): State<AppState>,
    Path((id, item)): Path<(u64, u32)>,
) -> Result<Json<RoomLinks>, ApiError> {
    blocking(&state, move |inner| {
        let dir = room_private_dir(inner, id)?;
        let mut links = RoomLinks::load(&dir)?;
        if !links.remove(item) {
            return Err(ApiError::not_found(format!(
                "work item #{item} is not linked to this room"
            )));
        }
        links.save(&dir)?;
        Ok(Json(links))
    })
    .await
}
