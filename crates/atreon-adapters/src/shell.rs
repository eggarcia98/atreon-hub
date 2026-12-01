//! The built-in `shell` tool: an interactive shell in the anchor worktree.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::{AdapterError, LaunchCommand, Prompts, SHELL, SessionMode, ToolStatus, base_env};

/// An interactive login shell (`/bin/bash -l`, or `/bin/sh`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shell {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
}

impl Shell {
    /// Uses the first of `/bin/bash`, `/usr/bin/bash`, `/bin/sh` that exists,
    /// with the server's `HOME`, `USER`, `LOGNAME`, `PATH` and `LANG`.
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
        let mut env = base_env();
        env.push(("SHELL".into(), program.clone().into_os_string()));
        Self { program, args, env }
    }

    pub fn status(&self) -> ToolStatus {
        ToolStatus {
            name: SHELL,
            available: true,
            program: Some(self.program.clone()),
            version: None,
            tested: true,
            credentials_found: None,
            supports_resume: false,
            supports_extra_dirs: false,
            supports_initial_prompt: false,
            supports_system_prompt: false,
            problem: None,
        }
    }

    /// The shell has no conversation to resume and no prompt; only new
    /// sessions are supported. Extra directories are ignored (a shell can
    /// `cd` anywhere its user can), and so is system-prompt text.
    pub fn command(
        &self,
        mode: &SessionMode,
        prompts: &Prompts,
    ) -> Result<LaunchCommand, AdapterError> {
        if prompts.initial.is_some() {
            return Err(AdapterError::Unsupported {
                tool: SHELL,
                mode: "an initial prompt (handoff)",
            });
        }
        match mode {
            SessionMode::New { .. } => Ok(LaunchCommand {
                program: self.program.clone(),
                args: self.args.clone(),
                env: self.env.clone(),
                version: None,
            }),
            SessionMode::Resume { .. } => Err(AdapterError::Unsupported {
                tool: SHELL,
                mode: "resume",
            }),
        }
    }
}
