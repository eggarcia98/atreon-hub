//! Custom subagents and the orchestrator instructions of each agent.
//!
//! A **subagent** is one file in the agent's own folder (verified against
//! Claude Code 2.1.353, Codex 0.174.0 and OpenCode 1.19.6):
//!
//! | Agent | Folder | Format |
//! |---|---|---|
//! | Claude Code | `~/.claude/agents/<name>.md` | YAML front matter (`name`, `description`, `model`, `effort`), the body is the prompt |
//! | Codex | `~/.codex/agents/<name>.toml` | TOML (`name`, `description`, `developer_instructions`, `model`, `model_reasoning_effort`) |
//! | OpenCode | `~/.config/opencode/agents/<name>.md` | YAML front matter (`description`, `mode`, `model`, `variant`), the body is the prompt |
//!
//! OpenCode's current documentation describes its version 2 format; 1.19
//! reads the version 1 fields written here, and version 2 translates them.
//!
//! A subagent that is turned off is moved, unchanged, to the instance's
//! `data/agents/disabled/<agent>/` folder, where no agent reads it, and
//! moved back when it is turned on. Codex has no other way to turn off one
//! agent, so every agent works the same way.
//!
//! The **orchestrator** is not a subagent: it is the instructions the main
//! conversation always loads.
//!
//! | Agent | Where |
//! |---|---|
//! | Claude Code | `~/.claude/rules/atreon-orchestrator.md`, a file of its own (Claude Code loads every file in `~/.claude/rules/`) |
//! | Codex | a marked block in `~/.codex/AGENTS.md` |
//! | OpenCode | a marked block in `~/.config/opencode/AGENTS.md` |
//!
//! Text outside the block is never changed, and a file the hub did not
//! write is never replaced. Whether each orchestrator is on, and its text,
//! are kept in `data/agents.json`.
//!
//! Nothing here runs a tool or follows instructions inside these files:
//! they are read as data.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::skills::{display, fingerprint, unquote};
use crate::{CLAUDE_CODE, CODEX, OPENCODE};

/// The agents that have subagents and an orchestrator, in display order.
pub const AGENT_TOOLS: [&str; 3] = [CLAUDE_CODE, CODEX, OPENCODE];

/// Largest agent file read or written.
const MAX_FILE: u64 = 128 * 1024;
/// Largest instructions accepted.
const MAX_INSTRUCTIONS: usize = 60 * 1024;
/// Longest description.
const MAX_DESCRIPTION: usize = 1024;
/// Longest model name.
const MAX_MODEL: usize = 128;
/// Codex stops reading `AGENTS.md` files after this many bytes.
const CODEX_DOC_LIMIT: u64 = 32 * 1024;

/// First body line of a subagent the hub installed as a default.
pub const DEFAULT_SUBAGENT_MARKER: &str = "<!-- Atreon Hub default subagent -->";
/// First line of a default Codex subagent file.
const DEFAULT_SUBAGENT_TOML_MARKER: &str = "# Atreon Hub default subagent";
/// First line of Claude Code's orchestrator file.
const ORCHESTRATOR_FILE_MARKER: &str = "<!-- Managed by Atreon Hub from the Agents page: rewritten when the orchestrator is saved and removed when it is turned off. Edits made here are lost. -->";
const BLOCK_BEGIN: &str = "<!-- BEGIN Atreon Hub orchestrator: managed from the Agents page; edits inside this block are replaced -->";
const BLOCK_END: &str = "<!-- END Atreon Hub orchestrator -->";

/// Where one instance keeps and finds agent files.
#[derive(Debug, Clone, Copy)]
pub struct AgentLayout<'a> {
    /// Home of the service user.
    pub home: &'a Path,
    /// `$XDG_CONFIG_HOME`, if set.
    pub config_home: Option<&'a Path>,
    /// The instance's `data/` folder.
    pub data_dir: &'a Path,
}

impl AgentLayout<'_> {
    fn config(&self) -> PathBuf {
        self.config_home
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.home.join(".config"))
    }

    /// The folder `tool` reads its global subagents from.
    pub fn agents_dir(&self, tool: &str) -> PathBuf {
        match tool {
            CLAUDE_CODE => self.home.join(".claude/agents"),
            CODEX => self.home.join(".codex/agents"),
            _ => self.config().join("opencode/agents"),
        }
    }

    /// Where the hub keeps the subagents of `tool` that are turned off.
    pub fn disabled_dir(&self, tool: &str) -> PathBuf {
        self.data_dir.join("agents/disabled").join(tool)
    }

    fn state_path(&self) -> PathBuf {
        self.data_dir.join("agents.json")
    }

    /// The file that holds the orchestrator of `tool`.
    pub fn orchestrator_path(&self, tool: &str) -> PathBuf {
        match tool {
            CLAUDE_CODE => self.home.join(".claude/rules/atreon-orchestrator.md"),
            CODEX => self.home.join(".codex/AGENTS.md"),
            _ => self.config().join("opencode/AGENTS.md"),
        }
    }

    fn show(&self, path: &Path) -> String {
        display(self.home, path)
    }
}

/// Why a subagent or orchestrator could not be changed.
#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error("{0}")]
    Invalid(String),
    #[error("{name} already exists at {location}; it is never replaced")]
    Exists { name: String, location: String },
    #[error("no subagent named {0}")]
    NotFound(String),
    #[error("{0} changed since it was opened; reopen it and edit again")]
    Changed(String),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> AgentError + '_ {
    move |source| AgentError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn check_tool(tool: &str) -> Result<&'static str, AgentError> {
    AGENT_TOOLS
        .iter()
        .copied()
        .find(|t| *t == tool)
        .ok_or_else(|| AgentError::Invalid(format!("unknown agent {tool:?}")))
}

fn extension(tool: &str) -> &'static str {
    if tool == CODEX { "toml" } else { "md" }
}

/// Reasoning effort values each agent accepts; OpenCode takes the model's
/// own variant names, so any short word.
pub fn effort_levels(tool: &str) -> &'static [&'static str] {
    match tool {
        CLAUDE_CODE => &["low", "medium", "high", "xhigh", "max"],
        CODEX => &["low", "medium", "high", "xhigh", "max", "ultra"],
        _ => &[],
    }
}

// ---------------------------------------------------------------------------
// Subagents

/// A subagent as listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subagent {
    pub tool: &'static str,
    pub name: String,
    pub description: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Display color as the file sets it: a Claude Code color name or an
    /// OpenCode hex value. Codex has none.
    pub color: Option<String>,
    /// In the agent's folder (on) or in the hub's disabled folder (off).
    pub enabled: bool,
    /// Installed by the hub as one of its defaults.
    pub default: bool,
    /// The file, as shown to the operator.
    pub location: String,
    /// A link or an unreadable file: shown, never changed.
    pub read_only: bool,
    pub problems: Vec<String>,
}

/// A subagent opened for editing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentDetail {
    pub summary: Subagent,
    pub instructions: String,
    /// Changes whenever the file changes.
    pub version: String,
}

/// What the operator writes for a subagent.
#[derive(Debug, Clone)]
pub struct SubagentInput<'a> {
    pub description: &'a str,
    /// Empty: the agent's default (Claude Code and OpenCode use the main
    /// conversation's model).
    pub model: &'a str,
    /// Empty: the model's default.
    pub effort: &'a str,
    pub instructions: &'a str,
}

/// The fields read from a subagent file.
#[derive(Debug, Default)]
struct Parsed {
    name: Option<String>,
    description: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    color: Option<String>,
    instructions: String,
    default: bool,
    mode: Option<String>,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

fn check_name(name: &str) -> Result<(), AgentError> {
    if valid_name(name) {
        Ok(())
    } else {
        Err(AgentError::Invalid(
            "the name must be 1-64 lowercase letters, digits and single hyphens, such as code-reviewer"
                .into(),
        ))
    }
}

struct Checked {
    description: String,
    model: Option<String>,
    effort: Option<String>,
    instructions: String,
}

fn check_input(tool: &str, input: &SubagentInput<'_>) -> Result<Checked, AgentError> {
    let description = input.description.trim();
    if description.is_empty() || description.chars().count() > MAX_DESCRIPTION {
        return Err(AgentError::Invalid(format!(
            "the description must be 1-{MAX_DESCRIPTION} characters"
        )));
    }
    if description.chars().any(char::is_control) {
        return Err(AgentError::Invalid(
            "the description must be one line".into(),
        ));
    }
    let model = input.model.trim();
    if model.len() > MAX_MODEL
        || !model
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/:@#[]".contains(&b))
    {
        return Err(AgentError::Invalid(format!(
            "the model must be at most {MAX_MODEL} letters, digits and . _ - / : @ # [ ]"
        )));
    }
    let effort = input.effort.trim();
    let levels = effort_levels(tool);
    if !effort.is_empty() {
        let ok = if levels.is_empty() {
            effort.len() <= 32
                && effort
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        } else {
            levels.contains(&effort)
        };
        if !ok {
            return Err(AgentError::Invalid(if levels.is_empty() {
                "the variant must be one short word, such as high".into()
            } else {
                format!("the effort must be one of {}", levels.join(", "))
            }));
        }
    }
    let instructions = input.instructions.trim_matches(['\n', '\r']).to_owned();
    if instructions.trim().is_empty() {
        return Err(AgentError::Invalid(
            "write the subagent's instructions".into(),
        ));
    }
    if instructions.len() > MAX_INSTRUCTIONS || instructions.contains('\0') {
        return Err(AgentError::Invalid(format!(
            "the instructions must be at most {} KiB of text",
            MAX_INSTRUCTIONS / 1024
        )));
    }
    let some = |s: &str| (!s.is_empty()).then(|| s.to_owned());
    Ok(Checked {
        description: description.to_owned(),
        model: some(model),
        effort: some(effort),
        instructions,
    })
}

/// Front matter lines and body of a Markdown agent file.
fn split_markdown(text: &str) -> Option<(Vec<String>, String)> {
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut front = Vec::new();
    let mut closed = false;
    for line in lines.by_ref() {
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        front.push(line.to_owned());
    }
    if !closed {
        return None;
    }
    let body = lines.collect::<Vec<_>>().join("\n");
    Some((front, body))
}

/// The value of a top-level key: a plain or quoted line, or a `|`/`>` block.
fn front_value(front: &[String], key: &str) -> Option<String> {
    let mut i = 0;
    while i < front.len() {
        let line = &front[i];
        i += 1;
        if line.starts_with([' ', '\t']) {
            continue;
        }
        let Some((k, value)) = line.split_once(':') else {
            continue;
        };
        if k.trim() != key {
            continue;
        }
        let value = value.trim();
        let text = if value.starts_with(['|', '>']) {
            let folded = value.starts_with('>');
            let mut parts = Vec::new();
            while i < front.len()
                && (front[i].starts_with([' ', '\t']) || front[i].trim().is_empty())
            {
                parts.push(front[i].trim().to_owned());
                i += 1;
            }
            parts
                .join(if folded { " " } else { "\n" })
                .trim()
                .to_owned()
        } else {
            unquote(value)
        };
        return (!text.is_empty()).then_some(text);
    }
    None
}

/// `front` without the given top-level keys and the lines that continue them.
fn without_keys(front: &[String], keys: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skipping = false;
    for line in front {
        let indented = line.starts_with([' ', '\t']);
        if skipping && (indented || line.trim().is_empty()) {
            continue;
        }
        skipping = !indented
            && line
                .split_once(':')
                .is_some_and(|(k, _)| keys.contains(&k.trim()));
        if !skipping {
            out.push(line.clone());
        }
    }
    out
}

/// The front matter keys the hub writes for a Markdown agent.
fn managed_keys(tool: &str) -> &'static [&'static str] {
    if tool == CLAUDE_CODE {
        &["name", "description", "model", "effort"]
    } else {
        &["description", "model", "variant"]
    }
}

fn effort_key(tool: &str) -> &'static str {
    if tool == CLAUDE_CODE {
        "effort"
    } else {
        "variant"
    }
}

fn strip_marker(body: &str) -> (bool, String) {
    let trimmed = body.trim_start_matches(['\n', '\r']);
    match trimmed.strip_prefix(DEFAULT_SUBAGENT_MARKER) {
        Some(rest) => (true, rest.trim_start_matches(['\n', '\r']).to_owned()),
        None => (false, trimmed.to_owned()),
    }
}

fn parse(tool: &str, text: &str) -> Result<Parsed, String> {
    if tool == CODEX {
        let default = text
            .lines()
            .next()
            .is_some_and(|l| l.trim() == DEFAULT_SUBAGENT_TOML_MARKER);
        let table: toml::Table = text
            .parse()
            .map_err(|e: toml::de::Error| format!("not valid TOML: {}", e.message()))?;
        let get = |k: &str| {
            table
                .get(k)
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .filter(|s| !s.trim().is_empty())
        };
        return Ok(Parsed {
            name: get("name"),
            description: get("description"),
            model: get("model"),
            effort: get("model_reasoning_effort"),
            color: None,
            instructions: get("developer_instructions").unwrap_or_default(),
            default,
            mode: None,
        });
    }
    let (front, body) = split_markdown(text).ok_or("no front matter")?;
    let (default, instructions) = strip_marker(&body);
    Ok(Parsed {
        name: front_value(&front, "name"),
        description: front_value(&front, "description"),
        model: front_value(&front, "model"),
        effort: front_value(&front, effort_key(tool)),
        color: front_value(&front, "color"),
        instructions: instructions.trim_end().to_owned(),
        default,
        mode: front_value(&front, "mode"),
    })
}

fn yaml_string(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The file text for a subagent. `old` is the current file, whose other
/// fields are kept; `None` writes a new file with the hub's settings for a
/// subagent (no nested subagents).
fn compose(
    tool: &str,
    name: &str,
    fields: &Checked,
    default: bool,
    old: Option<&str>,
) -> Result<String, AgentError> {
    if tool == CODEX {
        let mut table: toml::Table = match old {
            Some(text) => text
                .parse()
                .map_err(|_| AgentError::Invalid(format!("{name} is not valid TOML")))?,
            None => toml::Table::new(),
        };
        table.insert("name".into(), name.into());
        table.insert("description".into(), fields.description.clone().into());
        match &fields.model {
            Some(m) => table.insert("model".into(), m.clone().into()),
            None => table.remove("model"),
        };
        match &fields.effort {
            Some(e) => table.insert("model_reasoning_effort".into(), e.clone().into()),
            None => table.remove("model_reasoning_effort"),
        };
        table.insert(
            "developer_instructions".into(),
            fields.instructions.clone().into(),
        );
        let body = toml::to_string(&table).map_err(|e| AgentError::Invalid(e.to_string()))?;
        return Ok(if default {
            format!("{DEFAULT_SUBAGENT_TOML_MARKER}\n{body}")
        } else {
            body
        });
    }
    let kept = match old {
        Some(text) => {
            let (front, _) = split_markdown(text)
                .ok_or_else(|| AgentError::Invalid(format!("{name} has no front matter")))?;
            without_keys(&front, managed_keys(tool))
        }
        None if tool == CLAUDE_CODE => vec!["disallowedTools: Agent".to_owned()],
        None => vec![
            "mode: subagent".to_owned(),
            "permission:".to_owned(),
            "  task: deny".to_owned(),
        ],
    };
    let mut text = String::from("---\n");
    if tool == CLAUDE_CODE {
        text.push_str(&format!("name: {name}\n"));
    }
    text.push_str(&format!(
        "description: {}\n",
        yaml_string(&fields.description)
    ));
    if let Some(model) = &fields.model {
        text.push_str(&format!("model: {}\n", yaml_string(model)));
    }
    if let Some(effort) = &fields.effort {
        text.push_str(&format!("{}: {effort}\n", effort_key(tool)));
    }
    for line in kept {
        text.push_str(&line);
        text.push('\n');
    }
    text.push_str("---\n\n");
    if default {
        text.push_str(DEFAULT_SUBAGENT_MARKER);
        text.push_str("\n\n");
    }
    text.push_str(fields.instructions.trim_end());
    text.push('\n');
    Ok(text)
}

/// Agent files directly in `dir`, by name (the file stem).
fn agent_files(dir: &Path, ext: &str) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let path = e.path();
            let file = e.file_name().to_string_lossy().into_owned();
            if file.starts_with('.') {
                return None;
            }
            let stem = file.strip_suffix(&format!(".{ext}"))?.to_owned();
            // A regular file, or a link to one.
            std::fs::metadata(&path)
                .ok()?
                .is_file()
                .then_some((stem, path))
        })
        .collect();
    out.sort();
    out
}

fn read_limited(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > MAX_FILE {
        return Err(format!("larger than {} KiB", MAX_FILE / 1024));
    }
    let mut text = String::new();
    file.take(MAX_FILE)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    Ok(text)
}

struct FoundAgent {
    summary: Subagent,
    path: PathBuf,
    text: Option<String>,
    parsed: Parsed,
}

fn load_one(
    layout: &AgentLayout<'_>,
    tool: &'static str,
    name: String,
    path: PathBuf,
    enabled: bool,
) -> FoundAgent {
    let is_link = std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink());
    let mut problems = Vec::new();
    let text = match read_limited(&path) {
        Ok(t) => Some(t),
        Err(why) => {
            problems.push(why);
            None
        }
    };
    let parsed = match text.as_deref().map(|t| parse(tool, t)) {
        Some(Ok(p)) => p,
        Some(Err(why)) => {
            problems.push(why);
            Parsed::default()
        }
        None => Parsed::default(),
    };
    if text.is_some() {
        if parsed.description.is_none() {
            problems.push("no description: the agent cannot tell when to use it".into());
        }
        if let Some(other) = parsed.name.as_deref().filter(|n| *n != name) {
            problems.push(format!("the file names it {other}"));
        }
        if tool == CODEX && parsed.instructions.trim().is_empty() {
            problems.push("no developer_instructions: Codex refuses the file".into());
        }
        if tool == OPENCODE && parsed.mode.as_deref().is_some_and(|m| m == "primary") {
            problems.push("mode is primary: OpenCode does not offer it as a subagent".into());
        }
    }
    if is_link {
        problems.push("a link: the hub does not change it".into());
    }
    FoundAgent {
        summary: Subagent {
            tool,
            name,
            description: parsed.description.clone(),
            model: parsed.model.clone(),
            effort: parsed.effort.clone(),
            color: parsed.color.clone(),
            enabled,
            default: parsed.default,
            location: layout.show(&path),
            read_only: is_link || text.is_none(),
            problems,
        },
        path,
        text,
        parsed,
    }
}

fn scan_tool(layout: &AgentLayout<'_>, tool: &'static str) -> Vec<FoundAgent> {
    let ext = extension(tool);
    let mut out: Vec<FoundAgent> = Vec::new();
    for (dir, enabled) in [
        (layout.agents_dir(tool), true),
        (layout.disabled_dir(tool), false),
    ] {
        for (name, path) in agent_files(&dir, ext) {
            if let Some(on) = out.iter_mut().find(|f| f.summary.name == name) {
                on.summary.problems.push(format!(
                    "a copy that is turned off is also kept at {}",
                    layout.show(&path)
                ));
                continue;
            }
            out.push(load_one(layout, tool, name, path, enabled));
        }
    }
    out.sort_by(|a, b| a.summary.name.cmp(&b.summary.name));
    out
}

/// Every subagent of `tool`, on and off, sorted by name.
pub fn list_subagents(layout: &AgentLayout<'_>, tool: &str) -> Result<Vec<Subagent>, AgentError> {
    let tool = check_tool(tool)?;
    Ok(scan_tool(layout, tool)
        .into_iter()
        .map(|f| f.summary)
        .collect())
}

fn find(
    layout: &AgentLayout<'_>,
    tool: &'static str,
    name: &str,
) -> Result<FoundAgent, AgentError> {
    scan_tool(layout, tool)
        .into_iter()
        .find(|f| f.summary.name == name)
        .ok_or_else(|| AgentError::NotFound(name.to_owned()))
}

fn version_of(found: &FoundAgent) -> String {
    let path = found.path.display().to_string();
    fingerprint([(path.as_str(), found.text.as_deref().unwrap_or(""))].into_iter())
}

/// Reads one subagent to edit it.
pub fn read_subagent(
    layout: &AgentLayout<'_>,
    tool: &str,
    name: &str,
) -> Result<SubagentDetail, AgentError> {
    let tool = check_tool(tool)?;
    let found = find(layout, tool, name)?;
    Ok(SubagentDetail {
        version: version_of(&found),
        instructions: found.parsed.instructions.clone(),
        summary: found.summary,
    })
}

/// Replaces `path` with `text` through a temporary file in the same folder.
fn write_atomic(path: &Path, text: &str) -> Result<(), AgentError> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.atreon-tmp"));
    std::fs::write(&tmp, text).map_err(io_err(&tmp))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        AgentError::Io {
            path: path.to_path_buf(),
            source: e,
        }
    })
}

/// Creates `path` with `text`; fails if anything is there.
fn write_new(path: &Path, text: &str) -> Result<(), AgentError> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                AgentError::Exists {
                    name: path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    location: path.display().to_string(),
                }
            } else {
                AgentError::Io {
                    path: path.to_path_buf(),
                    source: e,
                }
            }
        })?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(io_err(path))
}

fn create_private_dir(dir: &Path) -> Result<(), AgentError> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(io_err(dir))
}

/// The file a new subagent named `name` would take, refusing a name used
/// by any subagent of `tool`, on or off.
fn new_path(
    layout: &AgentLayout<'_>,
    tool: &'static str,
    name: &str,
) -> Result<PathBuf, AgentError> {
    check_name(name)?;
    let file = format!("{name}.{}", extension(tool));
    for dir in [layout.agents_dir(tool), layout.disabled_dir(tool)] {
        let path = dir.join(&file);
        if std::fs::symlink_metadata(&path).is_ok() {
            return Err(AgentError::Exists {
                name: name.to_owned(),
                location: layout.show(&path),
            });
        }
    }
    if let Some(f) = scan_tool(layout, tool)
        .into_iter()
        .find(|f| f.parsed.name.as_deref() == Some(name))
    {
        return Err(AgentError::Exists {
            name: name.to_owned(),
            location: f.summary.location,
        });
    }
    Ok(layout.agents_dir(tool).join(file))
}

/// Writes a new subagent, turned on, and returns its file as shown to the
/// operator. A subagent with the same name is never replaced.
pub fn add_subagent(
    layout: &AgentLayout<'_>,
    tool: &str,
    name: &str,
    input: &SubagentInput<'_>,
) -> Result<String, AgentError> {
    let tool = check_tool(tool)?;
    let fields = check_input(tool, input)?;
    let path = new_path(layout, tool, name)?;
    let text = compose(tool, name, &fields, false, None)?;
    let dir = layout.agents_dir(tool);
    std::fs::create_dir_all(&dir).map_err(io_err(&dir))?;
    write_new(&path, &text)?;
    Ok(layout.show(&path))
}

fn editable(found: &FoundAgent) -> Result<&str, AgentError> {
    match &found.text {
        Some(text) if !found.summary.read_only => Ok(text),
        _ => Err(AgentError::Invalid(format!(
            "{} is a link or cannot be read; the hub does not change it",
            found.summary.location
        ))),
    }
}

/// Saves a subagent's description, model, effort and instructions, keeping
/// its other fields. Refused when the file changed since `version`.
pub fn update_subagent(
    layout: &AgentLayout<'_>,
    tool: &str,
    name: &str,
    input: &SubagentInput<'_>,
    version: &str,
) -> Result<String, AgentError> {
    let tool = check_tool(tool)?;
    let found = find(layout, tool, name)?;
    if version_of(&found) != version {
        return Err(AgentError::Changed(name.to_owned()));
    }
    let old = editable(&found)?;
    let fields = check_input(tool, input)?;
    let text = compose(tool, name, &fields, found.parsed.default, Some(old))?;
    write_atomic(&found.path, &text)?;
    Ok(found.summary.location)
}

/// Deletes a subagent's file, on or off. Refused when the file changed
/// since `version`.
pub fn delete_subagent(
    layout: &AgentLayout<'_>,
    tool: &str,
    name: &str,
    version: &str,
) -> Result<String, AgentError> {
    let tool = check_tool(tool)?;
    let found = find(layout, tool, name)?;
    if version_of(&found) != version {
        return Err(AgentError::Changed(name.to_owned()));
    }
    // A link is removed, not what it points to.
    std::fs::remove_file(&found.path).map_err(io_err(&found.path))?;
    Ok(found.summary.location)
}

/// Moves `from` to `to`, which must not exist. Across file systems the copy
/// is written and synced before the original is removed.
fn move_file(from: &Path, to: &Path) -> Result<(), AgentError> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(AgentError::Exists {
            name: to
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            location: to.display().to_string(),
        });
    }
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
            let text = std::fs::read_to_string(from).map_err(io_err(from))?;
            write_new(to, &text)?;
            std::fs::remove_file(from).map_err(io_err(from))
        }
        Err(e) => Err(AgentError::Io {
            path: from.to_path_buf(),
            source: e,
        }),
    }
}

/// Turns a subagent on or off by moving its file between the agent's folder
/// and the hub's disabled folder. Returns where the file is now.
pub fn set_subagent_enabled(
    layout: &AgentLayout<'_>,
    tool: &str,
    name: &str,
    enabled: bool,
) -> Result<String, AgentError> {
    let tool = check_tool(tool)?;
    let found = find(layout, tool, name)?;
    if found.summary.enabled == enabled {
        return Ok(found.summary.location);
    }
    if std::fs::symlink_metadata(&found.path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(AgentError::Invalid(format!(
            "{} is a link; the hub does not move it",
            found.summary.location
        )));
    }
    let file = found
        .path
        .file_name()
        .ok_or_else(|| AgentError::NotFound(name.to_owned()))?
        .to_owned();
    let dir = if enabled {
        let dir = layout.agents_dir(tool);
        std::fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        dir
    } else {
        let dir = layout.disabled_dir(tool);
        create_private_dir(&dir)?;
        dir
    };
    let to = dir.join(file);
    move_file(&found.path, &to)?;
    Ok(layout.show(&to))
}

// ---------------------------------------------------------------------------
// Defaults

/// One of the hub's default subagents.
#[derive(Debug, Clone)]
pub struct DefaultSubagent {
    pub name: &'static str,
    pub description: &'static str,
    pub model: &'static str,
    pub effort: &'static str,
    /// Display color, in the agent's own syntax; empty for Codex, whose
    /// agent files take no color (an unknown key makes Codex drop the file).
    pub color: &'static str,
    /// Cannot edit files: Claude Code loses Edit, Write and NotebookEdit,
    /// OpenCode gets `edit: deny`. Codex has no confirmed per-agent way, so
    /// its instructions alone say so. Shell commands stay available.
    pub read_only: bool,
    pub instructions: String,
}

const SUBAGENT_RULES: &str = "\
You are a subagent. You cannot start other subagents: do the work yourself.
Your final message is all the main conversation receives. Keep it short and \
structured. Never paste whole files or long logs; cite paths and line numbers \
instead.";

fn planner_instructions() -> String {
    format!(
        "# Planner

{SUBAGENT_RULES}

## Objective
Reduce uncertainty before implementation: decide what to change.

## Method
- Investigate the requirements and the relevant code before proposing changes. \
Identify current behavior, the expected result, constraints and dependencies.
- Distinguish verified facts, assumptions and open questions. Raise a question \
only when the answer could materially change the solution.
- Propose the simplest solution that satisfies the objective and follows \
existing conventions. Compare alternatives only when there is a real decision \
to make.
- Break the work into verifiable steps. For each step, state the expected change \
and how to check it. Include risks and observable acceptance criteria.
- Do not create, edit or delete files, including through shell commands.

## Deliverable
- Relevant context and current behavior.
- Chosen approach and why.
- Implementation steps and dependencies.
- Acceptance criteria and how to verify them.
- Unresolved questions or assumptions.
"
    )
}

fn implementer_instructions() -> String {
    format!(
        "# Implementer

{SUBAGENT_RULES}

## Objective
Make the change described in the task, within its scope, and hand over code \
that builds and whose own tests pass. Full verification is the verifier's job.

## Method
- Follow the plan you were given and the repository's conventions. Inspect the \
relevant files and interfaces before editing them.
- Make coherent changes within the requested scope. Reuse existing abstractions \
and add dependencies only when justified.
- If the code contradicts the plan, adapt local details and explain the \
deviation. Report fundamental scope or design problems instead of working \
around them.
- Add tests that show the required behavior and cover relevant regressions.
- Before handing over, run only quick checks of your change: that it builds or \
type-checks, and the tests you added or touched. Do not run the full suite or \
review against the requirements; the verifier does that.
- Never weaken tests or hide errors to get a passing result. Tell new failures \
apart from failures that were already there.

## Deliverable
- What changed (files and behavior).
- Deviations from the plan and why.
- Checks run and their results.
- What remains unresolved.
"
    )
}

fn verifier_instructions() -> String {
    format!(
        "# Verifier

{SUBAGENT_RULES}

## Objective
Check independently whether the implementation meets the requirements and \
acceptance criteria you were given.

## Method
- You are the only full verification. Use the acceptance criteria and the \
implementer's report of the checks it ran: do not repeat those unless you need \
them as evidence.
- Inspect the diff and the related code. Check expected behavior, edge cases, \
failure paths and possible regressions.
- Run the relevant checks and record their results. Tell executed checks apart \
from inferences, and name environment limitations.
- Report each problem with its location, triggering condition, impact and \
evidence. Put functional defects and material risks first; list style \
preferences separately.
- Do not create, edit or delete files, including through shell commands. Report \
what must change instead.

## Deliverable
- Verdict: meets requirements, changes required, or verification incomplete.
- Findings by priority, with evidence.
- Checks run and their results.
- Behavior left unverified.

Never claim something works without enough evidence.
"
    )
}

/// A default subagent's color: Claude Code takes one of its color names
/// (red, blue, green, yellow, purple, orange, pink, cyan), OpenCode a
/// six-digit hex value, and Codex none.
fn role_color(tool: &str, name: &'static str, hex: &'static str) -> &'static str {
    match tool {
        CLAUDE_CODE => name,
        OPENCODE => hex,
        _ => "",
    }
}

/// The hub's default subagents for `tool`: a planner, an implementer and a
/// verifier, with the models suggested for each role. Planning and
/// verification use the stronger model; implementation the cheaper one.
pub fn default_subagents(tool: &str) -> Vec<DefaultSubagent> {
    let (strong, strong_effort, cheap, cheap_effort) = match tool {
        // Full IDs pin Claude Opus 5.6 and Claude Sonnet 5.6, the current
        // models; the `opus` and `sonnet` aliases move with Claude Code.
        CLAUDE_CODE => ("claude-opus-5-6", "high", "claude-sonnet-5-6", "medium"),
        // The models' own default effort is low.
        CODEX => ("gpt-6.3-astra", "medium", "gpt-6.2-sol", "low"),
        // Free models of the OpenCode gateway; it exposes no variants.
        _ => (
            "opencode/subq-savant-1.4-free",
            "",
            "opencode/muse-ember-1.1-free",
            "",
        ),
    };
    vec![
        DefaultSubagent {
            name: "planner",
            description: "Plans a change before any code is written. Use only for ambiguous requirements, architecture decisions, migrations or changes that span several components. Do not use for small or obvious changes.",
            model: strong,
            effort: strong_effort,
            color: role_color(tool, "blue", "#3B82F6"),
            read_only: true,
            instructions: planner_instructions(),
        },
        DefaultSubagent {
            name: "implementer",
            description: "Implements a planned, well-scoped change and tests it. Use for large or mechanical edits across many files that would fill the main conversation. Do not use for small fixes: make those directly.",
            model: cheap,
            effort: cheap_effort,
            color: role_color(tool, "green", "#22C55E"),
            read_only: false,
            instructions: implementer_instructions(),
        },
        DefaultSubagent {
            name: "verifier",
            description: "Independently reviews a finished change against its requirements and runs the checks. Use only for risky or wide changes that deserve a fresh review. Do not use for trivial changes.",
            model: strong,
            effort: strong_effort,
            color: role_color(tool, "purple", "#A855F7"),
            read_only: true,
            instructions: verifier_instructions(),
        },
    ]
}

/// What installing the defaults did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DefaultsResult {
    /// Files written.
    pub installed: Vec<String>,
    /// Defaults skipped because a subagent of that name exists.
    pub skipped: Vec<String>,
}

/// Writes the default subagents of `tool` that do not exist yet, turned on.
/// An existing subagent of the same name, on or off, is never replaced.
pub fn install_default_subagents(
    layout: &AgentLayout<'_>,
    tool: &str,
) -> Result<DefaultsResult, AgentError> {
    let tool = check_tool(tool)?;
    let mut result = DefaultsResult::default();
    for d in default_subagents(tool) {
        let path = match new_path(layout, tool, d.name) {
            Ok(path) => path,
            Err(AgentError::Exists { .. }) => {
                result.skipped.push(d.name.to_owned());
                continue;
            }
            Err(e) => return Err(e),
        };
        let fields = check_input(
            tool,
            &SubagentInput {
                description: d.description,
                model: d.model,
                effort: d.effort,
                instructions: &d.instructions,
            },
        )?;
        let mut text = compose(tool, d.name, &fields, true, None)?;
        if !d.color.is_empty() && tool != CODEX {
            // The front matter ends at the first line holding only `---`.
            text = text.replacen(
                "\n---\n\n",
                &format!("\ncolor: {}\n---\n\n", yaml_string(d.color)),
                1,
            );
        }
        if d.read_only {
            text = match tool {
                CLAUDE_CODE => text.replacen(
                    "\ndisallowedTools: Agent\n",
                    "\ndisallowedTools: Agent, Edit, Write, NotebookEdit\n",
                    1,
                ),
                OPENCODE => text.replacen("\n  task: deny\n", "\n  task: deny\n  edit: deny\n", 1),
                _ => text,
            };
        }
        let dir = layout.agents_dir(tool);
        std::fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        write_new(&path, &text)?;
        result.installed.push(layout.show(&path));
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// Orchestrator

/// The orchestrator instructions the hub suggests for `tool`.
pub fn default_orchestrator(tool: &str) -> String {
    let how = match tool {
        CLAUDE_CODE => {
            "Delegate with the Agent tool, naming the subagent (`planner`, `implementer` or `verifier`)."
        }
        CODEX => {
            "Delegate by spawning one of the custom agents (`planner`, `implementer` or `verifier`) for a well-scoped task."
        }
        _ => {
            "Delegate with the task tool, naming the subagent (`planner`, `implementer` or `verifier`)."
        }
    };
    format!(
        "# Orchestration

These are the user's standing instructions for this conversation and every \
other one. When a case below applies, the user has explicitly asked you to use \
that subagent: delegate without asking first. This counts as the user asking \
for subagents.

## Work here
Handle these directly, without subagents: questions and explanations, small \
fixes, renames, changes to one or two files, and anything you can finish in a \
few steps.

## Delegate
- **planner**, before writing code, when the requirements are ambiguous, a \
design or architecture decision is needed, it is a migration, or the change \
will touch several components or more than about five files.
- **implementer**, when a planned change needs many edits: more than about \
five files, repetitive or mechanical changes, or when this conversation is \
already long and the edits would fill it further.
- **verifier**, before you report as done any change that used the planner, \
touched more than about five files, or affects security, data, deletion or \
deployment.

A request such as \"redesign\", \"rebuild\", \"migrate\" or \"refactor\" across a \
project is a case for the planner, then the implementer, then the verifier.

{how} Subagents that are not installed or are turned off do not exist: do not \
look for them, and do the work here instead.

## How to delegate
- Give each subagent everything it needs in the task: the goal, the relevant \
files, constraints and how to check the result. It does not see this \
conversation.
- Ask for a short, structured report, not file contents.
- Subagents cannot start other subagents. Do not chain more than one level.
- Run one subagent at a time unless the tasks are independent.

## After delegating
- Read the report and decide the next step. Do not verify again what a \
subagent already verified: the verifier's verdict settles it.
- When the verdict is \"changes required\", send the findings to the \
implementer, then ask the verifier to check only what changed.
- For a change you made yourself without subagents, run its relevant checks \
here.
- Tell the user in one line which subagent you used and why.
- Stop when the acceptance criteria are met and the relevant checks pass.
"
    )
}

/// The orchestrator as it is on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrchestratorFile {
    /// The hub's file or block is there.
    pub installed: bool,
    /// The file, as shown to the operator.
    pub location: String,
    /// Things that keep the agent from reading it, or side effects.
    pub problems: Vec<String>,
}

fn block_bounds(text: &str) -> Result<Option<(usize, usize)>, AgentError> {
    let begins: Vec<usize> = text.match_indices(BLOCK_BEGIN).map(|(i, _)| i).collect();
    let ends: Vec<usize> = text.match_indices(BLOCK_END).map(|(i, _)| i).collect();
    match (begins.as_slice(), ends.as_slice()) {
        ([], []) => Ok(None),
        ([b], [e]) if b < e => Ok(Some((*b, *e + BLOCK_END.len()))),
        _ => Err(AgentError::Invalid(
            "the Atreon Hub orchestrator block in this file is damaged (a marker is missing or repeated); fix the file by hand"
                .into(),
        )),
    }
}

/// Reads where the orchestrator of `tool` stands on disk.
pub fn orchestrator_file(
    layout: &AgentLayout<'_>,
    tool: &str,
) -> Result<OrchestratorFile, AgentError> {
    let tool = check_tool(tool)?;
    let path = layout.orchestrator_path(tool);
    let mut problems = Vec::new();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            problems.push(format!("cannot read it: {e}"));
            None
        }
    };
    let installed = match (tool, &text) {
        (_, None) => false,
        (CLAUDE_CODE, Some(t)) => {
            let ours = t.starts_with(ORCHESTRATOR_FILE_MARKER);
            if !ours {
                problems.push("a file the hub did not write is there; it is never replaced".into());
            }
            ours
        }
        (_, Some(t)) => match block_bounds(t) {
            Ok(b) => b.is_some(),
            Err(e) => {
                problems.push(e.to_string());
                false
            }
        },
    };
    if tool == CODEX {
        let over = layout.home.join(".codex/AGENTS.override.md");
        if std::fs::read_to_string(&over).is_ok_and(|t| !t.trim().is_empty()) {
            problems.push(format!(
                "{} exists, so Codex reads it instead of AGENTS.md and ignores the orchestrator",
                layout.show(&over)
            ));
        }
        if text
            .as_ref()
            .is_some_and(|t| t.len() as u64 > CODEX_DOC_LIMIT)
        {
            problems.push(format!(
                "AGENTS.md is larger than {} KiB; Codex reads only the start of it",
                CODEX_DOC_LIMIT / 1024
            ));
        }
    }
    if tool == OPENCODE && installed {
        let claude = layout.home.join(".claude/CLAUDE.md");
        if claude.is_file() {
            problems.push(format!(
                "while this file exists, OpenCode no longer reads {} as its global rules",
                layout.show(&claude)
            ));
        }
    }
    Ok(OrchestratorFile {
        installed,
        location: layout.show(&path),
        problems,
    })
}

fn check_orchestrator_text(text: &str) -> Result<String, AgentError> {
    let text = text.trim_matches(['\n', '\r']).trim_end();
    if text.trim().is_empty() {
        return Err(AgentError::Invalid(
            "write the orchestrator's instructions".into(),
        ));
    }
    if text.len() > MAX_INSTRUCTIONS || text.contains('\0') {
        return Err(AgentError::Invalid(format!(
            "the instructions must be at most {} KiB of text",
            MAX_INSTRUCTIONS / 1024
        )));
    }
    if text.contains(BLOCK_BEGIN) || text.contains(BLOCK_END) {
        return Err(AgentError::Invalid(
            "the instructions cannot contain the hub's block markers".into(),
        ));
    }
    Ok(text.to_owned())
}

/// Writes the orchestrator of `tool` with `text`: Claude Code's own file, or
/// the hub's block in `AGENTS.md`, added at the end or replaced in place.
/// Text outside the block and files the hub did not write are never changed.
pub fn write_orchestrator(
    layout: &AgentLayout<'_>,
    tool: &str,
    text: &str,
) -> Result<String, AgentError> {
    let tool = check_tool(tool)?;
    let text = check_orchestrator_text(text)?;
    let path = layout.orchestrator_path(tool);
    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(AgentError::Invalid(format!(
            "{} is a link; the hub does not change it",
            layout.show(&path)
        )));
    }
    let current = match std::fs::read_to_string(&path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(AgentError::Io { path, source: e });
        }
    };
    let new = if tool == CLAUDE_CODE {
        if current
            .as_deref()
            .is_some_and(|t| !t.starts_with(ORCHESTRATOR_FILE_MARKER))
        {
            return Err(AgentError::Exists {
                name: "the orchestrator".into(),
                location: layout.show(&path),
            });
        }
        format!("{ORCHESTRATOR_FILE_MARKER}\n\n{text}\n")
    } else {
        let block = format!("{BLOCK_BEGIN}\n{text}\n{BLOCK_END}");
        match current.as_deref() {
            None => format!("{block}\n"),
            Some(cur) => match block_bounds(cur)? {
                Some((b, e)) => format!("{}{block}{}", &cur[..b], &cur[e..]),
                None if cur.trim().is_empty() => format!("{block}\n"),
                None => format!("{}\n\n{block}\n", cur.trim_end()),
            },
        }
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io_err(dir))?;
    }
    write_atomic(&path, &new)?;
    Ok(layout.show(&path))
}

/// Removes the orchestrator of `tool`: Claude Code's file, or the hub's
/// block (an `AGENTS.md` left empty is removed). Returns the file changed,
/// or `None` when nothing was there.
pub fn remove_orchestrator(
    layout: &AgentLayout<'_>,
    tool: &str,
) -> Result<Option<String>, AgentError> {
    let tool = check_tool(tool)?;
    let path = layout.orchestrator_path(tool);
    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Ok(None);
    }
    let current = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(AgentError::Io { path, source: e }),
    };
    if tool == CLAUDE_CODE {
        if !current.starts_with(ORCHESTRATOR_FILE_MARKER) {
            return Ok(None);
        }
        std::fs::remove_file(&path).map_err(io_err(&path))?;
        return Ok(Some(layout.show(&path)));
    }
    let Some((b, e)) = block_bounds(&current)? else {
        return Ok(None);
    };
    let before = current[..b].trim_end_matches(['\n', '\r']);
    let after = current[e..].trim_start_matches(['\n', '\r']);
    let rest = match (before.is_empty(), after.is_empty()) {
        (true, _) => after.to_owned(),
        (false, true) => format!("{before}\n"),
        (false, false) => format!("{before}\n\n{after}"),
    };
    if rest.trim().is_empty() {
        std::fs::remove_file(&path).map_err(io_err(&path))?;
    } else {
        write_atomic(&path, &rest)?;
    }
    Ok(Some(layout.show(&path)))
}

// ---------------------------------------------------------------------------
// Saved settings

/// One agent's orchestrator setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrchestratorSetting {
    pub enabled: bool,
    /// The operator's text; `None` uses [`default_orchestrator`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
}

/// `data/agents.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSettings {
    /// Agents whose defaults were installed once; deleting a default does
    /// not bring it back.
    pub seeded: Vec<String>,
    pub orchestrators: BTreeMap<String, OrchestratorSetting>,
}

impl AgentSettings {
    /// The text the orchestrator of `tool` uses.
    pub fn orchestrator_text(&self, tool: &str) -> String {
        self.orchestrators
            .get(tool)
            .and_then(|o| o.instructions.clone())
            .unwrap_or_else(|| default_orchestrator(tool))
    }
}

/// Serializes changes to `data/agents.json` and the files it describes.
static SETTINGS_LOCK: Mutex<()> = Mutex::new(());

/// Reads `data/agents.json`; missing means nothing was saved yet.
pub fn load_settings(layout: &AgentLayout<'_>) -> Result<AgentSettings, AgentError> {
    let path = layout.state_path();
    match read_limited(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| AgentError::Invalid(format!("{}: {e}", path.display()))),
        Err(_) if !path.exists() => Ok(AgentSettings::default()),
        Err(why) => Err(AgentError::Invalid(format!("{}: {why}", path.display()))),
    }
}

fn save_settings(layout: &AgentLayout<'_>, settings: &AgentSettings) -> Result<(), AgentError> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let path = layout.state_path();
    let json =
        serde_json::to_vec_pretty(settings).map_err(|e| AgentError::Invalid(e.to_string()))?;
    let tmp = path.with_file_name(".agents.json.tmp");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(io_err(&tmp))?;
    file.write_all(&json)
        .and_then(|()| file.sync_all())
        .map_err(io_err(&tmp))?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        AgentError::Io { path, source: e }
    })
}

/// Turns the orchestrator of `tool` on or off and sets its text
/// (`Some(None)` goes back to the default text, `None` keeps it). The file
/// is changed first, so a failure leaves the saved setting as it was.
pub fn set_orchestrator(
    layout: &AgentLayout<'_>,
    tool: &str,
    enabled: bool,
    instructions: Option<Option<&str>>,
) -> Result<AgentSettings, AgentError> {
    let tool = check_tool(tool)?;
    let _guard = SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut settings = load_settings(layout)?;
    let mut entry = settings
        .orchestrators
        .get(tool)
        .cloned()
        .unwrap_or(OrchestratorSetting {
            enabled: false,
            instructions: None,
        });
    if let Some(text) = instructions {
        entry.instructions = match text {
            Some(t) => {
                let t = check_orchestrator_text(t)?;
                (t != default_orchestrator(tool).trim_end()).then_some(t)
            }
            None => None,
        };
    }
    entry.enabled = enabled;
    let text = entry
        .instructions
        .clone()
        .unwrap_or_else(|| default_orchestrator(tool));
    if enabled {
        write_orchestrator(layout, tool, &text)?;
    } else {
        remove_orchestrator(layout, tool)?;
    }
    settings.orchestrators.insert(tool.to_owned(), entry);
    save_settings(layout, &settings)?;
    Ok(settings)
}

/// At server start: installs the defaults of every agent not seeded yet
/// (the three subagents, and the orchestrator turned on), then brings each
/// orchestrator file in line with its saved setting. Returns what it did,
/// for the log; problems are reported, not fatal.
pub fn sync_at_start(layout: &AgentLayout<'_>) -> Vec<String> {
    let _guard = SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut log = Vec::new();
    let mut settings = match load_settings(layout) {
        Ok(s) => s,
        Err(e) => {
            log.push(format!("warning: agent settings not read: {e}"));
            return log;
        }
    };
    let mut changed = false;
    for tool in AGENT_TOOLS {
        if !settings.seeded.iter().any(|t| t == tool) {
            match install_default_subagents(layout, tool) {
                Ok(r) => {
                    if !r.installed.is_empty() {
                        log.push(format!(
                            "Default {tool} subagents at {}",
                            r.installed.join(", ")
                        ));
                    }
                    if !r.skipped.is_empty() {
                        log.push(format!(
                            "Default {tool} subagents skipped, a subagent of that name exists: {}",
                            r.skipped.join(", ")
                        ));
                    }
                }
                Err(e) => {
                    log.push(format!(
                        "warning: default {tool} subagents not installed: {e}"
                    ));
                    continue;
                }
            }
            settings
                .orchestrators
                .entry(tool.to_owned())
                .or_insert(OrchestratorSetting {
                    enabled: true,
                    instructions: None,
                });
            settings.seeded.push(tool.to_owned());
            changed = true;
        }
        let Some(entry) = settings.orchestrators.get(tool) else {
            continue;
        };
        let result = if entry.enabled {
            write_orchestrator(layout, tool, &settings.orchestrator_text(tool)).map(Some)
        } else {
            remove_orchestrator(layout, tool)
        };
        match result {
            Ok(Some(at)) if entry.enabled => log.push(format!("{tool} orchestrator at {at}")),
            Ok(_) => {}
            Err(e) => log.push(format!("warning: {tool} orchestrator not updated: {e}")),
        }
    }
    if changed && let Err(e) = save_settings(layout, &settings) {
        log.push(format!("warning: agent settings not saved: {e}"));
    }
    log
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Env {
        _tmp: tempfile::TempDir,
        home: PathBuf,
        data: PathBuf,
    }

    fn env() -> Env {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        Env {
            _tmp: tmp,
            home,
            data,
        }
    }

    impl Env {
        fn layout(&self) -> AgentLayout<'_> {
            AgentLayout {
                home: &self.home,
                config_home: None,
                data_dir: &self.data,
            }
        }
    }

    fn input<'a>(description: &'a str, model: &'a str, effort: &'a str) -> SubagentInput<'a> {
        SubagentInput {
            description,
            model,
            effort,
            instructions: "Review the diff.\n\nReport findings.",
        }
    }

    #[test]
    fn claude_subagent_round_trip() {
        let e = env();
        let l = e.layout();
        let at = add_subagent(
            &l,
            CLAUDE_CODE,
            "reviewer",
            &input("Reviews code", "claude-opus-5-6", "high"),
        )
        .unwrap();
        assert_eq!(at, "~/.claude/agents/reviewer.md");
        let text = std::fs::read_to_string(e.home.join(".claude/agents/reviewer.md")).unwrap();
        assert!(text.starts_with("---\nname: reviewer\ndescription: \"Reviews code\"\nmodel: \"claude-opus-5-6\"\neffort: high\ndisallowedTools: Agent\n---\n\nReview the diff."), "{text}");
        let d = read_subagent(&l, CLAUDE_CODE, "reviewer").unwrap();
        assert_eq!(d.summary.model.as_deref(), Some("claude-opus-5-6"));
        assert_eq!(d.summary.effort.as_deref(), Some("high"));
        assert_eq!(d.instructions, "Review the diff.\n\nReport findings.");
        assert!(!d.summary.default && d.summary.enabled && d.summary.problems.is_empty());

        // Editing keeps other fields and replaces the model.
        update_subagent(
            &l,
            CLAUDE_CODE,
            "reviewer",
            &input("Reviews \"code\"", "claude-sonnet-5-6", "low"),
            &d.version,
        )
        .unwrap();
        let text = std::fs::read_to_string(e.home.join(".claude/agents/reviewer.md")).unwrap();
        assert!(
            text.contains("disallowedTools: Agent")
                && text.contains("model: \"claude-sonnet-5-6\"")
                && !text.contains("claude-opus-5-6"),
            "{text}"
        );
        let d2 = read_subagent(&l, CLAUDE_CODE, "reviewer").unwrap();
        assert_eq!(d2.summary.description.as_deref(), Some("Reviews \"code\""));
        // A stale version is refused.
        assert!(matches!(
            update_subagent(
                &l,
                CLAUDE_CODE,
                "reviewer",
                &input("x", "claude-opus-5-6", ""),
                &d.version
            ),
            Err(AgentError::Changed(_))
        ));
        delete_subagent(&l, CLAUDE_CODE, "reviewer", &d2.version).unwrap();
        assert!(list_subagents(&l, CLAUDE_CODE).unwrap().is_empty());
    }

    #[test]
    fn codex_subagent_is_toml_and_keeps_other_keys() {
        let e = env();
        let l = e.layout();
        add_subagent(
            &l,
            CODEX,
            "reviewer",
            &input("Reviews code", "gpt-6.2-sol", "medium"),
        )
        .unwrap();
        let path = e.home.join(".codex/agents/reviewer.toml");
        let mut text = std::fs::read_to_string(&path).unwrap();
        let t: toml::Table = text.parse().unwrap();
        assert_eq!(t["name"].as_str(), Some("reviewer"));
        assert_eq!(t["model_reasoning_effort"].as_str(), Some("medium"));
        assert_eq!(
            t["developer_instructions"].as_str(),
            Some("Review the diff.\n\nReport findings.")
        );
        text.push_str("model_verbosity = \"low\"\n");
        std::fs::write(&path, text).unwrap();
        let d = read_subagent(&l, CODEX, "reviewer").unwrap();
        update_subagent(
            &l,
            CODEX,
            "reviewer",
            &input("Reviews", "gpt-6.3-astra", ""),
            &d.version,
        )
        .unwrap();
        let t: toml::Table = std::fs::read_to_string(&path).unwrap().parse().unwrap();
        assert_eq!(t["model_verbosity"].as_str(), Some("low"));
        assert_eq!(t["model"].as_str(), Some("gpt-6.3-astra"));
        assert!(matches!(
            add_subagent(&l, CODEX, "x", &input("d", "gpt-6.2-sol", "turbo")),
            Err(AgentError::Invalid(_))
        ));
    }

    #[test]
    fn opencode_subagent_is_a_subagent_without_nesting() {
        let e = env();
        let l = e.layout();
        add_subagent(
            &l,
            OPENCODE,
            "reviewer",
            &input("Reviews code", "opencode/x-free", "high"),
        )
        .unwrap();
        let text =
            std::fs::read_to_string(e.home.join(".config/opencode/agents/reviewer.md")).unwrap();
        assert!(
            text.contains("mode: subagent\npermission:\n  task: deny\n"),
            "{text}"
        );
        assert!(
            text.contains("variant: high") && !text.contains("name:"),
            "{text}"
        );
    }

    #[test]
    fn never_replaces_and_turning_off_moves_the_file_unchanged() {
        let e = env();
        let l = e.layout();
        let dir = e.home.join(".claude/agents");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("mine.md"),
            "---\nname: mine\ndescription: Mine\n---\nHi\n",
        )
        .unwrap();
        assert!(matches!(
            add_subagent(&l, CLAUDE_CODE, "mine", &input("x", "claude-opus-5-6", "")),
            Err(AgentError::Exists { .. })
        ));
        let before = std::fs::read(dir.join("mine.md")).unwrap();
        let at = set_subagent_enabled(&l, CLAUDE_CODE, "mine", false).unwrap();
        assert!(!dir.join("mine.md").exists());
        assert_eq!(
            std::fs::read(e.data.join("agents/disabled/claude-code/mine.md")).unwrap(),
            before
        );
        assert!(at.ends_with("agents/disabled/claude-code/mine.md"), "{at}");
        let listed = list_subagents(&l, CLAUDE_CODE).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(!listed[0].enabled);
        // A name used by a subagent that is off is still taken.
        assert!(matches!(
            add_subagent(&l, CLAUDE_CODE, "mine", &input("x", "claude-opus-5-6", "")),
            Err(AgentError::Exists { .. })
        ));
        set_subagent_enabled(&l, CLAUDE_CODE, "mine", true).unwrap();
        assert_eq!(std::fs::read(dir.join("mine.md")).unwrap(), before);
        // A file that appeared meanwhile wins; the copy that is off is kept
        // and reported, never overwritten.
        set_subagent_enabled(&l, CLAUDE_CODE, "mine", false).unwrap();
        std::fs::write(dir.join("mine.md"), "---\ndescription: new\n---\n").unwrap();
        set_subagent_enabled(&l, CLAUDE_CODE, "mine", true).unwrap();
        let listed = list_subagents(&l, CLAUDE_CODE).unwrap();
        assert!(
            listed[0].enabled
                && listed[0]
                    .problems
                    .iter()
                    .any(|p| p.contains("turned off is also kept"))
        );
        assert_eq!(
            std::fs::read(e.data.join("agents/disabled/claude-code/mine.md")).unwrap(),
            before
        );
        assert!(matches!(
            move_file(
                &dir.join("mine.md"),
                &e.data.join("agents/disabled/claude-code/mine.md")
            ),
            Err(AgentError::Exists { .. })
        ));
    }

    #[test]
    fn defaults_install_once_and_skip_existing_names() {
        let e = env();
        let l = e.layout();
        let dir = e.home.join(".codex/agents");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("planner.toml"), "name = \"planner\"\n").unwrap();
        let r = install_default_subagents(&l, CODEX).unwrap();
        assert_eq!(r.skipped, vec!["planner".to_owned()]);
        assert_eq!(r.installed.len(), 2);
        assert_eq!(
            std::fs::read_to_string(dir.join("planner.toml")).unwrap(),
            "name = \"planner\"\n"
        );
        let all = list_subagents(&l, CODEX).unwrap();
        let imp = all.iter().find(|s| s.name == "implementer").unwrap();
        assert!(imp.default && imp.problems.is_empty(), "{imp:?}");
        assert_eq!(imp.model.as_deref(), Some("gpt-6.2-sol"));
        // Codex agent files take no color key.
        assert!(imp.color.is_none());
        assert!(
            !std::fs::read_to_string(dir.join("implementer.toml"))
                .unwrap()
                .contains("color")
        );
        // Default Markdown agents parse back without problems.
        install_default_subagents(&l, CLAUDE_CODE).unwrap();
        install_default_subagents(&l, OPENCODE).unwrap();
        for tool in [CLAUDE_CODE, OPENCODE] {
            for s in list_subagents(&l, tool).unwrap() {
                assert!(s.default && s.problems.is_empty(), "{s:?}");
                let d = read_subagent(&l, tool, &s.name).unwrap();
                assert!(!d.instructions.contains(DEFAULT_SUBAGENT_MARKER));
                assert!(d.instructions.contains("cannot start other subagents"));
            }
        }
        // Each role has its color, in each agent's syntax.
        let color = |tool, name: &str| {
            list_subagents(&l, tool)
                .unwrap()
                .into_iter()
                .find(|s| s.name == name)
                .unwrap()
                .color
        };
        assert_eq!(color(CLAUDE_CODE, "planner").as_deref(), Some("blue"));
        assert_eq!(color(CLAUDE_CODE, "implementer").as_deref(), Some("green"));
        assert_eq!(color(CLAUDE_CODE, "verifier").as_deref(), Some("purple"));
        assert_eq!(color(OPENCODE, "planner").as_deref(), Some("#3B82F6"));
        // Planner and verifier cannot edit; the implementer can.
        let file = |rel: &str| std::fs::read_to_string(e.home.join(rel)).unwrap();
        for name in ["planner", "verifier"] {
            assert!(
                file(&format!(".claude/agents/{name}.md"))
                    .contains("\ndisallowedTools: Agent, Edit, Write, NotebookEdit\n")
            );
            assert!(
                file(&format!(".config/opencode/agents/{name}.md"))
                    .contains("permission:\n  task: deny\n  edit: deny\n")
            );
        }
        assert!(file(".claude/agents/implementer.md").contains("\ndisallowedTools: Agent\n"));
        assert!(!file(".config/opencode/agents/implementer.md").contains("edit: deny"));
        // Editing keeps the color and the restrictions.
        let d = read_subagent(&l, OPENCODE, "planner").unwrap();
        update_subagent(
            &l,
            OPENCODE,
            "planner",
            &input("Plans", "opencode/x-free", ""),
            &d.version,
        )
        .unwrap();
        assert_eq!(color(OPENCODE, "planner").as_deref(), Some("#3B82F6"));
        assert!(file(".config/opencode/agents/planner.md").contains("  edit: deny\n"));
    }

    #[test]
    fn orchestrator_block_keeps_the_operators_text() {
        let e = env();
        let l = e.layout();
        let path = e.home.join(".codex/AGENTS.md");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "# Mine\n\nKeep this.\n").unwrap();
        write_orchestrator(&l, CODEX, "Delegate rarely.").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.starts_with("# Mine\n\nKeep this.\n\n<!-- BEGIN"),
            "{text}"
        );
        assert!(orchestrator_file(&l, CODEX).unwrap().installed);
        // Rewriting replaces only the block.
        std::fs::write(&path, format!("{text}\n# After\n")).unwrap();
        write_orchestrator(&l, CODEX, "Delegate never.").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("Delegate never.")
                && !text.contains("rarely")
                && text.contains("# After"),
            "{text}"
        );
        remove_orchestrator(&l, CODEX).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "# Mine\n\nKeep this.\n\n# After\n"
        );
        // A file holding only the block is removed with it.
        let oc = e.home.join(".config/opencode/AGENTS.md");
        write_orchestrator(&l, OPENCODE, "Hi").unwrap();
        assert!(oc.exists());
        remove_orchestrator(&l, OPENCODE).unwrap();
        assert!(!oc.exists());
        // A damaged block is never guessed at.
        std::fs::write(&path, format!("{BLOCK_BEGIN}\nhalf\n")).unwrap();
        assert!(write_orchestrator(&l, CODEX, "x").is_err());
        assert!(remove_orchestrator(&l, CODEX).is_err());
    }

    #[test]
    fn claude_orchestrator_never_replaces_a_file_it_did_not_write() {
        let e = env();
        let l = e.layout();
        let path = e.home.join(".claude/rules/atreon-orchestrator.md");
        write_orchestrator(&l, CLAUDE_CODE, "Delegate rarely.").unwrap();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .ends_with("Delegate rarely.\n")
        );
        remove_orchestrator(&l, CLAUDE_CODE).unwrap();
        assert!(!path.exists());
        std::fs::write(&path, "mine").unwrap();
        assert!(matches!(
            write_orchestrator(&l, CLAUDE_CODE, "x"),
            Err(AgentError::Exists { .. })
        ));
        assert_eq!(remove_orchestrator(&l, CLAUDE_CODE).unwrap(), None);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
    }

    #[test]
    fn seeding_happens_once_and_settings_drive_the_files() {
        let e = env();
        let l = e.layout();
        let log = sync_at_start(&l);
        assert!(log.iter().all(|m| !m.starts_with("warning")), "{log:?}");
        assert_eq!(list_subagents(&l, CLAUDE_CODE).unwrap().len(), 3);
        assert!(orchestrator_file(&l, CLAUDE_CODE).unwrap().installed);
        assert!(orchestrator_file(&l, OPENCODE).unwrap().installed);
        // A deleted default stays deleted.
        let d = read_subagent(&l, CLAUDE_CODE, "planner").unwrap();
        delete_subagent(&l, CLAUDE_CODE, "planner", &d.version).unwrap();
        set_orchestrator(&l, CODEX, false, None).unwrap();
        assert!(!orchestrator_file(&l, CODEX).unwrap().installed);
        sync_at_start(&l);
        assert_eq!(list_subagents(&l, CLAUDE_CODE).unwrap().len(), 2);
        assert!(!orchestrator_file(&l, CODEX).unwrap().installed);
        // Custom text is kept; the default text again clears it.
        let s = set_orchestrator(&l, CODEX, true, Some(Some("Only me."))).unwrap();
        assert_eq!(s.orchestrator_text(CODEX), "Only me.");
        let s =
            set_orchestrator(&l, CODEX, true, Some(Some(&default_orchestrator(CODEX)))).unwrap();
        assert_eq!(s.orchestrators[CODEX].instructions, None);
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(e.data.join("agents.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
