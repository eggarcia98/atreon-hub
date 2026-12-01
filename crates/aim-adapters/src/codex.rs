//! OpenAI Codex CLI adapter.
//!
//! Launch rules (verified against `codex --help` of Codex CLI 0.172.0 and
//! the Codex configuration reference):
//! - The process starts in the anchor worktree; other task worktrees are
//!   granted with one `--add-dir <DIR>` each.
//! - `--no-daemon` keeps the agent and its tools in the run's own process
//!   group. By default Codex (0.157 and later) hands work to a shared
//!   background server that outlives the terminal, which Stop could not end.
//! - `-c check_for_update_on_startup=false` keeps the version stable
//!   between launches.
//! - With extra directories (task scope over several repositories) the run
//!   uses `--sandbox workspace-write`: Codex refuses to start with
//!   `--add-dir` under its read-only default for untrusted directories, and
//!   workspace-write is the narrowest mode that allows the granted
//!   directories. Approvals are unchanged. Anchor-only runs pass no sandbox
//!   option and keep Codex's own default.
//! - Manager instructions go through `-c developer_instructions=<TOML
//!   string>`; this replaces a `developer_instructions` value in the service
//!   user's own Codex config for that run.
//! - A confirmed handoff is the positional prompt, last.
//! - Native resume is not offered: this version cannot be given a session
//!   ID, and the manager never scrapes it from terminal output. The operator
//!   can still use Codex's own `/resume` inside a run, or a handoff.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::{
    AdapterError, CODEX, LaunchCommand, Prompts, SessionMode, ToolStatus, base_env, check_prompt,
    find_in_path, is_executable, read_version,
};

/// Versions whose launch, attach, stop, extra directories, instructions and
/// handoff were verified end to end. Other versions still launch, with a
/// visible warning.
pub const TESTED_CODEX_VERSIONS: &[&str] = &["0.172.0"];

/// A detected Codex CLI installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Codex {
    entry: PathBuf,
    program: PathBuf,
    version: String,
    home: PathBuf,
    logged_in: bool,
}

impl Codex {
    /// Finds Codex for the user whose home is `home`: the standalone
    /// installer location `~/.local/bin/codex` first, then `PATH`.
    pub fn detect(home: &Path) -> Result<Self, AdapterError> {
        let native = home.join(".local/bin/codex");
        let entry = if is_executable(&native) {
            native
        } else {
            find_in_path("codex", std::env::var_os("PATH")).ok_or_else(|| {
                AdapterError::NotInstalled {
                    tool: CODEX,
                    looked_for: format!("{} and PATH", native.display()),
                }
            })?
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
        let logged_in = login_status(&program, home);
        Ok(Self {
            entry,
            program,
            version,
            home: home.to_owned(),
            logged_in,
        })
    }

    /// Detects again from the same entry point, so an update or a login
    /// since startup is noticed.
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
        TESTED_CODEX_VERSIONS.contains(&self.version.as_str())
    }

    pub fn status(&self) -> ToolStatus {
        let problem = if !self.logged_in {
            Some("Codex is not logged in for the service user; run `codex login` once".into())
        } else if !self.is_tested() {
            Some(format!(
                "version {} has not been verified with this manager (tested: {})",
                self.version,
                if TESTED_CODEX_VERSIONS.is_empty() {
                    "none yet".to_owned()
                } else {
                    TESTED_CODEX_VERSIONS.join(", ")
                }
            ))
        } else {
            None
        };
        ToolStatus {
            name: CODEX,
            available: true,
            program: Some(self.program.clone()),
            version: Some(self.version.clone()),
            tested: self.is_tested(),
            credentials_found: Some(self.logged_in),
            supports_resume: false,
            supports_extra_dirs: true,
            supports_initial_prompt: true,
            supports_system_prompt: true,
            problem,
        }
    }

    /// Builds a new-session launch granting `extra_dirs` and adding
    /// `prompts`. Resume is refused (see the module notes).
    pub fn command(
        &self,
        mode: &SessionMode,
        extra_dirs: &[PathBuf],
        prompts: &Prompts,
    ) -> Result<LaunchCommand, AdapterError> {
        if matches!(mode, SessionMode::Resume { .. }) {
            return Err(AdapterError::Unsupported {
                tool: CODEX,
                mode: "native resume (use /resume inside Codex, or a handoff)",
            });
        }
        if let Some(initial) = &prompts.initial {
            check_prompt("initial prompt", initial)?;
        }
        if let Some(text) = &prompts.append_system {
            check_prompt("developer instructions", text)?;
        }
        let mut args: Vec<OsString> = vec![
            "--no-daemon".into(),
            "-c".into(),
            "check_for_update_on_startup=false".into(),
        ];
        if let Some(text) = &prompts.append_system {
            args.push("-c".into());
            args.push(format!("developer_instructions={}", toml_basic_string(text)).into());
        }
        if !extra_dirs.is_empty() {
            args.push("--sandbox".into());
            args.push("workspace-write".into());
        }
        for dir in extra_dirs {
            args.push("--add-dir".into());
            args.push(dir.clone().into_os_string());
        }
        // Last, after options that each take exactly one value.
        if let Some(initial) = &prompts.initial {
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

/// `text` as a single-line TOML basic string (`"..."` with escapes), the
/// form `-c key=value` parses as TOML.
fn toml_basic_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Whether `codex login status` succeeds for the user whose home is `home`.
/// Codex decides where its credentials live; the manager never reads them.
fn login_status(program: &Path, home: &Path) -> bool {
    Command::new(program)
        .args(["login", "status"])
        .env_clear()
        .env("HOME", home)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// A stand-in for `codex`: answers `--version` and `login status`
    /// (logged in when `logged-in` exists next to it).
    fn fake_codex(dir: &Path) -> PathBuf {
        let versions = dir.join("packages");
        fs::create_dir_all(&versions).unwrap();
        let real = versions.join("codex-real");
        fs::write(
            &real,
            format!(
                "#!/bin/sh\n\
                 if [ \"$1\" = --version ]; then echo 'codex-cli 0.172.0'; exit 0; fi\n\
                 if [ \"$1 $2\" = 'login status' ]; then [ -e {} ]; exit $?; fi\n\
                 exit 3\n",
                dir.join("logged-in").display()
            ),
        )
        .unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o755)).unwrap();
        let bin = dir.join("home/.local/bin");
        fs::create_dir_all(&bin).unwrap();
        let entry = bin.join("codex");
        symlink(&real, &entry).unwrap();
        entry
    }

    #[test]
    fn detects_version_and_login() {
        let tmp = tempfile::tempdir().unwrap();
        fake_codex(tmp.path());
        let home = tmp.path().join("home");
        let codex = Codex::detect(&home).unwrap();
        assert_eq!(codex.version(), "0.172.0");
        let status = codex.status();
        assert_eq!(status.credentials_found, Some(false));
        assert!(status.problem.unwrap().contains("codex login"));
        assert!(!status.supports_resume);

        fs::write(tmp.path().join("logged-in"), "").unwrap();
        let status = codex.refresh().unwrap().status();
        assert_eq!(status.credentials_found, Some(true));
        assert!(status.tested);
        assert_eq!(status.problem, None);
    }

    #[test]
    fn builds_new_sessions_and_refuses_resume() {
        let tmp = tempfile::tempdir().unwrap();
        let entry = fake_codex(tmp.path());
        let codex = Codex::at(entry, &tmp.path().join("home")).unwrap();
        let new = SessionMode::New {
            native_id: String::new(),
        };
        let prompts = Prompts {
            append_system: Some("Use \"ai-manager\".\nThanks\u{1}\\".into()),
            initial: Some("Handoff for task-2: x".into()),
        };
        let cmd = codex
            .command(
                &new,
                &[PathBuf::from("/r/a"), PathBuf::from("/r/b")],
                &prompts,
            )
            .unwrap();
        let args: Vec<_> = cmd.args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            args,
            [
                "--no-daemon",
                "-c",
                "check_for_update_on_startup=false",
                "-c",
                "developer_instructions=\"Use \\\"ai-manager\\\".\\nThanks\\u0001\\\\\"",
                "--sandbox",
                "workspace-write",
                "--add-dir",
                "/r/a",
                "--add-dir",
                "/r/b",
                "Handoff for task-2: x"
            ]
        );
        // The value parses back to the exact text.
        let parsed: toml::Table = args[4].parse().unwrap();
        assert_eq!(
            parsed["developer_instructions"].as_str(),
            Some("Use \"ai-manager\".\nThanks\u{1}\\")
        );
        assert_eq!(cmd.version.as_deref(), Some("0.172.0"));

        // Anchor only: no sandbox option, Codex keeps its own default.
        let plain = codex.command(&new, &[], &Prompts::default()).unwrap();
        assert_eq!(plain.args.len(), 3);
        assert!(!plain.args.iter().any(|a| a == "--sandbox"));

        let resume = SessionMode::Resume {
            native_id: "x".into(),
        };
        assert!(matches!(
            codex.command(&resume, &[], &Prompts::default()),
            Err(AdapterError::Unsupported { .. })
        ));
        let dash = Prompts {
            initial: Some("-c x".into()),
            append_system: None,
        };
        assert!(matches!(
            codex.command(&new, &[], &dash),
            Err(AdapterError::InvalidPrompt { .. })
        ));
    }
}
