//! Shared server state.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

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

/// The built-in `shell` tool: an interactive shell in the anchor worktree.
/// Used for manual work and as the test program until native adapters exist.
#[derive(Debug, Clone)]
pub struct ShellTool {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
}

impl ShellTool {
    /// Uses `/bin/bash -l` (or `/bin/sh`) with a minimal environment taken
    /// from the server's own `HOME`, `USER`, `LOGNAME`, `PATH` and `LANG`.
    pub fn detect() -> Self {
        let program = ["/bin/bash", "/usr/bin/bash", "/bin/sh"]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_file())
            .unwrap_or_else(|| PathBuf::from("/bin/sh"));
        let args = if program.ends_with("bash") {
            vec![OsString::from("-l")]
        } else {
            Vec::new()
        };
        let mut env: Vec<(OsString, OsString)> = ["HOME", "USER", "LOGNAME", "PATH", "LANG"]
            .into_iter()
            .filter_map(|k| std::env::var_os(k).map(|v| (OsString::from(k), v)))
            .collect();
        env.push(("SHELL".into(), program.clone().into_os_string()));
        Self { program, args, env }
    }
}

pub(crate) struct StateInner {
    workspace: Mutex<Workspace>,
    pub(crate) supervisor: Supervisor,
    pub(crate) token: ApiToken,
    pub(crate) instance: InstanceInfo,
    pub(crate) shell: ShellTool,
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
        shell: ShellTool,
    ) -> Self {
        Self {
            inner: Arc::new(StateInner {
                workspace: Mutex::new(workspace),
                supervisor,
                token,
                instance,
                shell,
            }),
        }
    }
}
