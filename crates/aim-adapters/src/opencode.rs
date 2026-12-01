//! OpenCode adapter.
//!
//! Launch rules (verified against `opencode --help` of OpenCode 1.19.6 and
//! the OpenCode documentation):
//! - The TUI starts in the anchor worktree (its working directory).
//! - A confirmed handoff is passed with `--prompt <text>`.
//! - Only the anchor is offered. OpenCode has no option to grant other
//!   directories, and its documentation treats each Git repository as its
//!   own project, so task-wide access is unavailable until a supported
//!   mechanism is verified.
//! - Manager instructions are not passed: OpenCode documents instruction
//!   files and config files, but no per-launch option or variable for inline
//!   text. `AI_MANAGER_CONFIG` is still set, so `ai-manager finding add`
//!   works when the operator asks the agent to use it.
//! - Native resume is not offered: a new session's ID cannot be assigned or
//!   learned through a documented mechanism. Inside a run, OpenCode's own
//!   session list (`/sessions`) still works.
//! - Updates follow the service user's `update` setting (default: notify
//!   before installing); the version is re-read before every launch.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::{
    AdapterError, LaunchCommand, OPENCODE, Prompts, SessionMode, ToolStatus, base_env,
    check_prompt, find_in_path, is_executable, read_version,
};

/// Versions whose launch, attach, stop and handoff were verified end to
/// end. Other versions still launch, with a visible warning.
pub const TESTED_OPENCODE_VERSIONS: &[&str] = &["1.19.6"];

/// A detected OpenCode installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenCode {
    entry: PathBuf,
    program: PathBuf,
    version: String,
    home: PathBuf,
}

impl OpenCode {
    /// Finds OpenCode for the user whose home is `home`: the installer
    /// location `~/.opencode/bin/opencode`, then `~/.local/bin/opencode`,
    /// then `PATH`.
    pub fn detect(home: &Path) -> Result<Self, AdapterError> {
        let candidates = [
            home.join(".opencode/bin/opencode"),
            home.join(".local/bin/opencode"),
        ];
        let entry = match candidates.iter().find(|p| is_executable(p)) {
            Some(p) => p.clone(),
            None => find_in_path("opencode", std::env::var_os("PATH")).ok_or_else(|| {
                AdapterError::NotInstalled {
                    tool: OPENCODE,
                    looked_for: format!(
                        "{}, {} and PATH",
                        candidates[0].display(),
                        candidates[1].display()
                    ),
                }
            })?,
        };
        Self::at(entry, home)
    }

    /// Uses a specific executable.
    pub fn at(entry: PathBuf, home: &Path) -> Result<Self, AdapterError> {
        let program = entry.canonicalize().map_err(|source| AdapterError::Run {
            program: entry.clone(),
            source,
        })?;
        let version = read_version(&program, home, &[])?;
        Ok(Self {
            entry,
            program,
            version,
            home: home.to_owned(),
        })
    }

    /// Detects again from the same entry point.
    pub fn refresh(&self) -> Result<Self, AdapterError> {
        Self::at(self.entry.clone(), &self.home)
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn is_tested(&self) -> bool {
        TESTED_OPENCODE_VERSIONS.contains(&self.version.as_str())
    }

    pub fn status(&self) -> ToolStatus {
        let problem = (!self.is_tested()).then(|| {
            format!(
                "version {} has not been verified with this manager (tested: {})",
                self.version,
                if TESTED_OPENCODE_VERSIONS.is_empty() {
                    "none yet".to_owned()
                } else {
                    TESTED_OPENCODE_VERSIONS.join(", ")
                }
            )
        });
        ToolStatus {
            name: OPENCODE,
            available: true,
            program: Some(self.program.clone()),
            version: Some(self.version.clone()),
            tested: self.is_tested(),
            // OpenCode stores credentials per provider; there is no
            // documented check the manager can run without reading them.
            credentials_found: None,
            supports_resume: false,
            supports_extra_dirs: false,
            supports_initial_prompt: true,
            supports_system_prompt: false,
            problem,
        }
    }

    /// Builds a new-session launch in the anchor only. Resume, extra
    /// directories and system-prompt text are refused or ignored as the
    /// module notes describe.
    pub fn command(
        &self,
        mode: &SessionMode,
        extra_dirs: &[PathBuf],
        prompts: &Prompts,
    ) -> Result<LaunchCommand, AdapterError> {
        if matches!(mode, SessionMode::Resume { .. }) {
            return Err(AdapterError::Unsupported {
                tool: OPENCODE,
                mode: "native resume (use /sessions inside OpenCode, or a handoff)",
            });
        }
        if !extra_dirs.is_empty() {
            return Err(AdapterError::Unsupported {
                tool: OPENCODE,
                mode: "access to other task worktrees (choose anchor-only access)",
            });
        }
        let mut args: Vec<OsString> = Vec::new();
        if let Some(initial) = &prompts.initial {
            check_prompt("initial prompt", initial)?;
            args.push("--prompt".into());
            args.push(initial.into());
        }
        Ok(LaunchCommand {
            program: self.program.clone(),
            args,
            env: base_env(),
            version: Some(self.version.clone()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn fake_opencode(home: &Path) -> PathBuf {
        let bin = home.join(".opencode/bin");
        fs::create_dir_all(&bin).unwrap();
        let entry = bin.join("opencode");
        fs::write(
            &entry,
            "#!/bin/sh\nif [ \"$1\" = --version ]; then echo '1.19.6'; exit 0; fi\nexit 3\n",
        )
        .unwrap();
        fs::set_permissions(&entry, fs::Permissions::from_mode(0o755)).unwrap();
        entry
    }

    #[test]
    fn detects_the_installer_location() {
        let tmp = tempfile::tempdir().unwrap();
        fake_opencode(tmp.path());
        let oc = OpenCode::detect(tmp.path()).unwrap();
        assert_eq!(oc.version(), "1.19.6");
        let status = oc.status();
        assert_eq!(status.credentials_found, None);
        assert!(!status.supports_extra_dirs && !status.supports_resume);
        assert!(status.supports_initial_prompt && !status.supports_system_prompt);
    }

    #[test]
    fn builds_anchor_only_new_sessions() {
        let tmp = tempfile::tempdir().unwrap();
        let oc = OpenCode::at(fake_opencode(tmp.path()), tmp.path()).unwrap();
        let new = SessionMode::New {
            native_id: String::new(),
        };
        let prompts = Prompts {
            append_system: Some("ignored".into()),
            initial: Some("Handoff for task-3: x".into()),
        };
        let cmd = oc.command(&new, &[], &prompts).unwrap();
        let args: Vec<_> = cmd.args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args, ["--prompt", "Handoff for task-3: x"]);
        assert!(
            oc.command(&new, &[], &Prompts::default())
                .unwrap()
                .args
                .is_empty()
        );

        assert!(matches!(
            oc.command(&new, &[PathBuf::from("/r/b")], &Prompts::default()),
            Err(AdapterError::Unsupported { .. })
        ));
        let resume = SessionMode::Resume {
            native_id: "x".into(),
        };
        assert!(matches!(
            oc.command(&resume, &[], &Prompts::default()),
            Err(AdapterError::Unsupported { .. })
        ));
    }
}
