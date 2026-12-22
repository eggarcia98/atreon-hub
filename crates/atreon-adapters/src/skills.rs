//! Global (user-level) skills each agent can see.
//!
//! A skill is a directory with a `SKILL.md` file whose front matter gives
//! its `name` and `description`. Each tool reads its own folders, and some
//! read the others' folders too, so the same skill may be visible to one,
//! two or all three agents. The folders come from each tool's documentation
//! and are verified per installed version (see docs/agents.md).
//! Only direct children of a folder are skills; hidden entries and folders
//! without a `SKILL.md` (such as Claude Code's own `synced/`) are skipped.
//! Nothing here runs a tool or follows instructions inside a skill: the
//! files are read as data.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::{CLAUDE_CODE, CODEX, OPENCODE};

/// Largest `SKILL.md` read; front matter is at the top.
const MAX_READ: u64 = 64 * 1024;
/// Longest description returned.
const MAX_DESCRIPTION: usize = 1024;

/// A folder that holds skills, and the tools that read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRoot {
    pub path: PathBuf,
    /// The path as shown to the operator, with `~` for the home directory.
    pub display: String,
    pub tools: Vec<&'static str>,
    pub exists: bool,
}

/// One skill name and every folder it was found in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub description: Option<String>,
    /// Skill directories, as shown to the operator.
    pub locations: Vec<String>,
    /// Tools that see at least one of the locations.
    pub tools: Vec<&'static str>,
    /// Problems reading a copy, for example missing front matter.
    pub problems: Vec<String>,
}

/// The global skill folders for the user whose home is `home`.
///
/// `config_home` is `$XDG_CONFIG_HOME`, if set.
pub fn skill_roots(home: &Path, config_home: Option<&Path>) -> Vec<SkillRoot> {
    let config = config_home
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home.join(".config"));
    let roots: [(PathBuf, Vec<&'static str>); 4] = [
        // Claude Code: user skills. OpenCode reads them for compatibility.
        (home.join(".claude/skills"), vec![CLAUDE_CODE, OPENCODE]),
        // Codex: user skills. OpenCode reads them for compatibility.
        (home.join(".agents/skills"), vec![CODEX, OPENCODE]),
        // Codex: skills for every user of the machine.
        (PathBuf::from("/etc/codex/skills"), vec![CODEX]),
        // OpenCode: its own global skills.
        (config.join("opencode/skills"), vec![OPENCODE]),
    ];
    roots
        .into_iter()
        .map(|(path, tools)| SkillRoot {
            display: display(home, &path),
            exists: path.is_dir(),
            path,
            tools,
        })
        .collect()
}

/// Lists the skills in `roots`, grouped by name, sorted by name.
pub fn scan(home: &Path, roots: &[SkillRoot]) -> Vec<Skill> {
    let mut by_name: BTreeMap<String, Skill> = BTreeMap::new();
    for root in roots.iter().filter(|r| r.exists) {
        for dir in skill_dirs(&root.path) {
            let (front, problem) = match read_front_matter(&dir.join("SKILL.md")) {
                Ok(front) => (front, None),
                Err(why) => (FrontMatter::default(), Some(why)),
            };
            let name = skill_name(&dir, &front);
            let skill = by_name.entry(name.clone()).or_insert_with(|| Skill {
                name,
                description: None,
                locations: Vec::new(),
                tools: Vec::new(),
                problems: Vec::new(),
            });
            let location = display(home, &dir);
            if let Some(why) = problem {
                skill.problems.push(format!("{location}: {why}"));
            } else if front.description.is_none() {
                skill
                    .problems
                    .push(format!("{location}: no description in SKILL.md"));
            }
            if skill.description.is_none() {
                skill.description = front.description;
            }
            if !skill.locations.contains(&location) {
                skill.locations.push(location);
            }
            for tool in &root.tools {
                if !skill.tools.contains(tool) {
                    skill.tools.push(tool);
                }
            }
        }
    }
    let order = [CLAUDE_CODE, CODEX, OPENCODE];
    let mut skills: Vec<Skill> = by_name.into_values().collect();
    for skill in &mut skills {
        skill
            .tools
            .sort_by_key(|t| order.iter().position(|o| o == t));
    }
    skills
}

/// Skill directories directly under `root`: not hidden, with a `SKILL.md`.
fn skill_dirs(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .filter(|p| p.join("SKILL.md").is_file())
        .collect();
    dirs.sort();
    dirs
}

/// The front matter `name`, or else the folder name.
fn skill_name(dir: &Path, front: &FrontMatter) -> String {
    front.name.clone().unwrap_or_else(|| {
        dir.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    })
}

/// A new global skill, written by the operator.
#[derive(Debug, Clone)]
pub struct NewSkill<'a> {
    /// Folder and front matter name: lowercase letters, digits and single
    /// hyphens, 1-64 characters.
    pub name: &'a str,
    /// One line, 1-1024 characters.
    pub description: &'a str,
    /// Markdown after the front matter.
    pub body: &'a str,
    /// Agents chosen by the operator.
    pub tools: &'a [String],
}

/// Why a skill could not be added.
#[derive(Debug, thiserror::Error)]
pub enum SkillError {
    #[error("{0}")]
    Invalid(String),
    #[error("a skill named {name} already exists at {location}; it is never replaced")]
    Exists { name: String, location: String },
    #[error("no skill named {0}")]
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

/// Largest skill body accepted.
const MAX_BODY: usize = 60 * 1024;

/// The folders a skill is written to so that `tools` see it: Claude
/// Code's folder for Claude Code, the shared `~/.agents/skills` for Codex
/// (OpenCode reads both), and OpenCode's own folder only when OpenCode is
/// the only agent chosen.
pub fn skill_destinations(
    home: &Path,
    config_home: Option<&Path>,
    tools: &[String],
) -> Result<Vec<SkillRoot>, SkillError> {
    if tools.is_empty() {
        return Err(SkillError::Invalid("choose at least one agent".into()));
    }
    if let Some(other) = tools
        .iter()
        .find(|t| ![CLAUDE_CODE, CODEX, OPENCODE].contains(&t.as_str()))
    {
        return Err(SkillError::Invalid(format!("unknown agent {other:?}")));
    }
    let roots = skill_roots(home, config_home);
    let root = |i: usize| roots[i].clone();
    let has = |t: &str| tools.iter().any(|x| x == t);
    let mut out = Vec::new();
    if has(CLAUDE_CODE) {
        out.push(root(0));
    }
    if has(CODEX) {
        out.push(root(1));
    }
    if out.is_empty() {
        // OpenCode only.
        out.push(root(3));
    }
    Ok(out)
}

/// Writes a new skill to the folders of the chosen agents and returns the
/// skill directories, as shown to the operator. A skill of the same name in
/// any agent's folder is never replaced: nothing is written then.
pub fn add_skill(
    home: &Path,
    config_home: Option<&Path>,
    skill: &NewSkill<'_>,
) -> Result<Vec<String>, SkillError> {
    let name = skill.name;
    let valid_name = !name.is_empty()
        && name.len() <= 64
        && name.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        });
    if !valid_name {
        return Err(SkillError::Invalid(
            "the name must be 1-64 lowercase letters, digits and single hyphens, such as release-notes"
                .into(),
        ));
    }
    let description = check_text(skill.description, skill.body)?;
    let destinations = skill_destinations(home, config_home, skill.tools)?;

    // A name is used once across every agent's folder, so two different
    // skills never share it. Checked before anything is written.
    let roots = skill_roots(home, config_home);
    for root in &roots {
        let dir = root.path.join(name);
        if std::fs::symlink_metadata(&dir).is_ok() {
            return Err(SkillError::Exists {
                name: name.to_owned(),
                location: display(home, &dir),
            });
        }
    }
    if let Some(existing) = scan(home, &roots).into_iter().find(|s| s.name == name) {
        return Err(SkillError::Exists {
            name: name.to_owned(),
            location: existing.locations.join(", "),
        });
    }

    let text = compose(&[format!("name: {name}")], description, skill.body);

    let mut created: Vec<PathBuf> = Vec::new();
    let result = (|| {
        for root in &destinations {
            let io = |path: &Path| {
                let path = path.to_path_buf();
                move |source| SkillError::Io { path, source }
            };
            std::fs::create_dir_all(&root.path).map_err(io(&root.path))?;
            let dir = root.path.join(name);
            // `create_dir` fails if anything exists there, so a skill that
            // appeared since the check is not replaced either.
            std::fs::create_dir(&dir).map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    SkillError::Exists {
                        name: name.to_owned(),
                        location: display(home, &dir),
                    }
                } else {
                    SkillError::Io {
                        path: dir.clone(),
                        source: e,
                    }
                }
            })?;
            created.push(dir.clone());
            let file = dir.join("SKILL.md");
            std::fs::write(&file, &text).map_err(io(&file))?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        // Remove only the directories this call created.
        for dir in created {
            let _ = std::fs::remove_file(dir.join("SKILL.md"));
            let _ = std::fs::remove_dir(&dir);
        }
        return Err(e);
    }
    Ok(destinations
        .iter()
        .map(|r| display(home, &r.path.join(name)))
        .collect())
}

/// Validates a description and body; returns the trimmed description.
fn check_text<'a>(description: &'a str, body: &str) -> Result<&'a str, SkillError> {
    let description = description.trim();
    if description.is_empty() || description.chars().count() > MAX_DESCRIPTION {
        return Err(SkillError::Invalid(format!(
            "the description must be 1-{MAX_DESCRIPTION} characters"
        )));
    }
    if description.chars().any(char::is_control) {
        return Err(SkillError::Invalid(
            "the description must be one line".into(),
        ));
    }
    if body.len() > MAX_BODY {
        return Err(SkillError::Invalid(format!(
            "the instructions must be at most {} KiB",
            MAX_BODY / 1024
        )));
    }
    Ok(description)
}

/// `SKILL.md` text: the given front matter lines, then the description as
/// a quoted string, then the body.
fn compose(front: &[String], description: &str, body: &str) -> String {
    let escaped = description.replace('\\', "\\\\").replace('"', "\\\"");
    let body = body.trim_start_matches(['\n', '\r']);
    let mut text = String::from("---\n");
    for line in front {
        text.push_str(line);
        text.push('\n');
    }
    text.push_str(&format!("description: \"{escaped}\"\n---\n\n{body}"));
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// Splits `SKILL.md` into its front matter lines without `description`
/// (and the lines that continue it), and the body.
fn split_skill(text: &str) -> Option<(Vec<String>, String)> {
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut front = Vec::new();
    let mut in_description = false;
    let mut closed = false;
    for line in lines.by_ref() {
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        let indented = line.starts_with([' ', '\t']);
        if in_description && (indented || line.trim().is_empty()) {
            continue;
        }
        in_description = !indented
            && line
                .split_once(':')
                .is_some_and(|(k, _)| k.trim() == "description");
        if !in_description {
            front.push(line.to_owned());
        }
    }
    if !closed {
        return None;
    }
    let body = lines.collect::<Vec<_>>().join("\n");
    Some((front, body.trim_start_matches('\n').to_owned()))
}

/// FNV-1a, a stable hash for detecting changes between opening and saving.
pub(crate) fn fingerprint<'a>(parts: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (a, b) in parts {
        for byte in a.bytes().chain([0]).chain(b.bytes()).chain([0]) {
            h ^= u64::from(byte);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

/// One copy of a skill, in one agent folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCopy {
    pub location: String,
    pub tools: Vec<&'static str>,
    /// Outside the service user's home (such as `/etc/codex/skills`): shown
    /// but never changed.
    pub read_only: bool,
    /// The folder holds more than `SKILL.md` (scripts, references).
    pub has_other_files: bool,
}

/// A skill opened for editing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillDetail {
    pub name: String,
    pub description: String,
    pub body: String,
    pub copies: Vec<SkillCopy>,
    /// The editable copies do not all have the same `SKILL.md`.
    pub copies_differ: bool,
    /// Changes whenever any copy's `SKILL.md` changes.
    pub version: String,
}

/// Changes to a skill: its description and instructions in every copy, and
/// agents to give it to.
#[derive(Debug, Clone)]
pub struct SkillUpdate<'a> {
    pub description: &'a str,
    pub body: &'a str,
    /// Agents that should see it; agents that see it already keep it.
    pub tools: &'a [String],
    /// `SkillDetail::version` the edit started from.
    pub version: &'a str,
}

struct Found {
    root: SkillRoot,
    dir: PathBuf,
    text: String,
    read_only: bool,
}

fn find_copies(home: &Path, roots: &[SkillRoot], name: &str) -> Vec<Found> {
    let mut out = Vec::new();
    for root in roots.iter().filter(|r| r.exists) {
        for dir in skill_dirs(&root.path) {
            let front = read_front_matter(&dir.join("SKILL.md")).unwrap_or_default();
            if skill_name(&dir, &front) != name {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(dir.join("SKILL.md")) else {
                continue;
            };
            out.push(Found {
                root: root.clone(),
                read_only: !dir.starts_with(home),
                dir,
                text,
            });
        }
    }
    out
}

/// Reads a skill and every copy of it.
pub fn read_skill(
    home: &Path,
    config_home: Option<&Path>,
    name: &str,
) -> Result<SkillDetail, SkillError> {
    let roots = skill_roots(home, config_home);
    let found = find_copies(home, &roots, name);
    let first = found
        .iter()
        .find(|f| !f.read_only)
        .or(found.first())
        .ok_or_else(|| SkillError::NotFound(name.to_owned()))?;
    let description = parse_front_matter(&first.text)
        .and_then(|f| f.description)
        .unwrap_or_default();
    let body = split_skill(&first.text)
        .map(|(_, b)| b)
        .unwrap_or_else(|| first.text.clone());
    let editable: Vec<&Found> = found.iter().filter(|f| !f.read_only).collect();
    let copies_differ = editable.windows(2).any(|w| w[0].text != w[1].text);
    let paths: Vec<String> = found.iter().map(|f| f.dir.display().to_string()).collect();
    let version = fingerprint(
        paths
            .iter()
            .zip(&found)
            .map(|(p, f)| (p.as_str(), f.text.as_str())),
    );
    let copies = found
        .iter()
        .map(|f| SkillCopy {
            location: display(home, &f.dir),
            tools: f.root.tools.clone(),
            read_only: f.read_only,
            has_other_files: std::fs::read_dir(&f.dir)
                .map(|e| {
                    e.filter_map(Result::ok)
                        .any(|e| e.file_name() != "SKILL.md")
                })
                .unwrap_or(false),
        })
        .collect();
    Ok(SkillDetail {
        name: name.to_owned(),
        description,
        body,
        copies,
        copies_differ,
        version,
    })
}

/// What saving or deleting a skill changed, as shown to the operator.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillChange {
    /// Skill directories written.
    pub written: Vec<String>,
    /// Skill directories removed.
    pub removed: Vec<String>,
}

/// The agent a copy is written for: the first tool of its folder. OpenCode
/// also reads Claude Code's and Codex's folders, so it is not their owner.
fn owner(found: &Found) -> &'static str {
    found.root.tools[0]
}

/// Saves a skill: rewrites the description and instructions in every copy
/// in the service user's home, keeping its other front matter fields. An
/// agent in `tools` that does not see the skill gets a new copy; an agent
/// left out of `tools` loses the copy written for it. Refused when any copy
/// changed since `version` was read.
pub fn update_skill(
    home: &Path,
    config_home: Option<&Path>,
    name: &str,
    update: &SkillUpdate<'_>,
) -> Result<SkillChange, SkillError> {
    let detail = read_skill(home, config_home, name)?;
    if detail.version != update.version {
        return Err(SkillError::Changed(name.to_owned()));
    }
    let description = check_text(update.description, update.body)?;
    // Checks that `tools` is not empty and names known agents.
    skill_destinations(home, config_home, update.tools)?;
    let wants = |t: &str| update.tools.iter().any(|x| x == t);
    let roots = skill_roots(home, config_home);
    let found = find_copies(home, &roots, name);
    let Some(template) = found.iter().find(|f| !f.read_only) else {
        return Err(SkillError::Invalid(format!(
            "{name} is installed only outside the service user's home and cannot be edited here"
        )));
    };

    // Copies written for agents the operator left out are removed.
    let (removing, kept): (Vec<&Found>, Vec<&Found>) = found.iter().partition(|f| !wants(owner(f)));
    if let Some(f) = removing.iter().find(|f| f.read_only) {
        return Err(SkillError::Invalid(format!(
            "{} reads {name} from {}, outside the service user's home; the hub does not change it",
            owner(f),
            display(home, &f.dir)
        )));
    }

    // New copies for chosen agents that would not see the skill.
    let missing: Vec<String> = update
        .tools
        .iter()
        .filter(|t| !kept.iter().any(|f| f.root.tools.contains(&t.as_str())))
        .cloned()
        .collect();
    let new_roots: Vec<SkillRoot> = if missing.is_empty() {
        Vec::new()
    } else {
        skill_destinations(home, config_home, &missing)?
            .into_iter()
            .filter(|r| !kept.iter().any(|f| f.root.path == r.path))
            .collect()
    };
    if !new_roots.is_empty() && detail.copies.iter().any(|c| c.has_other_files) {
        return Err(SkillError::Invalid(format!(
            "{name} has files besides SKILL.md; copy its folder to the other agent by hand"
        )));
    }
    for root in &new_roots {
        let dir = root.path.join(name);
        if std::fs::symlink_metadata(&dir).is_ok() {
            return Err(SkillError::Exists {
                name: name.to_owned(),
                location: display(home, &dir),
            });
        }
    }

    let front = split_skill(&template.text)
        .map(|(f, _)| f)
        .unwrap_or_else(|| vec![format!("name: {name}")]);
    let text = compose(&front, description, update.body);

    // Write first, remove last, so a failure never leaves fewer copies.
    let mut change = SkillChange::default();
    for f in kept.iter().filter(|f| !f.read_only) {
        write_atomic(&f.dir.join("SKILL.md"), &text)?;
        change.written.push(display(home, &f.dir));
    }
    for root in &new_roots {
        let dir = root.path.join(name);
        std::fs::create_dir_all(&root.path).map_err(|e| SkillError::Io {
            path: root.path.clone(),
            source: e,
        })?;
        std::fs::create_dir(&dir).map_err(|e| SkillError::Io {
            path: dir.clone(),
            source: e,
        })?;
        write_atomic(&dir.join("SKILL.md"), &text)?;
        change.written.push(display(home, &dir));
    }
    for f in removing {
        remove_copy(&f.dir)?;
        change.removed.push(display(home, &f.dir));
    }
    Ok(change)
}

/// Deletes every copy of a skill in the service user's home, with the
/// files beside its `SKILL.md`. Copies outside the home (such as
/// `/etc/codex/skills`) are kept. Refused when any copy changed since
/// `version` was read.
pub fn delete_skill(
    home: &Path,
    config_home: Option<&Path>,
    name: &str,
    version: &str,
) -> Result<SkillChange, SkillError> {
    let detail = read_skill(home, config_home, name)?;
    if detail.version != version {
        return Err(SkillError::Changed(name.to_owned()));
    }
    let roots = skill_roots(home, config_home);
    let found = find_copies(home, &roots, name);
    if found.iter().all(|f| f.read_only) {
        return Err(SkillError::Invalid(format!(
            "{name} is installed only outside the service user's home and cannot be deleted here"
        )));
    }
    let mut change = SkillChange::default();
    for f in found.iter().filter(|f| !f.read_only) {
        remove_copy(&f.dir)?;
        change.removed.push(display(home, &f.dir));
    }
    Ok(change)
}

/// Removes one skill directory. A link is removed, not what it points to.
fn remove_copy(dir: &Path) -> Result<(), SkillError> {
    let io = |source| SkillError::Io {
        path: dir.to_path_buf(),
        source,
    };
    let meta = std::fs::symlink_metadata(dir).map_err(io)?;
    if meta.file_type().is_symlink() {
        std::fs::remove_file(dir).map_err(io)
    } else {
        std::fs::remove_dir_all(dir).map_err(io)
    }
}

/// First line of the body of a skill the hub writes and keeps up to date
/// itself. Only skills that carry it are rewritten or removed.
pub const MANAGED_MARKER: &str = "<!-- Managed by Atreon Hub: rewritten when the integration is saved and removed when it is removed. Edits made here are lost. -->";

/// A skill the hub owns, such as the guide to `atreon azure`.
#[derive(Debug, Clone)]
pub struct ManagedSkill<'a> {
    pub name: &'a str,
    pub description: &'a str,
    /// Markdown after the front matter, without the marker.
    pub body: &'a str,
}

/// The folders a managed skill goes to: Claude Code's and the shared
/// `~/.agents/skills` (Codex), which OpenCode reads too.
fn managed_roots(home: &Path, config_home: Option<&Path>) -> Vec<SkillRoot> {
    let mut roots = skill_roots(home, config_home);
    roots.truncate(2);
    roots
}

/// Whether `dir` is a real folder whose `SKILL.md` carries the marker.
fn is_managed(dir: &Path) -> bool {
    let meta = std::fs::symlink_metadata(dir);
    if !meta.is_ok_and(|m| m.is_dir()) {
        return false;
    }
    std::fs::read_to_string(dir.join("SKILL.md")).is_ok_and(|t| t.contains(MANAGED_MARKER))
}

/// Writes or rewrites a managed skill so Claude Code, Codex and OpenCode see
/// it, and returns its directories as shown to the operator. A skill of the
/// same name that the hub did not write is never replaced: nothing is
/// written then.
pub fn install_managed_skill(
    home: &Path,
    config_home: Option<&Path>,
    skill: &ManagedSkill<'_>,
) -> Result<Vec<String>, SkillError> {
    let description = check_text(skill.description, skill.body)?;
    let destinations = managed_roots(home, config_home);
    // Every folder an agent reads, so a skill of the operator's with the
    // same name, anywhere, is left alone.
    let roots = skill_roots(home, config_home);
    for root in &roots {
        let dir = root.path.join(skill.name);
        let ours = destinations.iter().any(|d| d.path == root.path) && is_managed(&dir);
        if std::fs::symlink_metadata(&dir).is_ok() && !ours {
            return Err(SkillError::Exists {
                name: skill.name.to_owned(),
                location: display(home, &dir),
            });
        }
    }
    if let Some(other) = scan(home, &roots)
        .into_iter()
        .find(|s| s.name == skill.name)
        .and_then(|s| {
            s.locations.into_iter().find(|l| {
                !destinations
                    .iter()
                    .any(|d| *l == display(home, &d.path.join(skill.name)))
            })
        })
    {
        return Err(SkillError::Exists {
            name: skill.name.to_owned(),
            location: other,
        });
    }

    let body = format!(
        "{MANAGED_MARKER}\n\n{}",
        skill.body.trim_start_matches(['\n', '\r'])
    );
    let text = compose(&[format!("name: {}", skill.name)], description, &body);
    let mut out = Vec::new();
    for root in &destinations {
        let dir = root.path.join(skill.name);
        std::fs::create_dir_all(&dir).map_err(|source| SkillError::Io {
            path: dir.clone(),
            source,
        })?;
        write_atomic(&dir.join("SKILL.md"), &text)?;
        out.push(display(home, &dir));
    }
    Ok(out)
}

/// The directories of a managed skill the hub wrote, as shown to the
/// operator.
pub fn managed_skill_locations(home: &Path, config_home: Option<&Path>, name: &str) -> Vec<String> {
    managed_roots(home, config_home)
        .iter()
        .map(|r| r.path.join(name))
        .filter(|d| is_managed(d))
        .map(|d| display(home, &d))
        .collect()
}

/// Removes the copies of a managed skill that carry the marker and returns
/// them. A folder with other files keeps them: only `SKILL.md` goes.
pub fn remove_managed_skill(
    home: &Path,
    config_home: Option<&Path>,
    name: &str,
) -> Result<Vec<String>, SkillError> {
    let mut out = Vec::new();
    for root in managed_roots(home, config_home) {
        let dir = root.path.join(name);
        if !is_managed(&dir) {
            continue;
        }
        let file = dir.join("SKILL.md");
        std::fs::remove_file(&file).map_err(|source| SkillError::Io { path: file, source })?;
        let _ = std::fs::remove_dir(&dir);
        out.push(display(home, &dir));
    }
    Ok(out)
}

/// Replaces `path` with `text` through a temporary file in the same folder.
fn write_atomic(path: &Path, text: &str) -> Result<(), SkillError> {
    let io = |source| SkillError::Io {
        path: path.to_path_buf(),
        source,
    };
    let tmp = path.with_file_name(".SKILL.md.atreon-tmp");
    std::fs::write(&tmp, text).map_err(io)?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io(e)
    })
}

pub(crate) fn display(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct FrontMatter {
    name: Option<String>,
    description: Option<String>,
}

fn read_front_matter(path: &Path) -> Result<FrontMatter, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut text = String::new();
    file.take(MAX_READ)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    parse_front_matter(&text).ok_or_else(|| "SKILL.md has no front matter".to_owned())
}

/// Reads `name` and `description` from YAML front matter: plain or quoted
/// single-line values, and `|` or `>` block values. Other keys are ignored.
fn parse_front_matter(text: &str) -> Option<FrontMatter> {
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let body: Vec<&str> = lines.take_while(|l| l.trim_end() != "---").collect();
    let mut front = FrontMatter::default();
    let mut i = 0;
    while i < body.len() {
        let line = body[i];
        i += 1;
        if line.starts_with([' ', '\t']) {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        if key != "name" && key != "description" {
            continue;
        }
        let value = value.trim();
        let text = if value.starts_with(['|', '>']) {
            let folded = value.starts_with('>');
            let mut parts = Vec::new();
            while i < body.len() && (body[i].starts_with([' ', '\t']) || body[i].trim().is_empty())
            {
                parts.push(body[i].trim());
                i += 1;
            }
            parts
                .join(if folded { " " } else { "\n" })
                .trim()
                .to_owned()
        } else {
            unquote(value)
        };
        let text = text.chars().take(MAX_DESCRIPTION).collect::<String>();
        if text.is_empty() {
            continue;
        }
        if key == "name" {
            front.name = Some(text);
        } else {
            front.description = Some(text);
        }
    }
    Some(front)
}

pub(crate) fn unquote(value: &str) -> String {
    let v = value.trim();
    if v.len() >= 2
        && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\'')))
    {
        let inner = &v[1..v.len() - 1];
        if v.starts_with('"') {
            let mut out = String::with_capacity(inner.len());
            let mut chars = inner.chars();
            while let Some(c) = chars.next() {
                if c != '\\' {
                    out.push(c);
                    continue;
                }
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => out.push('\\'),
                }
            }
            out
        } else {
            inner.replace("''", "'")
        }
    } else {
        v.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_skill_is_written_rewritten_and_removed() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let skill = |body| ManagedSkill {
            name: "atreon-azure",
            description: "Use Azure DevOps",
            body,
        };
        let locations = install_managed_skill(h, None, &skill("one")).unwrap();
        assert_eq!(
            locations,
            [
                "~/.claude/skills/atreon-azure",
                "~/.agents/skills/atreon-azure"
            ]
        );
        install_managed_skill(h, None, &skill("two")).unwrap();
        let text = std::fs::read_to_string(h.join(".agents/skills/atreon-azure/SKILL.md")).unwrap();
        assert!(text.contains(MANAGED_MARKER) && text.ends_with("two\n"));
        assert_eq!(managed_skill_locations(h, None, "atreon-azure").len(), 2);
        assert_eq!(
            remove_managed_skill(h, None, "atreon-azure").unwrap().len(),
            2
        );
        assert!(!h.join(".claude/skills/atreon-azure").exists());
        assert!(managed_skill_locations(h, None, "atreon-azure").is_empty());
    }

    #[test]
    fn managed_skill_never_replaces_the_operators() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let dir = h.join(".config/opencode/skills/atreon-azure");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            "---\nname: atreon-azure\ndescription: mine\n---\nmine\n",
        )
        .unwrap();
        let skill = ManagedSkill {
            name: "atreon-azure",
            description: "Use Azure DevOps",
            body: "x",
        };
        assert!(matches!(
            install_managed_skill(h, None, &skill),
            Err(SkillError::Exists { .. })
        ));
        assert!(!h.join(".claude/skills/atreon-azure").exists());
        // Removing leaves it too.
        assert!(
            remove_managed_skill(h, None, "atreon-azure")
                .unwrap()
                .is_empty()
        );
        assert!(dir.join("SKILL.md").exists());
    }

    fn skill(dir: &Path, name: &str, body: &str) {
        let d = dir.join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("SKILL.md"), body).unwrap();
    }

    #[test]
    fn front_matter_values() {
        let f = parse_front_matter(
            "---\nname: review\ndescription: \"Reviews code: \\\"carefully\\\"\"\nlicense: MIT\n---\n# Body\nname: not this\n",
        )
        .unwrap();
        assert_eq!(f.name.as_deref(), Some("review"));
        assert_eq!(
            f.description.as_deref(),
            Some("Reviews code: \"carefully\"")
        );

        let f = parse_front_matter("---\nname: 'it''s'\ndescription: >\n  One\n  two\nx: y\n---\n")
            .unwrap();
        assert_eq!(f.name.as_deref(), Some("it's"));
        assert_eq!(f.description.as_deref(), Some("One two"));
        assert_eq!(parse_front_matter("# no front matter"), None);
    }

    fn tools(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| t.to_string()).collect()
    }

    #[test]
    fn destinations_follow_the_chosen_agents() {
        let h = Path::new("/home/u");
        let paths = |t: &[&str]| -> Vec<String> {
            skill_destinations(h, None, &tools(t))
                .unwrap()
                .into_iter()
                .map(|r| r.display)
                .collect()
        };
        assert_eq!(paths(&[CLAUDE_CODE]), ["~/.claude/skills"]);
        assert_eq!(paths(&[CODEX, OPENCODE]), ["~/.agents/skills"]);
        assert_eq!(paths(&[OPENCODE]), ["~/.config/opencode/skills"]);
        assert_eq!(
            paths(&[CLAUDE_CODE, CODEX, OPENCODE]),
            ["~/.claude/skills", "~/.agents/skills"]
        );
        assert!(skill_destinations(h, None, &[]).is_err());
        assert!(skill_destinations(h, None, &tools(&["shell"])).is_err());
    }

    #[test]
    fn adds_a_skill_and_never_replaces_one() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let chosen = tools(&[CLAUDE_CODE, CODEX]);
        let new = NewSkill {
            name: "release-notes",
            description: "Drafts \"release\" notes \\ fast",
            body: "# Release notes\n",
            tools: &chosen,
        };
        let written = add_skill(h, None, &new).unwrap();
        assert_eq!(
            written,
            [
                "~/.claude/skills/release-notes",
                "~/.agents/skills/release-notes"
            ]
        );
        let skills = scan(h, &skill_roots(h, None));
        assert_eq!(skills.len(), 1);
        assert_eq!(
            skills[0].description.as_deref(),
            Some("Drafts \"release\" notes \\ fast")
        );
        assert_eq!(skills[0].tools, [CLAUDE_CODE, CODEX, OPENCODE]);

        // Already present in one folder: nothing is written anywhere.
        let only_codex = tools(&[CODEX]);
        let again = NewSkill {
            tools: &only_codex,
            ..new.clone()
        };
        assert!(matches!(
            add_skill(h, None, &again),
            Err(SkillError::Exists { .. })
        ));
        let opencode = tools(&[OPENCODE]);
        let other = NewSkill {
            name: "solo",
            tools: &opencode,
            ..new.clone()
        };
        std::fs::create_dir_all(h.join(".config/opencode/skills/solo")).unwrap();
        assert!(matches!(
            add_skill(h, None, &other),
            Err(SkillError::Exists { .. })
        ));

        for bad in ["", "Bad", "a--b", "-a", "a_b"] {
            let n = NewSkill {
                name: bad,
                ..new.clone()
            };
            assert!(
                matches!(add_skill(h, None, &n), Err(SkillError::Invalid(_))),
                "{bad}"
            );
        }
        let n = NewSkill {
            name: "x",
            description: "two\nlines",
            ..new.clone()
        };
        assert!(matches!(
            add_skill(h, None, &n),
            Err(SkillError::Invalid(_))
        ));
    }

    #[test]
    fn edits_every_copy_and_keeps_other_fields() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let original = "---\nname: review\nlicense: MIT\ndescription: >\n  Old\n  text\nallowed-tools: Read\n---\n\n# Old\n";
        skill(&h.join(".claude/skills"), "review", original);
        skill(&h.join(".agents/skills"), "review", original);

        let detail = read_skill(h, None, "review").unwrap();
        assert_eq!(detail.description, "Old text");
        assert_eq!(detail.body, "# Old");
        assert_eq!(detail.copies.len(), 2);
        assert!(!detail.copies_differ);

        let all = tools(&[CLAUDE_CODE, CODEX]);
        let update = SkillUpdate {
            description: "New",
            body: "# New\n",
            tools: &all,
            version: &detail.version,
        };
        let change = update_skill(h, None, "review", &update).unwrap();
        assert_eq!(change.written.len(), 2);
        assert!(change.removed.is_empty());
        let text = std::fs::read_to_string(h.join(".agents/skills/review/SKILL.md")).unwrap();
        assert_eq!(
            text,
            "---\nname: review\nlicense: MIT\nallowed-tools: Read\ndescription: \"New\"\n---\n\n# New\n"
        );

        // The old version is refused now.
        assert!(matches!(
            update_skill(h, None, "review", &update),
            Err(SkillError::Changed(_))
        ));
        assert!(matches!(
            read_skill(h, None, "nope"),
            Err(SkillError::NotFound(_))
        ));
    }

    #[test]
    fn editing_can_give_access_to_more_agents() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        skill(
            &h.join(".claude/skills"),
            "notes",
            "---\nname: notes\ndescription: Takes notes\n---\nBody\n",
        );
        let detail = read_skill(h, None, "notes").unwrap();
        let all = tools(&[CLAUDE_CODE, CODEX, OPENCODE]);
        let update = SkillUpdate {
            description: "Takes notes",
            body: "Body\n",
            tools: &all,
            version: &detail.version,
        };
        let change = update_skill(h, None, "notes", &update).unwrap();
        assert_eq!(
            change.written,
            ["~/.claude/skills/notes", "~/.agents/skills/notes"]
        );
        let skills = scan(h, &skill_roots(h, None));
        assert_eq!(skills[0].tools, [CLAUDE_CODE, CODEX, OPENCODE]);

        // A skill with other files is not copied to another agent.
        std::fs::write(h.join(".claude/skills/notes/run.sh"), "echo").unwrap();
        std::fs::remove_dir_all(h.join(".agents/skills/notes")).unwrap();
        let detail = read_skill(h, None, "notes").unwrap();
        let update = SkillUpdate {
            version: &detail.version,
            ..update
        };
        assert!(matches!(
            update_skill(h, None, "notes", &update),
            Err(SkillError::Invalid(_))
        ));
    }

    #[test]
    fn editing_can_take_access_away() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let text = "---\nname: notes\ndescription: Takes notes\n---\nBody\n";
        skill(&h.join(".claude/skills"), "notes", text);
        skill(&h.join(".agents/skills"), "notes", text);
        std::fs::write(h.join(".claude/skills/notes/run.sh"), "echo").unwrap();

        // Claude Code left out: its copy goes, with the files beside it.
        let detail = read_skill(h, None, "notes").unwrap();
        let codex = tools(&[CODEX, OPENCODE]);
        let update = SkillUpdate {
            description: "Takes notes",
            body: "Body\n",
            tools: &codex,
            version: &detail.version,
        };
        let change = update_skill(h, None, "notes", &update).unwrap();
        assert_eq!(change.written, ["~/.agents/skills/notes"]);
        assert_eq!(change.removed, ["~/.claude/skills/notes"]);
        assert!(!h.join(".claude/skills/notes").exists());

        // OpenCode only: it gets its own copy before Codex's is removed.
        let detail = read_skill(h, None, "notes").unwrap();
        let opencode = tools(&[OPENCODE]);
        let update = SkillUpdate {
            tools: &opencode,
            version: &detail.version,
            ..update
        };
        let change = update_skill(h, None, "notes", &update).unwrap();
        assert_eq!(change.written, ["~/.config/opencode/skills/notes"]);
        assert_eq!(change.removed, ["~/.agents/skills/notes"]);
        let skills = scan(h, &skill_roots(h, None));
        assert_eq!(skills[0].tools, [OPENCODE]);
    }

    #[test]
    fn deletes_every_copy_in_the_home() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let text = "---\nname: notes\ndescription: Takes notes\n---\nBody\n";
        skill(&h.join(".claude/skills"), "notes", text);
        skill(&h.join(".agents/skills"), "notes", text);
        skill(
            &h.join(".claude/skills"),
            "other",
            text.replace("notes", "other").as_str(),
        );
        assert!(matches!(
            delete_skill(h, None, "notes", "stale"),
            Err(SkillError::Changed(_))
        ));
        let detail = read_skill(h, None, "notes").unwrap();
        let change = delete_skill(h, None, "notes", &detail.version).unwrap();
        assert_eq!(
            change.removed,
            ["~/.claude/skills/notes", "~/.agents/skills/notes"]
        );
        let skills = scan(h, &skill_roots(h, None));
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "other");
    }

    #[test]
    fn groups_by_name_and_merges_tools() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let ok = "---\nname: deploy\ndescription: Ship it\n---\n";
        skill(&h.join(".claude/skills"), "deploy", ok);
        skill(&h.join(".agents/skills"), "deploy", ok);
        skill(&h.join(".claude/skills"), "plain", "no front matter");
        skill(
            &h.join(".config/opencode/skills"),
            "solo",
            "---\nname: solo\n---\n",
        );
        std::fs::create_dir_all(h.join(".claude/skills/synced/nested")).unwrap();
        skill(&h.join(".claude/skills"), ".hidden", ok);

        let roots = skill_roots(h, None);
        assert!(
            roots
                .iter()
                .any(|r| r.display == "~/.claude/skills" && r.exists)
        );
        let skills = scan(h, &roots);
        let names: Vec<&str> = skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["deploy", "plain", "solo"]);

        let deploy = &skills[0];
        assert_eq!(deploy.tools, [CLAUDE_CODE, CODEX, OPENCODE]);
        assert_eq!(
            deploy.locations,
            ["~/.claude/skills/deploy", "~/.agents/skills/deploy"]
        );
        assert!(deploy.problems.is_empty());

        assert_eq!(skills[1].tools, [CLAUDE_CODE, OPENCODE]);
        assert!(skills[1].problems[0].contains("no front matter"));
        assert_eq!(skills[2].tools, [OPENCODE]);
        assert!(skills[2].problems[0].contains("no description"));
    }
}
