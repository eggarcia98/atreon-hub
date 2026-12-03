//! Global (user-level) skills each agent can see.
//!
//! A skill is a directory with a `SKILL.md` file whose front matter gives
//! its `name` and `description`. Each tool reads its own folders, and some
//! read the others' folders too, so the same skill may be visible to one,
//! two or all three agents. The folders come from each tool's documentation
//! and are verified per installed version (see docs/AGENT_ADAPTERS.md).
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
        let Ok(entries) = std::fs::read_dir(&root.path) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| e.path())
            .filter(|p| p.join("SKILL.md").is_file())
            .collect();
        dirs.sort();
        for dir in dirs {
            let folder = dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let (front, problem) = match read_front_matter(&dir.join("SKILL.md")) {
                Ok(front) => (front, None),
                Err(why) => (FrontMatter::default(), Some(why)),
            };
            let name = front.name.clone().unwrap_or_else(|| folder.clone());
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

fn display(home: &Path, path: &Path) -> String {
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

fn unquote(value: &str) -> String {
    let v = value.trim();
    if v.len() >= 2
        && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\'')))
    {
        let inner = &v[1..v.len() - 1];
        if v.starts_with('"') {
            inner.replace("\\\"", "\"").replace("\\n", "\n")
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
