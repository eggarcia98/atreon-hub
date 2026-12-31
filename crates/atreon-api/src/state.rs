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
    /// Where readers reach the room docs site, when it is on.
    pub docs_url: Option<String>,
    /// Source commit of the running binary (40 hex characters), if known.
    pub commit: Option<String>,
    /// The binary was built from a checkout with uncommitted changes.
    pub dirty: bool,
    /// Whether, and from where, the web UI can update this instance.
    pub update: UpdateChannel,
}

/// How this instance can be updated from the web UI.
#[derive(Debug, Clone)]
pub enum UpdateChannel {
    /// Builds `origin/<branch>` of a catalog repository (`[update]`).
    Developer {
        repository: atreon_core::RepoId,
        branch: String,
        /// The installed binary, web UI and update files.
        paths: Box<atreon_update::Paths>,
        /// The instance config, copied into the pre-update backup.
        config: PathBuf,
    },
    /// Not available; the text says why, for the UI.
    Unavailable(String),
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
    /// The browser of the device simulator and of the rooms.
    pub browser: Arc<dyn atreon_devices::Launcher>,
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
            browser: Arc::new(atreon_devices::Chrome::system()),
        }
    }
}

pub(crate) struct StateInner {
    workspace: Mutex<Workspace>,
    pub(crate) supervisor: Supervisor,
    pub(crate) token: ApiToken,
    pub(crate) instance: InstanceInfo,
    pub(crate) tools: Tools,
    /// The agents as last detected: starts as `tools`, and an unavailable
    /// agent is looked for again on each use, so one installed while the
    /// server runs is found without a restart.
    agents: Mutex<Agents>,
    pub(crate) updater: Updater,
    pub(crate) devices: atreon_devices::Manager,
    pub(crate) browsers: atreon_devices::Browsers,
}

/// The update job of this process, and the restart it may ask for.
#[derive(Default)]
pub(crate) struct Updater {
    /// The current or last job, as in `job.json`.
    pub(crate) job: Mutex<Option<atreon_update::Job>>,
    /// Stops the running build or wait.
    pub(crate) cancel: Mutex<Option<atreon_update::Cancel>>,
    restart: tokio::sync::Notify,
    restarting: std::sync::atomic::AtomicBool,
}

impl Updater {
    pub(crate) fn job(&self) -> MutexGuard<'_, Option<atreon_update::Job>> {
        self.job.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Asks the server to exit with [`atreon_update::RESTART_EXIT_CODE`].
    pub(crate) fn request_restart(&self) {
        self.restarting
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.restart.notify_waiters();
    }
}

struct Agents {
    claude: Result<ClaudeCode, String>,
    codex: Result<Codex, String>,
    opencode: Result<OpenCode, String>,
}

impl StateInner {
    fn agents(&self) -> MutexGuard<'_, Agents> {
        self.agents.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn claude(&self) -> Result<ClaudeCode, String> {
        let mut agents = self.agents();
        if agents.claude.is_err() {
            agents.claude = ClaudeCode::detect(&self.tools.home).map_err(|e| e.to_string());
        }
        agents.claude.clone()
    }

    pub(crate) fn codex(&self) -> Result<Codex, String> {
        let mut agents = self.agents();
        if agents.codex.is_err() {
            agents.codex = Codex::detect(&self.tools.home).map_err(|e| e.to_string());
        }
        agents.codex.clone()
    }

    pub(crate) fn opencode(&self) -> Result<OpenCode, String> {
        let mut agents = self.agents();
        if agents.opencode.is_err() {
            agents.opencode = OpenCode::detect(&self.tools.home).map_err(|e| e.to_string());
        }
        agents.opencode.clone()
    }

    /// Closes what a room had in Chrome: its devices and its browser.
    pub(crate) fn close_browsers(&self, room: u64) {
        self.devices.close_room(room);
        self.browsers.close_room(room);
    }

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
        let data_dir = workspace.root().data_dir();
        let devices = atreon_devices::Manager::new(data_dir.clone(), tools.browser.clone());
        let browsers = atreon_devices::Browsers::new(data_dir, tools.browser.clone());
        Self {
            inner: Arc::new(StateInner {
                devices,
                browsers,
                workspace: Mutex::new(workspace),
                supervisor,
                token,
                instance,
                agents: Mutex::new(Agents {
                    claude: tools.claude.clone(),
                    codex: tools.codex.clone(),
                    opencode: tools.opencode.clone(),
                }),
                tools,
                updater: Updater::default(),
            }),
        }
    }

    /// Closes the simulated devices and the room browsers and stops their
    /// Chromes, before the server exits.
    pub async fn shutdown_devices(&self) {
        tokio::join!(
            self.inner.devices.shutdown(),
            self.inner.browsers.shutdown()
        );
    }

    /// Loads the last update job (after [`atreon_update::reconcile`]).
    pub fn set_update_job(&self, job: Option<atreon_update::Job>) {
        *self.inner.updater.job() = job;
    }

    /// Completes when an update asks the server to restart.
    pub async fn restart_requested(&self) {
        let updater = &self.inner.updater;
        let notified = updater.restart.notified();
        tokio::pin!(notified);
        // Registered before the flag is read, so a request in between is
        // not missed; every waiter wakes.
        notified.as_mut().enable();
        if updater.restarting.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        notified.await;
    }

    /// The exit code the process should end with: the restart code after an
    /// update, otherwise `None`.
    pub fn exit_code(&self) -> Option<u8> {
        self.inner
            .updater
            .restarting
            .load(std::sync::atomic::Ordering::SeqCst)
            .then_some(atreon_update::RESTART_EXIT_CODE)
    }
}
