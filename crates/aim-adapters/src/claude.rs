//! Claude Code adapter.
//!
//! Launch rules (verified against Claude Code 2.1.332 and its CLI
//! reference):
//! - The process starts in the anchor worktree; other task worktrees are
//!   granted with `--add-dir`.
//! - A new conversation gets a manager-generated UUID with `--session-id`,
//!   so the native ID is known without reading terminal output.
//! - Resume uses `--resume <that exact ID>`, never "latest".
//! - Manager instructions go through `--append-system-prompt`; a confirmed
//!   handoff is the positional prompt, placed last and only for a new
//!   session. Its text never starts with `-`, so it is not read as an option.
//! - `DISABLE_AUTOUPDATER=1` keeps the version stable between launches, and
//!   `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1` makes Claude read the
//!   `CLAUDE.md` files of the added worktrees.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::{
    AdapterError, CLAUDE_CODE, LaunchCommand, Prompts, SessionMode, ToolStatus, base_env,
    find_in_path, is_executable,
};

/// Versions whose launch, attach, stop and exact-ID resume were verified
/// end to end. Other versions still launch, with a visible warning.
pub const TESTED_CLAUDE_VERSIONS: &[&str] = &["2.1.332"];

/// A detected Claude Code installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeCode {
    /// The path found (often the native installer's symlink).
    entry: PathBuf,
    /// `entry` with symlinks resolved: the binary that actually runs.
    program: PathBuf,
    version: String,
    home: PathBuf,
}

impl ClaudeCode {
    /// Finds Claude Code for the user whose home is `home`: the native
    /// installer location `~/.local/bin/claude` first, then `PATH`.
    pub fn detect(home: &Path) -> Result<Self, AdapterError> {
        let native = home.join(".local/bin/claude");
        let entry = if is_executable(&native) {
            native
        } else {
            find_in_path("claude", std::env::var_os("PATH")).ok_or_else(|| {
                AdapterError::NotInstalled {
                    tool: CLAUDE_CODE,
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
        let version = read_version(&program, home)?;
        Ok(Self {
            entry,
            program,
            version,
            home: home.to_owned(),
        })
    }

    /// Detects again from the same entry point, so a version changed by an
    /// update since startup is noticed and recorded.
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
        TESTED_CLAUDE_VERSIONS.contains(&self.version.as_str())
    }

    /// Whether subscription credentials exist (`~/.claude/.credentials.json`).
    /// Only checks presence; never reads the file.
    pub fn credentials_found(&self) -> bool {
        self.home.join(".claude/.credentials.json").is_file()
    }

    pub fn status(&self) -> ToolStatus {
        let problem = if !self.credentials_found() {
            Some("no Claude credentials found for the service user; log in once with `claude` → /login".into())
        } else if !self.is_tested() {
            Some(format!(
                "version {} has not been verified with this manager (tested: {})",
                self.version,
                TESTED_CLAUDE_VERSIONS.join(", ")
            ))
        } else {
            None
        };
        ToolStatus {
            name: CLAUDE_CODE,
            available: true,
            program: Some(self.program.clone()),
            version: Some(self.version.clone()),
            tested: self.is_tested(),
            credentials_found: Some(self.credentials_found()),
            supports_resume: true,
            supports_extra_dirs: true,
            supports_initial_prompt: true,
            supports_system_prompt: true,
            problem,
        }
    }

    /// Builds the launch for `mode`, granting `extra_dirs` (the other task
    /// worktrees, for a task-wide scope) and adding `prompts`.
    pub fn command(
        &self,
        mode: &SessionMode,
        extra_dirs: &[PathBuf],
        prompts: &Prompts,
    ) -> Result<LaunchCommand, AdapterError> {
        if let Some(initial) = &prompts.initial {
            if matches!(mode, SessionMode::Resume { .. }) {
                return Err(AdapterError::Unsupported {
                    tool: CLAUDE_CODE,
                    mode: "an initial prompt when resuming",
                });
            }
            check_prompt("initial prompt", initial)?;
        }
        if let Some(text) = &prompts.append_system {
            check_prompt("system prompt text", text)?;
        }
        let mut args: Vec<OsString> = Vec::new();
        // `--add-dir` takes several values; give each its own flag so no
        // later argument is read as another directory.
        for dir in extra_dirs {
            args.push("--add-dir".into());
            args.push(dir.clone().into_os_string());
        }
        match mode {
            SessionMode::New { native_id } => {
                args.push("--session-id".into());
                args.push(native_id.into());
            }
            SessionMode::Resume { native_id } => {
                args.push("--resume".into());
                args.push(native_id.into());
            }
        }
        if let Some(text) = &prompts.append_system {
            args.push("--append-system-prompt".into());
            args.push(text.into());
        }
        // Last, after options that take exactly one value, so it is the
        // positional prompt and never another `--add-dir` directory.
        if let Some(initial) = &prompts.initial {
            args.push(initial.into());
        }
        let mut env = base_env();
        env.push(("DISABLE_AUTOUPDATER".into(), "1".into()));
        env.push((
            "CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD".into(),
            "1".into(),
        ));
        Ok(LaunchCommand {
            program: self.program.clone(),
            args,
            env,
            version: Some(self.version.clone()),
        })
    }

    /// A new provider-native conversation ID (a random UUID, as
    /// `--session-id` requires).
    pub fn new_session_id() -> String {
        uuid::Uuid::new_v4().hyphenated().to_string()
    }
}

/// A prompt must have text, must not start with `-` (it would be parsed as
/// an option) and cannot contain NUL (not representable in an argument).
fn check_prompt(what: &'static str, text: &str) -> Result<(), AdapterError> {
    let reason = if text.trim().is_empty() {
        "empty"
    } else if text.starts_with('-') {
        "starts with '-'"
    } else if text.contains('\0') {
        "contains a NUL character"
    } else {
        return Ok(());
    };
    Err(AdapterError::InvalidPrompt { what, reason })
}

/// Runs `<program> --version` with a minimal environment and returns the
/// leading version number, for example `2.1.332` from
/// `2.1.332 (Claude Code)`.
fn read_version(program: &Path, home: &Path) -> Result<String, AdapterError> {
    let out = Command::new(program)
        .arg("--version")
        .env_clear()
        .env("HOME", home)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("DISABLE_AUTOUPDATER", "1")
        .stdin(Stdio::null())
        .output()
        .map_err(|source| AdapterError::Run {
            program: program.to_owned(),
            source,
        })?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let version = text.split_whitespace().next().unwrap_or("");
    let valid = out.status.success()
        && !version.is_empty()
        && version
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
    if valid {
        Ok(version.to_owned())
    } else {
        Err(AdapterError::Version {
            program: program.to_owned(),
            output: text,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// A stand-in for the `claude` binary that only answers `--version`.
    fn fake_claude(dir: &Path, version_output: &str) -> PathBuf {
        let versions = dir.join("versions");
        fs::create_dir_all(&versions).unwrap();
        let real = versions.join("claude-real");
        fs::write(
            &real,
            format!("#!/bin/sh\nif [ \"$1\" = --version ]; then echo '{version_output}'; exit 0; fi\nexit 3\n"),
        )
        .unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o755)).unwrap();
        let bin = dir.join("home/.local/bin");
        fs::create_dir_all(&bin).unwrap();
        let entry = bin.join("claude");
        symlink(&real, &entry).unwrap();
        entry
    }

    #[test]
    fn detects_native_install_and_resolves_symlink() {
        let tmp = tempfile::tempdir().unwrap();
        fake_claude(tmp.path(), "2.1.332 (Claude Code)");
        let home = tmp.path().join("home");
        let claude = ClaudeCode::detect(&home).unwrap();
        assert_eq!(claude.version(), "2.1.332");
        assert!(claude.is_tested());
        assert_eq!(
            claude.program(),
            tmp.path()
                .join("versions/claude-real")
                .canonicalize()
                .unwrap()
        );
        assert!(!claude.credentials_found());
        assert!(claude.status().problem.unwrap().contains("credentials"));

        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::write(home.join(".claude/.credentials.json"), "{}").unwrap();
        assert!(claude.credentials_found());
        assert_eq!(claude.status().problem, None);
    }

    #[test]
    fn untested_versions_are_reported_not_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let entry = fake_claude(tmp.path(), "9.9.9 (Claude Code)");
        let home = tmp.path().join("home");
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::write(home.join(".claude/.credentials.json"), "{}").unwrap();
        let claude = ClaudeCode::at(entry, &home).unwrap();
        assert!(!claude.is_tested());
        let status = claude.status();
        assert!(status.available);
        assert!(status.problem.unwrap().contains("9.9.9"));
    }

    #[test]
    fn rejects_unparseable_version_output() {
        let tmp = tempfile::tempdir().unwrap();
        let entry = fake_claude(tmp.path(), "something else");
        assert!(matches!(
            ClaudeCode::at(entry, &tmp.path().join("home")),
            Err(AdapterError::Version { .. })
        ));
    }

    #[test]
    fn missing_install_is_reported() {
        let tmp = tempfile::tempdir().unwrap();
        // An empty home; PATH may or may not contain a real claude, so only
        // check the error shape when detection fails.
        if let Err(e) = ClaudeCode::detect(tmp.path()) {
            assert!(matches!(e, AdapterError::NotInstalled { .. }));
        }
    }

    #[test]
    fn builds_new_and_resume_commands() {
        let tmp = tempfile::tempdir().unwrap();
        let entry = fake_claude(tmp.path(), "2.1.332 (Claude Code)");
        let claude = ClaudeCode::at(entry, &tmp.path().join("home")).unwrap();
        let id = ClaudeCode::new_session_id();
        assert!(uuid::Uuid::parse_str(&id).is_ok());
        let extra = vec![
            PathBuf::from("/r/tasks/task-1/backend"),
            PathBuf::from("/r/tasks/task-1/api"),
        ];

        let new = claude
            .command(
                &SessionMode::New {
                    native_id: id.clone(),
                },
                &extra,
                &Prompts::default(),
            )
            .unwrap();
        let args: Vec<_> = new.args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            args,
            [
                "--add-dir",
                "/r/tasks/task-1/backend",
                "--add-dir",
                "/r/tasks/task-1/api",
                "--session-id",
                id.as_str()
            ]
        );
        assert_eq!(new.version.as_deref(), Some("2.1.332"));
        let env: Vec<_> = new
            .env
            .iter()
            .map(|(k, v)| (k.to_str().unwrap(), v.to_str().unwrap()))
            .collect();
        assert!(env.contains(&("DISABLE_AUTOUPDATER", "1")));
        assert!(env.contains(&("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD", "1")));
        assert!(
            env.iter().all(|(k, _)| !k.starts_with("ANTHROPIC")),
            "no credentials in env"
        );

        let resume = claude
            .command(
                &SessionMode::Resume {
                    native_id: id.clone(),
                },
                &[],
                &Prompts::default(),
            )
            .unwrap();
        let args: Vec<_> = resume.args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args, ["--resume", id.as_str()]);
    }

    #[test]
    fn adds_system_text_and_initial_prompt_last() {
        let tmp = tempfile::tempdir().unwrap();
        let entry = fake_claude(tmp.path(), "2.1.332 (Claude Code)");
        let claude = ClaudeCode::at(entry, &tmp.path().join("home")).unwrap();
        let prompts = Prompts {
            append_system: Some("Use ai-manager finding add.".into()),
            initial: Some("Handoff for task-1: x\n- item".into()),
        };
        let new = SessionMode::New {
            native_id: "id".into(),
        };
        let cmd = claude
            .command(&new, &[PathBuf::from("/r/b")], &prompts)
            .unwrap();
        let args: Vec<_> = cmd.args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            args,
            [
                "--add-dir",
                "/r/b",
                "--session-id",
                "id",
                "--append-system-prompt",
                "Use ai-manager finding add.",
                "Handoff for task-1: x\n- item"
            ]
        );

        // Resume keeps the system text but refuses an initial prompt.
        let resume = SessionMode::Resume {
            native_id: "id".into(),
        };
        let only_system = Prompts {
            initial: None,
            ..prompts.clone()
        };
        let args = claude.command(&resume, &[], &only_system).unwrap().args;
        assert_eq!(args.len(), 4);
        assert!(matches!(
            claude.command(&resume, &[], &prompts),
            Err(AdapterError::Unsupported { .. })
        ));

        for bad in ["--dangerously-skip-permissions", "  ", "a\0b"] {
            let prompts = Prompts {
                initial: Some(bad.into()),
                append_system: None,
            };
            assert!(
                matches!(
                    claude.command(&new, &[], &prompts),
                    Err(AdapterError::InvalidPrompt { .. })
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn refresh_notices_a_new_version() {
        let tmp = tempfile::tempdir().unwrap();
        let entry = fake_claude(tmp.path(), "2.1.332 (Claude Code)");
        let home = tmp.path().join("home");
        let claude = ClaudeCode::at(entry, &home).unwrap();
        fs::write(
            tmp.path().join("versions/claude-real"),
            "#!/bin/sh\necho '2.2.0 (Claude Code)'\n",
        )
        .unwrap();
        assert_eq!(claude.refresh().unwrap().version(), "2.2.0");
    }
}
