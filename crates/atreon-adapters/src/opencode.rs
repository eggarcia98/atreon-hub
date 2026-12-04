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
//!   text. `ATREON_CONFIG` is still set, so `atreon finding add`
//!   works when the operator asks the agent to use it.
//! - Native resume: a new session's ID cannot be assigned at launch, so the
//!   server learns it afterwards with OpenCode's own command
//!   `opencode session list --format json`, run in the session's anchor
//!   worktree (OpenCode lists sessions per directory; see
//!   [`OpenCode::sessions_started_in`]). Resume runs `opencode --session
//!   <id>`. The TUI ignores `--prompt` when it resumes (verified with
//!   1.19.6), so a handoff into a resumed session runs two steps in the
//!   same terminal: `opencode run --session <id> <text>` sends it, then
//!   `opencode --session <id>` opens the TUI on that conversation.
//! - Updates follow the service user's `update` setting (default: notify
//!   before installing); the version is re-read before every launch.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use time::OffsetDateTime;

use crate::{
    AdapterError, LaunchCommand, OPENCODE, Prompts, SessionMode, ToolStatus, base_env,
    check_prompt, clean_title, find_in_path, is_executable, read_version,
};

/// Versions whose launch, attach, stop and handoff were verified end to
/// end. Other versions still launch, with a visible warning.
/// Patterns as in [`crate::version_matches`]: every patch release of the
/// verified minor version (verified: 1.19.6).
pub const TESTED_OPENCODE_VERSIONS: &[&str] = &["1.19.*"];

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
        crate::version_matches(&self.version, TESTED_OPENCODE_VERSIONS)
    }

    /// Where OpenCode keeps provider credentials:
    /// `$XDG_DATA_HOME/opencode/auth.json`, by default
    /// `~/.local/share/opencode/auth.json`.
    fn auth_file(&self) -> PathBuf {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| self.home.join(".local/share"))
            .join("opencode/auth.json")
    }

    /// Whether OpenCode has credentials for at least one provider: its
    /// credentials file exists and is not an empty JSON object. Checks the
    /// file's size only; never reads it.
    pub fn credentials_found(&self) -> bool {
        std::fs::metadata(self.auth_file()).is_ok_and(|m| m.is_file() && m.len() > 2)
    }

    pub fn status(&self) -> ToolStatus {
        let credentials = self.credentials_found();
        let problem = if !credentials {
            Some(
                "no OpenCode provider credentials found for the service user; sign in from the Agents page"
                    .to_owned(),
            )
        } else {
            None
        };
        let problem = problem.or_else(|| {
            (!self.is_tested()).then(|| {
                format!(
                    "version {} has not been verified with this manager (tested: {})",
                    self.version,
                    if TESTED_OPENCODE_VERSIONS.is_empty() {
                        "none yet".to_owned()
                    } else {
                        TESTED_OPENCODE_VERSIONS.join(", ")
                    }
                )
            })
        });
        ToolStatus {
            name: OPENCODE,
            available: true,
            program: Some(self.program.clone()),
            version: Some(self.version.clone()),
            tested: self.is_tested(),
            credentials_found: Some(credentials),
            supports_resume: true,
            supports_extra_dirs: false,
            supports_initial_prompt: true,
            supports_system_prompt: false,
            problem,
        }
    }

    /// The native sign-in: `opencode auth login`, which asks for a provider
    /// and then signs in to it. OpenCode writes the credentials itself; the
    /// manager never reads them. Verified with OpenCode 1.19.6.
    pub fn sign_in_command(&self) -> LaunchCommand {
        LaunchCommand {
            program: self.program.clone(),
            args: vec!["auth".into(), "login".into()],
            env: base_env(),
            version: Some(self.version.clone()),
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
        if !extra_dirs.is_empty() {
            return Err(AdapterError::Unsupported {
                tool: OPENCODE,
                mode: "access to other task worktrees (choose anchor-only access)",
            });
        }
        if let Some(initial) = &prompts.initial {
            check_prompt("initial prompt", initial)?;
        }
        let mut program = self.program.clone();
        let mut args: Vec<OsString> = Vec::new();
        match (mode, &prompts.initial) {
            (SessionMode::Resume { native_id }, initial) => {
                if !valid_session_id(native_id) {
                    return Err(AdapterError::InvalidPrompt {
                        what: "OpenCode session ID",
                        reason: "not an OpenCode session ID",
                    });
                }
                match initial {
                    // Send the handoff with `run`, then open the TUI on the
                    // same conversation. The text, program and ID are
                    // positional parameters of the script, never shell text.
                    Some(text) => {
                        program = PathBuf::from("/bin/sh");
                        args.extend([
                            "-c".into(),
                            HANDOFF_THEN_TUI.into(),
                            "atreon-opencode-handoff".into(),
                            self.program.clone().into_os_string(),
                            native_id.into(),
                            text.into(),
                        ]);
                    }
                    None => args.extend(["--session".into(), native_id.into()]),
                }
            }
            (SessionMode::New { .. }, Some(text)) => {
                args.push("--prompt".into());
                args.push(text.into());
            }
            (SessionMode::New { .. }, None) => {}
        }
        Ok(LaunchCommand {
            program,
            args,
            env: base_env(),
            version: Some(self.version.clone()),
        })
    }
}

/// Sends a handoff to an existing session, then opens the TUI on it, even
/// if sending failed (the operator can repeat it there). `$1` is the
/// OpenCode executable, `$2` the session ID, `$3` the message.
const HANDOFF_THEN_TUI: &str = r#""$1" run --session "$2" "$3"; exec "$1" --session "$2""#;

/// How long `opencode session list` may take.
const LIST_TIMEOUT: Duration = Duration::from_secs(10);

/// An OpenCode conversation reported by `opencode session list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenCodeSession {
    pub id: String,
    pub created_at: OffsetDateTime,
}

/// OpenCode session IDs look like `ses_dcfb5d021ffeVS3gzFmVaYE9Yd`.
fn valid_session_id(id: &str) -> bool {
    id.len() <= 64
        && id.starts_with("ses_")
        && !id[4..].is_empty()
        && id[4..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

impl OpenCode {
    /// Titles of the conversations OpenCode reports for directory `cwd`
    /// (the `title` field of `opencode session list --format json`, which
    /// OpenCode generates from the first message), by session ID. Runs the
    /// same bounded command as [`Self::sessions_started_in`]; any failure
    /// yields none.
    pub fn conversation_titles(&self, cwd: &Path) -> Vec<(String, String)> {
        let Some(output) = self.list_sessions(cwd) else {
            return Vec::new();
        };
        let Ok(serde_json::Value::Array(items)) = serde_json::from_slice(&output) else {
            return Vec::new();
        };
        items
            .iter()
            .filter_map(|item| {
                let id = item.get("id")?.as_str()?;
                if !valid_session_id(id) || Path::new(item.get("directory")?.as_str()?) != cwd {
                    return None;
                }
                Some((id.to_owned(), clean_title(item.get("title")?.as_str()?)?))
            })
            .collect()
    }

    /// Conversations OpenCode reports for directory `cwd` that were created
    /// at or after `since`, oldest first. Runs `opencode session list
    /// --format json -n 20` in `cwd` with a minimal environment and a
    /// timeout; any failure yields an empty list.
    pub fn sessions_started_in(&self, cwd: &Path, since: OffsetDateTime) -> Vec<OpenCodeSession> {
        let Some(output) = self.list_sessions(cwd) else {
            return Vec::new();
        };
        let Ok(serde_json::Value::Array(items)) = serde_json::from_slice(&output) else {
            return Vec::new();
        };
        let mut found: Vec<OpenCodeSession> = items
            .iter()
            .filter_map(|item| {
                let id = item.get("id")?.as_str()?;
                if !valid_session_id(id) || Path::new(item.get("directory")?.as_str()?) != cwd {
                    return None;
                }
                let millis = item.get("created")?.as_i64()?;
                let created_at =
                    OffsetDateTime::from_unix_timestamp_nanos(i128::from(millis) * 1_000_000)
                        .ok()?;
                (created_at >= since).then(|| OpenCodeSession {
                    id: id.to_owned(),
                    created_at,
                })
            })
            .collect();
        found.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
        found
    }

    fn list_sessions(&self, cwd: &Path) -> Option<Vec<u8>> {
        let mut child = Command::new(&self.program)
            .args(["session", "list", "--format", "json", "-n", "20"])
            .current_dir(cwd)
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) | Err(_) => return None,
                Ok(None) if started.elapsed() > LIST_TIMEOUT => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        let mut out = Vec::new();
        std::io::Read::read_to_end(child.stdout.as_mut()?, &mut out).ok()?;
        Some(out)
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
        // `session list --format json` prints what `sessions.json` in the
        // current directory holds, like OpenCode's per-directory list.
        fs::write(
            &entry,
            "#!/bin/sh\n\
             if [ \"$1\" = --version ]; then echo '1.19.6'; exit 0; fi\n\
             if [ \"$1 $2\" = 'session list' ]; then cat sessions.json 2>/dev/null || echo '[]'; exit 0; fi\n\
             exit 3\n",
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
        assert!(!status.supports_extra_dirs && status.supports_resume);

        // Credentials: the file must exist and not be an empty object.
        let auth = oc.auth_file();
        if auth.starts_with(tmp.path()) {
            assert_eq!(status.credentials_found, Some(false));
            assert!(status.problem.unwrap().contains("sign in"));
            fs::create_dir_all(auth.parent().unwrap()).unwrap();
            fs::write(&auth, "{}").unwrap();
            assert!(!oc.credentials_found());
            fs::write(&auth, r#"{"opencode":{"type":"api"}}"#).unwrap();
            assert_eq!(oc.status().credentials_found, Some(true));
        }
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
            native_id: "ses_dcfb5d021ffeVS3gzFmVaYE9Yd".into(),
        };
        let args: Vec<_> = oc
            .command(&resume, &[], &prompts)
            .unwrap()
            .args
            .iter()
            .map(|a| a.to_str().unwrap().to_owned())
            .collect();
        let program = oc.program().display().to_string();
        assert_eq!(
            args,
            [
                "-c",
                HANDOFF_THEN_TUI,
                "atreon-opencode-handoff",
                program.as_str(),
                "ses_dcfb5d021ffeVS3gzFmVaYE9Yd",
                "Handoff for task-3: x"
            ]
        );
        assert_eq!(
            oc.command(&resume, &[], &prompts).unwrap().program,
            PathBuf::from("/bin/sh")
        );
        let plain: Vec<_> = oc
            .command(&resume, &[], &Prompts::default())
            .unwrap()
            .args
            .iter()
            .map(|a| a.to_str().unwrap().to_owned())
            .collect();
        assert_eq!(plain, ["--session", "ses_dcfb5d021ffeVS3gzFmVaYE9Yd"]);
        for bad in ["--last", "ses_", "ses_a b", "x"] {
            let mode = SessionMode::Resume {
                native_id: bad.into(),
            };
            assert!(
                matches!(
                    oc.command(&mode, &[], &Prompts::default()),
                    Err(AdapterError::InvalidPrompt { .. })
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn lists_sessions_created_in_a_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let oc = OpenCode::at(fake_opencode(tmp.path()), tmp.path()).unwrap();
        let wt = tmp.path().join("tasks/task-4/app");
        fs::create_dir_all(&wt).unwrap();
        let since = OffsetDateTime::from_unix_timestamp(1_796_106_000).unwrap();
        let ms = |s: i64| (since.unix_timestamp() + s) * 1000;
        fs::write(
            wt.join("sessions.json"),
            format!(
                r#"[
                  {{"id":"ses_new2","created":{},"directory":"{d}","title":"b"}},
                  {{"id":"ses_new1","created":{},"directory":"{d}","title":"a"}},
                  {{"id":"ses_old","created":{},"directory":"{d}","title":"old"}},
                  {{"id":"ses_other","created":{},"directory":"/elsewhere","title":"x"}},
                  {{"id":"not-a-session","created":{},"directory":"{d}","title":"x"}}
                ]"#,
                ms(20),
                ms(10),
                ms(-60),
                ms(30),
                ms(40),
                d = wt.display()
            ),
        )
        .unwrap();
        let found = oc.sessions_started_in(&wt, since);
        let ids: Vec<_> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["ses_new1", "ses_new2"]);
        let titles = oc.conversation_titles(&wt);
        assert!(titles.contains(&("ses_new1".into(), "a".into())));
        assert!(
            !titles
                .iter()
                .any(|(id, _)| id == "ses_other" || id == "not-a-session")
        );
        // A directory without sessions, or a failing command, yields none.
        assert!(oc.sessions_started_in(tmp.path(), since).is_empty());
    }
}
