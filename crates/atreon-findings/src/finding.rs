//! Finding documents: `findings/<id>.md`, Markdown with front matter.
//!
//! ```text
//! ---
//! id: 6f0c2a4e-…
//! repository: backend
//! type: bug
//! severity: high
//! status: open
//! origin: agent
//! created_at: 2026-12-01T10:00:00Z
//! ---
//!
//! # Token not refreshed
//!
//! Description, any number of paragraphs.
//!
//! ## Location
//!
//! src/auth.rs:42
//!
//! ## Suggested action
//!
//! Refresh the token before it expires.
//! ```
//!
//! The `## Location` and `## Suggested action` sections are optional.

use std::fmt;
use std::str::FromStr;

use atreon_core::{FindingId, RepoId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::text::{check_multiline, check_single_line};

const FENCE: &str = "---";
const LOCATION_HEADING: &str = "## Location";
const ACTION_HEADING: &str = "## Suggested action";

/// Maximum title length, in characters.
pub const MAX_TITLE_CHARS: usize = 200;
/// Maximum description or suggested-action length, in characters.
pub const MAX_BODY_CHARS: usize = 20_000;
/// Maximum location length, in characters.
pub const MAX_LOCATION_CHARS: usize = 500;

macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident, $what:literal, { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            /// Every value, in display order.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl FromStr for $name {
            type Err = String;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s {
                    $($text => Ok(Self::$variant),)+
                    _ => Err(format!(
                        concat!("unknown ", $what, " {:?} (expected one of: {})"),
                        s,
                        Self::ALL.iter().map(|v| v.as_str()).collect::<Vec<_>>().join(", ")
                    )),
                }
            }
        }
    };
}

text_enum!(
    /// What kind of problem a finding describes.
    FindingType, "type", {
        Bug => "bug",
        Security => "security",
        Performance => "performance",
        Refactor => "refactor",
        Improvement => "improvement",
    }
);

text_enum!(
    /// How serious a finding is.
    Severity, "severity", {
        Low => "low",
        Medium => "medium",
        High => "high",
        Critical => "critical",
    }
);

text_enum!(
    /// Where a finding stands. Any status may change to any other.
    FindingStatus, "status", {
        Open => "open",
        Acknowledged => "acknowledged",
        Resolved => "resolved",
        Dismissed => "dismissed",
    }
);

text_enum!(
    /// Who created a finding.
    Origin, "origin", {
        Operator => "operator",
        Agent => "agent",
    }
);

/// A validated finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub id: FindingId,
    pub repository: RepoId,
    #[serde(rename = "type")]
    pub kind: FindingType,
    pub severity: Severity,
    pub status: FindingStatus,
    pub origin: Origin,
    /// UTC timestamp (RFC 3339).
    pub created_at: String,
    pub title: String,
    pub description: String,
    /// Repository-relative location, for example `src/auth.rs:42`.
    pub location: Option<String>,
    pub action: Option<String>,
}

/// The operator- or agent-supplied part of a new finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewFinding {
    pub repository: RepoId,
    pub kind: FindingType,
    pub severity: Severity,
    pub origin: Origin,
    pub title: String,
    pub description: String,
    pub location: Option<String>,
    pub action: Option<String>,
}

/// Normalizes line endings and trims; an empty optional field becomes `None`.
fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n").trim().to_owned()
}

fn normalize_optional(text: Option<&str>) -> Option<String> {
    text.map(normalize).filter(|t| !t.is_empty())
}

/// A body line that would be read back as a section heading.
fn has_reserved_line(text: &str) -> bool {
    text.lines().any(|l| {
        let l = l.trim_end();
        l == LOCATION_HEADING || l == ACTION_HEADING || l == FENCE
    })
}

fn check_body(field: &str, text: &str, required: bool) -> Result<(), String> {
    if required && text.is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    check_multiline(field, text, MAX_BODY_CHARS)?;
    if has_reserved_line(text) {
        return Err(format!(
            "{field} must not contain a line that is exactly {LOCATION_HEADING:?}, \
             {ACTION_HEADING:?} or {FENCE:?}"
        ));
    }
    Ok(())
}

fn check_location(location: &str) -> Result<(), String> {
    check_single_line("location", location, MAX_LOCATION_CHARS)?;
    if location.starts_with('/') {
        return Err("location must be relative to the repository".into());
    }
    Ok(())
}

impl Finding {
    /// Validates `new` and assigns its ID, `open` status and creation time.
    pub fn create(new: NewFinding) -> Result<Self, String> {
        let created_at = OffsetDateTime::now_utc()
            .replace_nanosecond(0)
            .map_err(|e| e.to_string())?
            .format(&Rfc3339)
            .map_err(|e| e.to_string())?;
        let finding = Self {
            id: FindingId::generate(),
            repository: new.repository,
            kind: new.kind,
            severity: new.severity,
            status: FindingStatus::Open,
            origin: new.origin,
            created_at,
            title: normalize(&new.title),
            description: normalize(&new.description),
            location: normalize_optional(new.location.as_deref()),
            action: normalize_optional(new.action.as_deref()),
        };
        finding.validate()?;
        Ok(finding)
    }

    /// Checks every field's format.
    pub fn validate(&self) -> Result<(), String> {
        check_single_line("title", &self.title, MAX_TITLE_CHARS)?;
        if self.title.is_empty() {
            return Err("title must not be empty".into());
        }
        check_body("description", &self.description, true)?;
        if let Some(location) = &self.location {
            check_location(location)?;
        }
        if let Some(action) = &self.action {
            check_body("suggested action", action, true)?;
        }
        let parsed = OffsetDateTime::parse(&self.created_at, &Rfc3339)
            .map_err(|e| format!("created_at is not an RFC 3339 timestamp: {e}"))?;
        if !parsed.offset().is_utc() {
            return Err("created_at must be in UTC".into());
        }
        Ok(())
    }

    /// File name inside `findings/`.
    pub fn file_name(&self) -> String {
        file_name(self.id)
    }

    /// The document text.
    pub fn render(&self) -> String {
        let mut out = format!(
            "{FENCE}\nid: {}\nrepository: {}\ntype: {}\nseverity: {}\nstatus: {}\norigin: {}\ncreated_at: {}\n{FENCE}\n\n# {}\n\n{}\n",
            self.id,
            self.repository,
            self.kind,
            self.severity,
            self.status,
            self.origin,
            self.created_at,
            self.title,
            self.description,
        );
        if let Some(location) = &self.location {
            out.push_str(&format!("\n{LOCATION_HEADING}\n\n{location}\n"));
        }
        if let Some(action) = &self.action {
            out.push_str(&format!("\n{ACTION_HEADING}\n\n{action}\n"));
        }
        out
    }

    /// Parses and validates a document.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.replace("\r\n", "\n");
        let rest = text
            .strip_prefix("---\n")
            .ok_or("the file must start with a `---` front-matter line")?;
        let (front, body) = rest
            .split_once("\n---\n")
            .ok_or("the front matter is not closed with a `---` line")?;

        let mut fields: Vec<(&str, &str)> = Vec::new();
        for line in front.lines() {
            let (key, value) = line
                .split_once(':')
                .ok_or_else(|| format!("front-matter line {line:?} is not `key: value`"))?;
            let key = key.trim();
            if fields.iter().any(|(k, _)| *k == key) {
                return Err(format!("front-matter field {key:?} appears twice"));
            }
            fields.push((key, value.trim()));
        }
        const KNOWN: [&str; 7] = [
            "id",
            "repository",
            "type",
            "severity",
            "status",
            "origin",
            "created_at",
        ];
        if let Some((unknown, _)) = fields.iter().find(|(k, _)| !KNOWN.contains(k)) {
            return Err(format!("unknown front-matter field {unknown:?}"));
        }
        let get = |key: &str| {
            fields
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| *v)
                .ok_or_else(|| format!("front-matter field {key:?} is missing"))
        };

        let body = body.trim_start_matches('\n');
        let (first, after_title) = body.split_once('\n').unwrap_or((body, ""));
        let title = first
            .strip_prefix("# ")
            .ok_or("the body must start with a `# Title` line")?;

        // Split the rest at the optional section headings.
        // Index 0: description, 1: location, 2: suggested action.
        let mut sections: [Option<Vec<&str>>; 3] = [Some(Vec::new()), None, None];
        let mut current = 0;
        for line in after_title.lines() {
            let heading = match line.trim_end() {
                LOCATION_HEADING => Some(1),
                ACTION_HEADING => Some(2),
                _ => None,
            };
            match heading {
                Some(index) if sections[index].is_some() => {
                    return Err(format!("section {:?} appears twice", line.trim_end()));
                }
                Some(index) => {
                    sections[index] = Some(Vec::new());
                    current = index;
                }
                None => sections[current].get_or_insert_with(Vec::new).push(line),
            }
        }
        let join = |lines: &[&str]| lines.join("\n").trim().to_owned();
        let [description, location, action] = sections;
        let description = description.unwrap_or_default();

        let finding = Self {
            id: get("id")?
                .parse()
                .map_err(|e: atreon_core::IdError| e.to_string())?,
            repository: RepoId::new(get("repository")?).map_err(|e| e.to_string())?,
            kind: get("type")?.parse()?,
            severity: get("severity")?.parse()?,
            status: get("status")?.parse()?,
            origin: get("origin")?.parse()?,
            created_at: get("created_at")?.to_owned(),
            title: title.trim().to_owned(),
            description: join(&description),
            location: location.as_deref().map(join),
            action: action.as_deref().map(join),
        };
        finding.validate()?;
        Ok(finding)
    }
}

/// File name of the finding with `id`.
pub fn file_name(id: FindingId) -> String {
    format!("{id}.md")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> NewFinding {
        NewFinding {
            repository: RepoId::new("backend").unwrap(),
            kind: FindingType::Bug,
            severity: Severity::High,
            origin: Origin::Agent,
            title: "  Token not refreshed ".into(),
            description: "The token expires.\r\n\nSecond paragraph.".into(),
            location: Some("src/auth.rs:42".into()),
            action: Some("Refresh it early.".into()),
        }
    }

    #[test]
    fn round_trips_through_text() {
        let finding = Finding::create(sample()).unwrap();
        assert_eq!(finding.title, "Token not refreshed");
        assert_eq!(
            finding.description,
            "The token expires.\n\nSecond paragraph."
        );
        assert_eq!(finding.status, FindingStatus::Open);
        assert!(finding.created_at.ends_with('Z'));
        let text = finding.render();
        assert!(text.starts_with("---\nid: "));
        assert_eq!(Finding::parse(&text).unwrap(), finding);
    }

    #[test]
    fn optional_sections_round_trip_when_absent() {
        let mut new = sample();
        new.location = Some("   ".into());
        new.action = None;
        let finding = Finding::create(new).unwrap();
        assert_eq!(finding.location, None);
        assert!(!finding.render().contains("## "));
        assert_eq!(Finding::parse(&finding.render()).unwrap(), finding);
    }

    #[test]
    fn rejects_invalid_input() {
        type Case = (fn(&mut NewFinding), &'static str);
        let cases: Vec<Case> = vec![
            (|n| n.title = " ".into(), "title must not be empty"),
            (|n| n.title = "a\nb".into(), "title"),
            (|n| n.title = "x".repeat(201), "title"),
            (
                |n| n.description = String::new(),
                "description must not be empty",
            ),
            (
                |n| n.description = "a\n## Location\nb".into(),
                "must not contain a line",
            ),
            (|n| n.description = "a\u{7}b".into(), "control"),
            (|n| n.location = Some("/etc/passwd".into()), "relative"),
            (|n| n.action = Some("---".into()), "must not contain a line"),
        ];
        for (mutate, expected) in cases {
            let mut new = sample();
            mutate(&mut new);
            let err = Finding::create(new).unwrap_err();
            assert!(
                err.contains(expected),
                "{err:?} should contain {expected:?}"
            );
        }
    }

    #[test]
    fn hand_edited_files_are_rejected_with_a_reason() {
        let good = Finding::create(sample()).unwrap().render();
        let cases = [
            ("no front matter", "# Title\n", "must start"),
            (
                "bad severity",
                &good.replace("severity: high", "severity: urgent"),
                "unknown severity",
            ),
            (
                "extra field",
                &good.replace("origin: agent", "origin: agent\nowner: me"),
                "unknown front-matter field",
            ),
            (
                "duplicate",
                &good.replace("origin: agent", "origin: agent\norigin: operator"),
                "twice",
            ),
            (
                "missing",
                &good.replace("status: open\n", ""),
                "\"status\" is missing",
            ),
            ("no title", &good.replace("# Token", "Token"), "# Title"),
            (
                "bad time",
                &good.replacen("created_at: 20", "created_at: x20", 1),
                "RFC 3339",
            ),
            (
                "two sections",
                &format!("{good}\n## Location\n\nb\n"),
                "twice",
            ),
        ];
        for (name, text, expected) in cases {
            let err = Finding::parse(text).unwrap_err();
            assert!(
                err.contains(expected),
                "{name}: {err:?} should contain {expected:?}"
            );
        }
    }

    #[test]
    fn enums_parse_their_text_and_list_choices() {
        assert_eq!(
            "security".parse::<FindingType>().unwrap(),
            FindingType::Security
        );
        assert_eq!(
            "dismissed".parse::<FindingStatus>().unwrap(),
            FindingStatus::Dismissed
        );
        let err = "huge".parse::<Severity>().unwrap_err();
        assert!(err.contains("low, medium, high, critical"), "{err}");
    }
}
