//! Native tool adapters.
//!
//! An adapter knows how to find a tool's executable for the service user,
//! report its version and readiness, and build the exact argument vector and
//! environment to launch it in an anchor worktree. It never runs the tool's
//! conversation itself and never calls a model. See `docs/contributing/architecture.md` ("Adapters").

mod agents;
mod claude;
mod codex;
mod install;
mod opencode;
mod shell;
mod skills;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use agents::{
    AGENT_TOOLS, AgentError, AgentLayout, AgentSettings, DefaultSubagent, DefaultsResult,
    OrchestratorFile, OrchestratorSetting, Subagent, SubagentDetail, SubagentInput, add_subagent,
    default_orchestrator, default_subagents, delete_subagent, effort_levels,
    install_default_subagents, list_subagents, load_settings as load_agent_settings,
    orchestrator_file, read_subagent, remove_orchestrator, set_orchestrator, set_subagent_enabled,
    sync_at_start as sync_agents_at_start, update_subagent, write_orchestrator,
};
pub use claude::{ClaudeCode, TESTED_CLAUDE_VERSIONS};
pub use codex::{Codex, CodexSession, TESTED_CODEX_VERSIONS};
pub use install::{GOOGLE_CHROME, Installer, chrome_unsupported};
pub use opencode::{OpenCode, OpenCodeSession, TESTED_OPENCODE_VERSIONS};
pub use shell::Shell;
pub use skills::{
    MANAGED_MARKER, ManagedSkill, NewSkill, Skill, SkillChange, SkillCopy, SkillDetail, SkillError,
    SkillRoot, SkillUpdate, add_skill, delete_skill, install_managed_skill,
    managed_skill_locations, read_skill, remove_managed_skill, scan as scan_skills,
    skill_destinations, skill_roots, update_skill,
};

/// Whether `version` matches one of the tested version patterns.
///
/// A pattern is a dotted version whose last part may be `*`: `2.1.*`
/// accepts every patch release of 2.1 (`2.1.0`, `2.1.335`), and `2.1.332`
/// accepts only itself. A pattern never matches a different major or
/// minor version, where command-line options and session files are most
/// likely to change.
pub fn version_matches(version: &str, patterns: &[&str]) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    patterns.iter().any(|pattern| {
        let want: Vec<&str> = pattern.split('.').collect();
        match want.split_last() {
            Some((&"*", fixed)) => parts.len() > fixed.len() && parts[..fixed.len()] == *fixed,
            _ => parts == want,
        }
    })
}

/// Tool name of the built-in shell.
pub const SHELL: &str = "shell";
/// Tool name of Claude Code.
pub const CLAUDE_CODE: &str = "claude-code";
/// Tool name of the OpenAI Codex CLI.
pub const CODEX: &str = "codex";
/// Tool name of OpenCode.
pub const OPENCODE: &str = "opencode";

/// Errors raised while detecting or preparing a tool.
#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error("{tool} is not installed for this user (looked for {looked_for})")]
    NotInstalled {
        tool: &'static str,
        looked_for: String,
    },
    #[error("could not run {program}: {source}")]
    Run {
        program: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("unexpected output from `{program} --version`: {output:?}")]
    Version { program: PathBuf, output: String },
    #[error("{tool} does not support {mode}")]
    Unsupported {
        tool: &'static str,
        mode: &'static str,
    },
    #[error("invalid {what}: {reason}")]
    InvalidPrompt {
        what: &'static str,
        reason: &'static str,
    },
}

/// How to start or continue a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionMode {
    /// A new conversation with this provider-native ID (pre-assigned).
    New { native_id: String },
    /// Continue exactly this provider-native conversation.
    Resume { native_id: String },
}

/// Text the manager adds to a launch. Both are argument-vector elements,
/// never shell text, and neither is logged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prompts {
    /// Appended to the tool's system prompt (for example, how to record a
    /// finding).
    pub append_system: Option<String>,
    /// The first user message of a new session (a confirmed handoff).
    pub initial: Option<String>,
}

/// A fully built launch: absolute program, argument vector and complete
/// environment. Never interpreted by a shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchCommand {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
    /// Version of `program` at build time, recorded with the run.
    pub version: Option<String>,
}

/// Readiness of one tool, shown before launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolStatus {
    pub name: &'static str,
    pub available: bool,
    pub program: Option<PathBuf>,
    pub version: Option<String>,
    /// The version is in the adapter's tested list.
    pub tested: bool,
    /// Provider credentials were found for the service user. `None` when
    /// the tool needs none.
    pub credentials_found: Option<bool>,
    pub supports_resume: bool,
    pub supports_extra_dirs: bool,
    /// Accepts an initial prompt (handoff delivery) for a new session.
    pub supports_initial_prompt: bool,
    /// Accepts text appended to its system prompt.
    pub supports_system_prompt: bool,
    pub problem: Option<String>,
}

/// Environment variables passed through from the server to every tool.
const BASE_ENV: &[&str] = &["HOME", "USER", "LOGNAME", "PATH", "LANG"];

/// The server's own values for [`BASE_ENV`].
fn base_env() -> Vec<(OsString, OsString)> {
    BASE_ENV
        .iter()
        .filter_map(|k| std::env::var_os(k).map(|v| (OsString::from(k), v)))
        .collect()
}

/// Finds an executable named `name` in the directories of `path_var`.
fn find_in_path(name: &str, path_var: Option<OsString>) -> Option<PathBuf> {
    std::env::split_paths(&path_var?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

/// The longest conversation title returned, in characters.
const MAX_TITLE_CHARS: usize = 80;

/// A conversation title from a tool's own records, made safe to display:
/// the first line, control characters removed, spaces collapsed, at most
/// [`MAX_TITLE_CHARS`] characters. `None` when nothing is left. The text is
/// shown to the operator only, never acted on.
pub(crate) fn clean_title(raw: &str) -> Option<String> {
    let line = raw.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut out = String::new();
    for word in line.split_whitespace() {
        let word: String = word.chars().filter(|c| !c.is_control()).collect();
        if word.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&word);
    }
    if out.is_empty() {
        return None;
    }
    if out.chars().count() > MAX_TITLE_CHARS {
        out = out
            .chars()
            .take(MAX_TITLE_CHARS - 1)
            .collect::<String>()
            .trim_end()
            .to_owned();
        out.push('…');
    }
    Some(out)
}

/// Reads at most `max` bytes of `path` starting at `from` (0 = start;
/// negative = that many bytes before the end), as lossy UTF-8.
pub(crate) fn read_slice(path: &Path, from: i64, max: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    if from < 0 {
        let len = file.metadata().ok()?.len();
        let start = len.saturating_sub(from.unsigned_abs());
        file.seek(SeekFrom::Start(start)).ok()?;
    }
    let mut buf = Vec::new();
    file.take(max).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// A prompt must have text, must not start with `-` (it would be parsed as
/// an option) and cannot contain NUL (not representable in an argument).
pub(crate) fn check_prompt(what: &'static str, text: &str) -> Result<(), AdapterError> {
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

/// Runs `<program> --version` with a minimal environment plus `extra_env`
/// and returns the first token that is a dotted version number, for
/// example `2.1.332` from `2.1.332 (Claude Code)` or `0.172.0` from
/// `codex-cli 0.172.0`.
pub(crate) fn read_version(
    program: &Path,
    home: &Path,
    extra_env: &[(&str, &str)],
) -> Result<String, AdapterError> {
    let run = || {
        Command::new(program)
            .arg("--version")
            .env_clear()
            .env("HOME", home)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .envs(extra_env.iter().copied())
            .stdin(Stdio::null())
            .output()
    };
    // A file that is still open for writing cannot be executed ("text file
    // busy"), for example while a tool updates itself, or briefly after it
    // was written when another thread forks. Wait a moment and retry.
    let mut attempts = 0;
    let out = loop {
        match run() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && attempts < 40 => {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            other => {
                break other.map_err(|source| AdapterError::Run {
                    program: program.to_owned(),
                    source,
                })?;
            }
        }
    };
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let is_version = |token: &&str| {
        token.contains('.')
            && token
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    };
    // Only the first line, so a release note cannot supply a version.
    let first_line = text.lines().next().unwrap_or("");
    match first_line.split_whitespace().find(is_version) {
        Some(version) if out.status.success() => Ok(version.to_owned()),
        _ => Err(AdapterError::Version {
            program: program.to_owned(),
            output: text,
        }),
    }
}

#[cfg(test)]
mod title_tests {
    use super::clean_title;

    #[test]
    fn cleans_titles_for_display() {
        assert_eq!(
            clean_title("  \n Fix  the\tlogin \x1b[31mbug\nmore"),
            Some("Fix the login [31mbug".into())
        );
        assert_eq!(clean_title(" \n\t "), None);
        let long = "word ".repeat(40);
        let t = clean_title(&long).unwrap();
        assert!(t.chars().count() <= 80 && t.ends_with('…'));
    }
}

#[cfg(test)]
mod version_tests {
    use super::version_matches;

    #[test]
    fn patterns_accept_patch_releases_only() {
        let p = &["2.1.*"];
        assert!(version_matches("2.1.0", p));
        assert!(version_matches("2.1.335", p));
        assert!(!version_matches("2.2.0", p));
        assert!(!version_matches("3.1.0", p));
        assert!(!version_matches("2.1", p));
        assert!(!version_matches("2.10.1", p));
        assert!(version_matches("0.172.4", &["0.172.*"]));
        assert!(!version_matches("0.173.0", &["0.172.*"]));
        assert!(version_matches("1.19.6", &["1.19.6"]));
        assert!(!version_matches("1.19.7", &["1.19.6"]));
    }
}
