//! OpenAI Codex CLI adapter.
//!
//! Launch rules (verified against `codex --help` of Codex CLI 0.172.0 and
//! the Codex configuration reference):
//! - The process starts in the anchor worktree; other room worktrees are
//!   granted with one `--add-dir <DIR>` each.
//! - `--no-daemon` keeps the agent and its tools in the run's own process
//!   group. By default Codex (0.157 and later) hands work to a shared
//!   background server that outlives the terminal, which Stop could not end.
//! - `-c check_for_update_on_startup=false` keeps the version stable
//!   between launches.
//! - With extra directories (room scope over several repositories) the run
//!   uses `--sandbox workspace-write`: Codex refuses to start with
//!   `--add-dir` under its read-only default for untrusted directories, and
//!   workspace-write is the narrowest mode that allows the granted
//!   directories. Approvals are unchanged. Anchor-only runs pass no sandbox
//!   option and keep Codex's own default.
//! - Manager instructions go through `-c developer_instructions=<TOML
//!   string>`; this replaces a `developer_instructions` value in the service
//!   user's own Codex config for that run.
//! - `-c agents.max_depth=1` keeps subagents from starting subagents of
//!   their own (verified with 0.174.0, where multi-agent v1 is on by
//!   default; v2 ignores the key).
//! - A confirmed handoff is the positional prompt, last.
//! - Native resume: Codex cannot be given a session ID at launch, so the
//!   server learns it afterwards from Codex's own session files
//!   (`~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`, whose first line is a
//!   `session_meta` record with the ID and working directory; see
//!   [`Codex::sessions_started_in`]). It is never read from terminal
//!   output. Resume then runs `codex resume <id>`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::{
    AdapterError, CODEX, LaunchCommand, Prompts, SessionMode, ToolStatus, base_env, check_prompt,
    clean_title, find_in_path, is_executable, read_slice, read_version,
};

/// Versions whose launch, attach, stop, extra directories, instructions and
/// handoff were verified end to end. Other versions still launch, with a
/// visible warning.
/// Patterns as in [`crate::version_matches`]: every patch release of the
/// verified minor version (verified: 0.172.0).
pub const TESTED_CODEX_VERSIONS: &[&str] = &["0.172.*"];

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
        crate::version_matches(&self.version, TESTED_CODEX_VERSIONS)
    }

    pub fn status(&self) -> ToolStatus {
        let problem = if !self.logged_in {
            Some("Codex is not signed in for the service user; sign in from the Agents page".into())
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
            supports_resume: true,
            supports_extra_dirs: true,
            supports_initial_prompt: true,
            supports_system_prompt: true,
            problem,
        }
    }

    /// The native sign-in: `codex login --device-auth`, which shows a code
    /// to enter in the browser. Plain `codex login` waits for a browser
    /// redirect to `localhost` on the server, which a browser on the client
    /// cannot reach through the SSH tunnel. Codex writes the credentials
    /// itself; the manager never reads them. `--device-auth` is listed by
    /// `codex login --help` of Codex 0.172.0.
    pub fn sign_in_command(&self) -> LaunchCommand {
        LaunchCommand {
            program: self.program.clone(),
            args: vec!["login".into(), "--device-auth".into()],
            env: base_env(),
            version: Some(self.version.clone()),
        }
    }

    /// Builds the launch for `mode`: a new session, or `codex resume <id>`
    /// of a recorded session, granting `extra_dirs` and adding `prompts`.
    pub fn command(
        &self,
        mode: &SessionMode,
        extra_dirs: &[PathBuf],
        prompts: &Prompts,
    ) -> Result<LaunchCommand, AdapterError> {
        let resume_id = match mode {
            SessionMode::New { .. } => None,
            SessionMode::Resume { native_id } => {
                if uuid::Uuid::parse_str(native_id).is_err() {
                    return Err(AdapterError::InvalidPrompt {
                        what: "Codex session ID",
                        reason: "not a UUID",
                    });
                }
                Some(native_id)
            }
        };
        if let Some(initial) = &prompts.initial {
            check_prompt("initial prompt", initial)?;
        }
        if let Some(text) = &prompts.append_system {
            check_prompt("developer instructions", text)?;
        }
        let mut args: Vec<OsString> = Vec::new();
        if resume_id.is_some() {
            args.push("resume".into());
        }
        args.extend([
            "--no-daemon".into(),
            "-c".into(),
            "check_for_update_on_startup=false".into(),
            // Subagents cannot start subagents of their own (multi-agent v1,
            // the default in 0.174; v2 ignores the key).
            "-c".into(),
            "agents.max_depth=1".into(),
            "-c".into(),
            "tui.notifications=true".into(),
            "-c".into(),
            r#"tui.notification_method="bel""#.into(),
            "-c".into(),
            r#"tui.notification_condition="always""#.into(),
        ]);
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
        // Positionals last, after options that each take exactly one value:
        // the session to resume, then the first message.
        if let Some(id) = resume_id {
            args.push(id.into());
        }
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

/// Largest first line read from a Codex session file.
const MAX_META_LINE: u64 = 1024 * 1024;

/// A Codex conversation found in its session files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexSession {
    pub id: String,
    pub started_at: OffsetDateTime,
}

impl Codex {
    /// Conversations Codex recorded for working directory `cwd` that
    /// started at or after `since`, oldest first. Reads only the first line
    /// (`session_meta`) of `rollout-*.jsonl` files under
    /// `~/.codex/sessions/YYYY/MM/DD/`, in day folders from `since` on.
    /// Files that do not match the expected format are skipped.
    pub fn sessions_started_in(&self, cwd: &Path, since: OffsetDateTime) -> Vec<CodexSession> {
        let root = self.home.join(".codex/sessions");
        let since_day = since.date();
        let mut found = Vec::new();
        for year in list_dirs(&root) {
            for month in list_dirs(&year) {
                for day in list_dirs(&month) {
                    let Some(date) = folder_date(&root, &day) else {
                        continue;
                    };
                    // Day folders follow local time; allow one day of skew.
                    if date.next_day().is_some_and(|d| d < since_day) {
                        continue;
                    }
                    let Ok(entries) = std::fs::read_dir(&day) else {
                        continue;
                    };
                    for entry in entries.flatten() {
                        let name = entry.file_name();
                        let name = name.to_string_lossy();
                        if !(name.starts_with("rollout-") && name.ends_with(".jsonl")) {
                            continue;
                        }
                        if let Some(session) = read_session_meta(&entry.path(), cwd)
                            && session.started_at >= since
                        {
                            found.push(session);
                        }
                    }
                }
            }
        }
        found.sort_by(|a, b| a.started_at.cmp(&b.started_at).then(a.id.cmp(&b.id)));
        found
    }
}

/// How much of a session file is read for its title.
const TITLE_WINDOW: u64 = 1024 * 1024;
/// How much of the end of `session_index.jsonl` is read for thread names.
const INDEX_WINDOW: u64 = 4 * 1024 * 1024;

impl Codex {
    /// A title for conversation `native_id`, which started around
    /// `started`: the thread name Codex shows (named by Codex or renamed by
    /// the operator), from the last `{"id":...,"thread_name":...}` line for
    /// it in `~/.codex/session_index.jsonl` (only the last 4 MiB are read).
    /// Without one, the first message the operator typed, from the first
    /// `{"type":"event_msg","payload":{"type":"user_message","message":...}}`
    /// record in its `rollout-*-<id>.jsonl` file (only the first 1 MiB is
    /// read). Not yet verified against a Codex release; a file that does
    /// not match yields `None`.
    pub fn conversation_title(&self, native_id: &str, started: OffsetDateTime) -> Option<String> {
        uuid::Uuid::parse_str(native_id).ok()?;
        let index = self.home.join(".codex/session_index.jsonl");
        if let Some(name) = read_slice(&index, -(INDEX_WINDOW as i64), INDEX_WINDOW)
            .and_then(|text| thread_name(&text, native_id))
        {
            return Some(name);
        }
        let root = self.home.join(".codex/sessions");
        let suffix = format!("-{native_id}.jsonl");
        let first_day = started.date().previous_day()?;
        for year in list_dirs(&root) {
            for month in list_dirs(&year) {
                for day in list_dirs(&month) {
                    if folder_date(&root, &day).is_none_or(|d| d < first_day) {
                        continue;
                    }
                    let Ok(entries) = std::fs::read_dir(&day) else {
                        continue;
                    };
                    for entry in entries.flatten() {
                        let name = entry.file_name();
                        let name = name.to_string_lossy();
                        if name.starts_with("rollout-") && name.ends_with(&suffix) {
                            let text = read_slice(&entry.path(), 0, TITLE_WINDOW)?;
                            return first_user_message(&text);
                        }
                    }
                }
            }
        }
        None
    }
}

/// The newest thread name for `id` in `session_index.jsonl` text, where a
/// rename appends a line. A cut first line does not parse and is skipped.
fn thread_name(text: &str, id: &str) -> Option<String> {
    text.lines().rev().find_map(|line| {
        if !line.contains(id) {
            return None;
        }
        let value: serde_json::Value = serde_json::from_str(line).ok()?;
        if value.get("id")?.as_str()? != id {
            return None;
        }
        clean_title(value.get("thread_name")?.as_str()?)
    })
}

fn first_user_message(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        if !line.contains("\"user_message\"") {
            return None;
        }
        let value: serde_json::Value = serde_json::from_str(line).ok()?;
        if value.get("type")?.as_str()? != "event_msg" {
            return None;
        }
        let payload = value.get("payload")?;
        if payload.get("type")?.as_str()? != "user_message" {
            return None;
        }
        clean_title(payload.get("message")?.as_str()?)
    })
}

fn list_dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    dirs.sort();
    dirs
}

/// `<root>/YYYY/MM/DD` as a date.
fn folder_date(root: &Path, day: &Path) -> Option<time::Date> {
    let rel = day.strip_prefix(root).ok()?;
    let parts: Vec<&str> = rel.iter().filter_map(|p| p.to_str()).collect();
    let [y, m, d] = parts[..] else { return None };
    let month = time::Month::try_from(m.parse::<u8>().ok()?).ok()?;
    time::Date::from_calendar_date(y.parse().ok()?, month, d.parse().ok()?).ok()
}

/// The `session_meta` record on the first line of a session file, if it
/// belongs to `cwd`.
fn read_session_meta(path: &Path, cwd: &Path) -> Option<CodexSession> {
    use std::io::{BufRead, BufReader, Read};
    let file = std::fs::File::open(path).ok()?;
    let mut line = String::new();
    BufReader::new(file.take(MAX_META_LINE))
        .read_line(&mut line)
        .ok()?;
    let value: serde_json::Value = serde_json::from_str(line.trim_end()).ok()?;
    if value.get("type")?.as_str()? != "session_meta" {
        return None;
    }
    let payload = value.get("payload")?;
    if Path::new(payload.get("cwd")?.as_str()?) != cwd {
        return None;
    }
    let id = payload.get("id")?.as_str()?;
    uuid::Uuid::parse_str(id).ok()?;
    let started_at = OffsetDateTime::parse(payload.get("timestamp")?.as_str()?, &Rfc3339).ok()?;
    Some(CodexSession {
        id: id.to_owned(),
        started_at,
    })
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
        assert!(status.problem.unwrap().contains("sign in"));
        assert!(status.supports_resume);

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
            append_system: Some("Use \"atreon\".\nThanks\u{1}\\".into()),
            initial: Some("Handoff for room-2: x".into()),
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
                "agents.max_depth=1",
                "-c",
                "tui.notifications=true",
                "-c",
                r#"tui.notification_method="bel""#,
                "-c",
                r#"tui.notification_condition="always""#,
                "-c",
                "developer_instructions=\"Use \\\"atreon\\\".\\nThanks\\u0001\\\\\"",
                "--sandbox",
                "workspace-write",
                "--add-dir",
                "/r/a",
                "--add-dir",
                "/r/b",
                "Handoff for room-2: x"
            ]
        );
        // The value parses back to the exact text.
        let parsed: toml::Table = args[12].parse().unwrap();
        assert_eq!(
            parsed["developer_instructions"].as_str(),
            Some("Use \"atreon\".\nThanks\u{1}\\")
        );
        assert_eq!(cmd.version.as_deref(), Some("0.172.0"));

        // Anchor only: no sandbox option, Codex keeps its own default.
        let plain = codex.command(&new, &[], &Prompts::default()).unwrap();
        assert_eq!(plain.args.len(), 11);
        assert!(!plain.args.iter().any(|a| a == "--sandbox"));

        // Resume: the subcommand first, the exact ID after the options,
        // then the first message.
        let id = "01a22f6a-a85f-7a20-af57-7a62e4f3d7ca";
        let resume = SessionMode::Resume {
            native_id: id.into(),
        };
        let handoff = Prompts {
            initial: Some("Handoff for room-2: x".into()),
            append_system: None,
        };
        let args: Vec<_> = codex
            .command(&resume, &[PathBuf::from("/r/b")], &handoff)
            .unwrap()
            .args
            .iter()
            .map(|a| a.to_str().unwrap().to_owned())
            .collect();
        assert_eq!(args[0], "resume");
        assert_eq!(args[args.len() - 2], id);
        assert_eq!(args[args.len() - 1], "Handoff for room-2: x");
        assert!(args.contains(&"--add-dir".to_owned()));
        let bad = SessionMode::Resume {
            native_id: "--last".into(),
        };
        assert!(matches!(
            codex.command(&bad, &[], &Prompts::default()),
            Err(AdapterError::InvalidPrompt { .. })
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

    #[test]
    fn finds_sessions_started_in_a_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let codex = Codex::at(fake_codex(tmp.path()), &tmp.path().join("home")).unwrap();
        let day = tmp.path().join("home/.codex/sessions/2026/12/01");
        fs::create_dir_all(&day).unwrap();
        let meta = |id: &str, cwd: &str, at: &str| {
            format!(
                "{{\"timestamp\":\"{at}\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"session_id\":\"{id}\",\"timestamp\":\"{at}\",\"cwd\":\"{cwd}\",\"instructions\":\"x\"}}}}\n{{\"type\":\"event\"}}\n"
            )
        };
        let wt = "/r/rooms/room-2/frontend";
        let a = "01a22f6a-a85f-7a20-af57-7a62e4f3d7ca";
        let b = "01a22f6a-a85f-7a20-af57-7a62e4f3d7cb";
        fs::write(
            day.join(format!("rollout-1-{a}.jsonl")),
            meta(a, wt, "2026-12-01T10:05:00Z"),
        )
        .unwrap();
        fs::write(
            day.join(format!("rollout-2-{b}.jsonl")),
            meta(b, wt, "2026-12-01T10:01:00Z"),
        )
        .unwrap();
        // Another directory, an older session, and files to ignore.
        fs::write(
            day.join("rollout-3-other.jsonl"),
            meta(a, "/elsewhere", "2026-12-01T10:02:00Z"),
        )
        .unwrap();
        fs::write(
            day.join("rollout-4-old.jsonl"),
            meta(b, wt, "2026-12-01T09:00:00Z"),
        )
        .unwrap();
        fs::write(day.join("rollout-5-broken.jsonl"), "not json\n").unwrap();
        fs::write(day.join("notes.txt"), "x").unwrap();
        fs::create_dir_all(tmp.path().join("home/.codex/sessions/2026/11/01")).unwrap();

        let since = OffsetDateTime::parse("2026-12-01T10:00:00Z", &Rfc3339).unwrap();
        let found = codex.sessions_started_in(Path::new(wt), since);
        let ids: Vec<_> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, [b, a], "oldest first, only this directory and time");
        assert!(
            codex
                .sessions_started_in(Path::new("/nowhere"), since)
                .is_empty()
        );
    }

    #[test]
    fn titles_a_conversation_by_its_first_message() {
        let tmp = tempfile::tempdir().unwrap();
        let codex = Codex::at(fake_codex(tmp.path()), &tmp.path().join("home")).unwrap();
        let id = "0199a213-81c0-7800-8aa1-bbab2a035a53";
        let day = tmp.path().join("home/.codex/sessions/2026/12/01");
        fs::create_dir_all(&day).unwrap();
        fs::write(
            day.join(format!("rollout-2026-12-01T10-00-00-{id}.jsonl")),
            concat!(
                "{\"type\":\"session_meta\",\"payload\":{}}\n",
                "{\"type\":\"response_item\",\"payload\":{\"type\":\"user_message\"}}\n",
                "{\"type\":\"event_msg\",\"payload\":{\"type\":\"user_message\",\"message\":\"Add the export button\"}}\n",
            ),
        )
        .unwrap();
        let started = OffsetDateTime::parse("2026-12-01T10:00:00Z", &Rfc3339).unwrap();
        assert_eq!(
            codex.conversation_title(id, started).as_deref(),
            Some("Add the export button")
        );
        let later = OffsetDateTime::parse("2026-12-05T10:00:00Z", &Rfc3339).unwrap();
        assert_eq!(codex.conversation_title(id, later), None);

        // The thread name Codex shows wins; the newest line for the ID.
        fs::write(
            tmp.path().join("home/.codex/session_index.jsonl"),
            format!(
                "{{\"id\":\"{id}\",\"thread_name\":\"Export\",\"updated_at\":\"2026-12-01T10:01:00Z\"}}\n\
                 {{\"id\":\"0199a213-81c0-7800-8aa1-000000000000\",\"thread_name\":\"Other\"}}\n\
                 {{\"id\":\"{id}\",\"thread_name\":\"Check UX improvements\",\"updated_at\":\"2026-12-01T11:00:00Z\"}}\n"
            ),
        )
        .unwrap();
        assert_eq!(
            codex.conversation_title(id, started).as_deref(),
            Some("Check UX improvements")
        );
    }
}
