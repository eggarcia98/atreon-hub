//! Shared server state.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use atreon_adapters::{ClaudeCode, Codex, OpenCode, Shell};
use atreon_core::{InstanceId, InstanceName};
use atreon_instance::ApiToken;
use atreon_runtime::Supervisor;
use atreon_workspace::Workspace;

/// Identity reported to clients so they can confirm which instance they
/// are connected to.
#[derive(Debug, Clone)]
pub struct InstanceInfo {
    pub name: InstanceName,
    pub id: InstanceId,
    pub version: String,
}

/// How agents reach this instance's `atreon finding` command.
#[derive(Debug, Clone)]
pub struct AgentCli {
    /// Absolute path of the `atreon` binary.
    pub program: PathBuf,
    /// Absolute path of the instance config, passed as `ATREON_CONFIG`.
    pub config: PathBuf,
}

/// The tools this server can launch, detected at startup for the service
/// user.
#[derive(Debug, Clone)]
pub struct Tools {
    pub shell: Shell,
    /// `Err` holds why Claude Code is unavailable (for example, not
    /// installed for the service user).
    pub claude: Result<ClaudeCode, String>,
    /// `Err` holds why Codex is unavailable.
    pub codex: Result<Codex, String>,
    /// `Err` holds why OpenCode is unavailable.
    pub opencode: Result<OpenCode, String>,
    /// `None` disables finding instructions and `ATREON_CONFIG` for
    /// agents.
    pub agent_cli: Option<AgentCli>,
    /// Home of the service user, where the agents' global skills live.
    pub home: PathBuf,
    /// `$XDG_CONFIG_HOME` of the service user, if set.
    pub config_home: Option<PathBuf>,
}

impl Tools {
    /// Detects every tool for the user whose home is `home`.
    pub fn detect(home: &Path, agent_cli: Option<AgentCli>) -> Self {
        Self {
            shell: Shell::detect(),
            claude: ClaudeCode::detect(home).map_err(|e| e.to_string()),
            codex: Codex::detect(home).map_err(|e| e.to_string()),
            opencode: OpenCode::detect(home).map_err(|e| e.to_string()),
            agent_cli,
            home: home.to_path_buf(),
            config_home: std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute()),
        }
    }
}

pub(crate) struct StateInner {
    workspace: Mutex<Workspace>,
    pub(crate) supervisor: Supervisor,
    pub(crate) token: ApiToken,
    pub(crate) instance: InstanceInfo,
    pub(crate) tools: Tools,
}

impl StateInner {
    pub(crate) fn workspace(&self) -> MutexGuard<'_, Workspace> {
        self.workspace.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Cheaply cloneable handle shared by all requests.
#[derive(Clone)]
pub struct AppState {
    pub(crate) inner: Arc<StateInner>,
}

impl AppState {
    pub fn new(
        workspace: Workspace,
        supervisor: Supervisor,
        token: ApiToken,
        instance: InstanceInfo,
        tools: Tools,
    ) -> Self {
        Self {
            inner: Arc::new(StateInner {
                workspace: Mutex::new(workspace),
                supervisor,
                token,
                instance,
                tools,
            }),
        }
    }
}
