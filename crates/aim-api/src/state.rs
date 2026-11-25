//! Shared server state.

use std::sync::{Arc, Mutex, MutexGuard};

use aim_adapters::{ClaudeCode, Shell};
use aim_core::{InstanceId, InstanceName};
use aim_instance::ApiToken;
use aim_runtime::Supervisor;
use aim_workspace::Workspace;

/// Identity reported to clients so they can confirm which instance they
/// are connected to.
#[derive(Debug, Clone)]
pub struct InstanceInfo {
    pub name: InstanceName,
    pub id: InstanceId,
    pub version: String,
}

/// The tools this server can launch, detected at startup for the service
/// user.
#[derive(Debug, Clone)]
pub struct Tools {
    pub shell: Shell,
    /// `Err` holds why Claude Code is unavailable (for example, not
    /// installed for the service user).
    pub claude: Result<ClaudeCode, String>,
}

impl Tools {
    /// Detects every tool for the user whose home is `home`.
    pub fn detect(home: &std::path::Path) -> Self {
        Self {
            shell: Shell::detect(),
            claude: ClaudeCode::detect(home).map_err(|e| e.to_string()),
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
