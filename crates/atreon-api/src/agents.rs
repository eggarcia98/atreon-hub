//! Subagents and orchestrators of each agent, edited from the Agents page.
//! The files and rules are in `atreon_adapters::agents`.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use crate::routes::blocking;
use crate::state::StateInner;
use crate::{ApiError, AppState};
use atreon_adapters::{AgentError, AgentLayout};

fn with_layout<T>(inner: &StateInner, f: impl FnOnce(&AgentLayout<'_>) -> T) -> T {
    let data_dir = inner.workspace().root().data_dir();
    let layout = AgentLayout {
        home: &inner.tools.home,
        config_home: inner.tools.config_home.as_deref(),
        data_dir: &data_dir,
    };
    f(&layout)
}

fn agent_error(e: AgentError) -> ApiError {
    match e {
        AgentError::Invalid(_) => ApiError::invalid(e.to_string()),
        AgentError::Exists { .. } | AgentError::Changed(_) => {
            ApiError::new(StatusCode::CONFLICT, "conflict", e.to_string())
        }
        AgentError::NotFound(_) => ApiError::new(StatusCode::NOT_FOUND, "not_found", e.to_string()),
        AgentError::Io { .. } => ApiError::internal(e.to_string()),
    }
}

#[derive(Serialize)]
pub(crate) struct SubagentDto {
    name: String,
    description: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    color: Option<String>,
    enabled: bool,
    default: bool,
    location: String,
    read_only: bool,
    problems: Vec<String>,
}

impl From<atreon_adapters::Subagent> for SubagentDto {
    fn from(s: atreon_adapters::Subagent) -> Self {
        Self {
            name: s.name,
            description: s.description,
            model: s.model,
            effort: s.effort,
            color: s.color,
            enabled: s.enabled,
            default: s.default,
            location: s.location,
            read_only: s.read_only,
            problems: s.problems,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct OrchestratorDto {
    enabled: bool,
    installed: bool,
    location: String,
    instructions: String,
    /// The text is the hub's suggestion, not the operator's own.
    default_text: bool,
    problems: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct AgentConfigDto {
    tool: &'static str,
    /// Folder the agent reads subagents from, as shown to the operator.
    agents_dir: String,
    /// Effort values the agent accepts; empty for a free-form variant.
    efforts: &'static [&'static str],
    orchestrator: OrchestratorDto,
    subagents: Vec<SubagentDto>,
}

#[derive(Serialize)]
pub(crate) struct AgentsConfigDto {
    agents: Vec<AgentConfigDto>,
    /// The hub's suggested orchestrator text, per agent.
    default_orchestrators: std::collections::BTreeMap<&'static str, String>,
}

fn config(layout: &AgentLayout<'_>) -> Result<AgentsConfigDto, ApiError> {
    let settings = atreon_adapters::load_agent_settings(layout).map_err(agent_error)?;
    let mut agents = Vec::new();
    let mut default_orchestrators = std::collections::BTreeMap::new();
    for tool in atreon_adapters::AGENT_TOOLS {
        let file = atreon_adapters::orchestrator_file(layout, tool).map_err(agent_error)?;
        let saved = settings.orchestrators.get(tool);
        let mut problems = file.problems;
        let enabled = saved.is_some_and(|o| o.enabled);
        if enabled && !file.installed && problems.is_empty() {
            problems.push("turned on, but the hub's instructions are not in the file".into());
        }
        agents.push(AgentConfigDto {
            tool,
            agents_dir: home_relative(&layout.agents_dir(tool), layout.home),
            efforts: atreon_adapters::effort_levels(tool),
            orchestrator: OrchestratorDto {
                enabled,
                installed: file.installed,
                location: file.location,
                instructions: settings.orchestrator_text(tool),
                default_text: saved.is_none_or(|o| o.instructions.is_none()),
                problems,
            },
            subagents: atreon_adapters::list_subagents(layout, tool)
                .map_err(agent_error)?
                .into_iter()
                .map(Into::into)
                .collect(),
        });
        default_orchestrators.insert(tool, atreon_adapters::default_orchestrator(tool));
    }
    Ok(AgentsConfigDto {
        agents,
        default_orchestrators,
    })
}

fn home_relative(path: &std::path::Path, home: &std::path::Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// Every agent's orchestrator and subagents.
pub(crate) async fn list(State(state): State<AppState>) -> Result<Json<AgentsConfigDto>, ApiError> {
    blocking(&state, |inner| with_layout(inner, config).map(Json)).await
}

#[derive(Deserialize)]
pub(crate) struct SubagentBody {
    #[serde(default)]
    name: String,
    description: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    effort: String,
    instructions: String,
    /// The version read, when editing.
    #[serde(default)]
    version: String,
}

impl SubagentBody {
    fn input(&self) -> atreon_adapters::SubagentInput<'_> {
        atreon_adapters::SubagentInput {
            description: &self.description,
            model: &self.model,
            effort: &self.effort,
            instructions: &self.instructions,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct LocationDto {
    location: String,
}

/// Writes a new subagent. Never replaces one.
pub(crate) async fn create(
    State(state): State<AppState>,
    Path(tool): Path<String>,
    Json(body): Json<SubagentBody>,
) -> Result<(StatusCode, Json<LocationDto>), ApiError> {
    blocking(&state, move |inner| {
        let location = with_layout(inner, |l| {
            atreon_adapters::add_subagent(l, &tool, body.name.trim(), &body.input())
        })
        .map_err(agent_error)?;
        Ok((StatusCode::CREATED, Json(LocationDto { location })))
    })
    .await
}

#[derive(Serialize)]
pub(crate) struct SubagentDetailDto {
    #[serde(flatten)]
    summary: SubagentDto,
    instructions: String,
    version: String,
}

/// One subagent, to edit it.
pub(crate) async fn get(
    State(state): State<AppState>,
    Path((tool, name)): Path<(String, String)>,
) -> Result<Json<SubagentDetailDto>, ApiError> {
    blocking(&state, move |inner| {
        let d = with_layout(inner, |l| atreon_adapters::read_subagent(l, &tool, &name))
            .map_err(agent_error)?;
        Ok(Json(SubagentDetailDto {
            summary: d.summary.into(),
            instructions: d.instructions,
            version: d.version,
        }))
    })
    .await
}

/// Saves a subagent. Refused if its file changed since it was opened.
pub(crate) async fn update(
    State(state): State<AppState>,
    Path((tool, name)): Path<(String, String)>,
    Json(body): Json<SubagentBody>,
) -> Result<Json<LocationDto>, ApiError> {
    blocking(&state, move |inner| {
        let location = with_layout(inner, |l| {
            atreon_adapters::update_subagent(l, &tool, &name, &body.input(), &body.version)
        })
        .map_err(agent_error)?;
        Ok(Json(LocationDto { location }))
    })
    .await
}

#[derive(Deserialize)]
pub(crate) struct VersionBody {
    version: String,
}

/// Deletes a subagent's file. Refused if it changed since it was opened.
pub(crate) async fn delete(
    State(state): State<AppState>,
    Path((tool, name)): Path<(String, String)>,
    Json(body): Json<VersionBody>,
) -> Result<Json<LocationDto>, ApiError> {
    blocking(&state, move |inner| {
        let location = with_layout(inner, |l| {
            atreon_adapters::delete_subagent(l, &tool, &name, &body.version)
        })
        .map_err(agent_error)?;
        Ok(Json(LocationDto { location }))
    })
    .await
}

#[derive(Deserialize)]
pub(crate) struct EnabledBody {
    enabled: bool,
}

/// Turns a subagent on or off.
pub(crate) async fn set_enabled(
    State(state): State<AppState>,
    Path((tool, name)): Path<(String, String)>,
    Json(body): Json<EnabledBody>,
) -> Result<Json<LocationDto>, ApiError> {
    blocking(&state, move |inner| {
        let location = with_layout(inner, |l| {
            atreon_adapters::set_subagent_enabled(l, &tool, &name, body.enabled)
        })
        .map_err(agent_error)?;
        Ok(Json(LocationDto { location }))
    })
    .await
}

#[derive(Serialize)]
pub(crate) struct DefaultsDto {
    installed: Vec<String>,
    skipped: Vec<String>,
}

/// Installs the default subagents of an agent that are missing.
pub(crate) async fn install_defaults(
    State(state): State<AppState>,
    Path(tool): Path<String>,
) -> Result<Json<DefaultsDto>, ApiError> {
    blocking(&state, move |inner| {
        let r = with_layout(inner, |l| {
            atreon_adapters::install_default_subagents(l, &tool)
        })
        .map_err(agent_error)?;
        Ok(Json(DefaultsDto {
            installed: r.installed,
            skipped: r.skipped,
        }))
    })
    .await
}

#[derive(Deserialize)]
pub(crate) struct OrchestratorBody {
    enabled: bool,
    /// Absent keeps the text; `null` goes back to the default text.
    #[serde(default, deserialize_with = "some_option")]
    instructions: Option<Option<String>>,
}

/// Tells an absent field (`None`) from `null` (`Some(None)`).
fn some_option<'de, D>(d: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(d).map(Some)
}

/// Turns an agent's orchestrator on or off and sets its text.
pub(crate) async fn set_orchestrator(
    State(state): State<AppState>,
    Path(tool): Path<String>,
    Json(body): Json<OrchestratorBody>,
) -> Result<Json<AgentsConfigDto>, ApiError> {
    blocking(&state, move |inner| {
        with_layout(inner, |l| {
            let text = body.instructions.as_ref().map(|o| o.as_deref());
            atreon_adapters::set_orchestrator(l, &tool, body.enabled, text).map_err(agent_error)?;
            config(l)
        })
        .map(Json)
    })
    .await
}
