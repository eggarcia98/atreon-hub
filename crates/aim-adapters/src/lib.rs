//! Native tool adapters.
//!
//! An adapter knows how to find a tool's executable for the service user,
//! report its version and readiness, and build the exact argument vector and
//! environment to launch it in an anchor worktree. It never runs the tool's
//! conversation itself and never calls a model. See `docs/AGENT_ADAPTERS.md`.

mod claude;
mod shell;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub use claude::{ClaudeCode, TESTED_CLAUDE_VERSIONS};
pub use shell::Shell;

/// Tool name of the built-in shell.
pub const SHELL: &str = "shell";
/// Tool name of Claude Code.
pub const CLAUDE_CODE: &str = "claude-code";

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

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}
