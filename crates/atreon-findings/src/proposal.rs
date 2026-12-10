//! `proposal.json`: what a pre-room's agent suggests, as data.
//!
//! An agent in a pre-room talks an idea through with the operator and
//! records its verdict, its feedback and the rooms it would open (with
//! repositories, a branch and the findings each should take). The web UI
//! shows it in a pop-up; accepting one room opens the room creation form
//! prefilled with it. Nothing here creates a room: the operator does.

use std::collections::HashSet;

use atreon_core::{FindingId, RepoId, RoomId, RoomKind};
use serde::{Deserialize, Serialize};

/// Current `proposal.json` format.
pub const PROPOSAL_VERSION: u32 = 1;
/// Most rooms one proposal suggests.
pub const MAX_PROPOSED_ROOMS: usize = 10;
/// Longest feedback, in characters.
pub const MAX_SUMMARY_CHARS: usize = 8000;
/// Longest note on a proposed room, in characters.
pub const MAX_NOTES_CHARS: usize = 4000;
/// Longest proposed room title, in characters (as for rooms).
pub const MAX_ROOM_TITLE_CHARS: usize = 200;
/// Most repositories and findings in one proposed room.
pub const MAX_PROPOSED_REPOS: usize = 20;
pub const MAX_PROPOSED_FINDINGS: usize = 100;
/// Longest branch or base ref, in bytes.
const MAX_REF_LEN: usize = 255;

/// Whether the idea is worth a room, in the agent's view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Worth,
    NotWorth,
    Unsure,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Worth => "worth",
            Self::NotWorth => "not_worth",
            Self::Unsure => "unsure",
        }
    }

    /// Accepts `worth`, `not-worth` / `not_worth` and `unsure`.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "worth" => Ok(Self::Worth),
            "not-worth" | "not_worth" => Ok(Self::NotWorth),
            "unsure" => Ok(Self::Unsure),
            other => Err(format!(
                "unknown verdict {other:?}; use worth, not-worth or unsure"
            )),
        }
    }
}

/// One repository of a proposed room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedRepo {
    pub repo_id: RepoId,
    /// The base ref; the repository's default branch when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
}

/// A room the agent suggests opening.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedRoom {
    pub title: String,
    pub kind: RoomKind,
    /// The branch; the room kind's default when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub repositories: Vec<ProposedRepo>,
    /// Findings (of any room) this room should take on.
    #[serde(default)]
    pub findings: Vec<FindingId>,
    /// Why this room, and what it covers.
    #[serde(default)]
    pub notes: String,
}

/// The whole proposal of one pre-room.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Proposal {
    pub version: u32,
    pub room: RoomId,
    pub updated_at: String,
    #[serde(default)]
    pub updated_by: Option<String>,
    #[serde(default)]
    pub verdict: Option<Verdict>,
    /// Feedback on the idea, in Markdown.
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub rooms: Vec<ProposedRoom>,
}

/// One change to a proposal.
#[derive(Debug, Clone, PartialEq)]
pub enum ProposalOp {
    /// Set the verdict and the feedback; `None` keeps the current value.
    Feedback {
        verdict: Option<Verdict>,
        summary: Option<String>,
    },
    /// Add a room, or replace the one with the same title (ignoring case).
    PutRoom(ProposedRoom),
    /// Remove the room with this title (ignoring case).
    DropRoom { title: String },
    /// Empty the proposal: no verdict, feedback or rooms.
    Clear,
}

fn same_title(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

fn check_text(what: &str, text: &str, max: usize, multiline: bool) -> Result<(), String> {
    if text.chars().count() > max {
        return Err(format!("{what} is longer than {max} characters"));
    }
    let bad = |c: char| c.is_control() && !(multiline && (c == '\n' || c == '\t'));
    if text.chars().any(bad) {
        return Err(format!("{what} contains control characters"));
    }
    Ok(())
}

/// A branch or ref as the room form would accept it. Git validates it
/// again when the room is created.
fn check_ref(what: &str, r: &str) -> Result<(), String> {
    if r.is_empty()
        || r.len() > MAX_REF_LEN
        || r.starts_with('-')
        || r.contains("..")
        || r.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(format!("invalid {what} {r:?}"));
    }
    Ok(())
}

impl ProposedRoom {
    pub fn validate(&self) -> Result<(), String> {
        let title = self.title.trim();
        if title.is_empty() {
            return Err("a proposed room needs a title".into());
        }
        check_text("room title", title, MAX_ROOM_TITLE_CHARS, false)?;
        if let Some(branch) = &self.branch {
            check_ref("branch", branch)?;
        }
        if self.repositories.is_empty() {
            return Err(format!(
                "proposed room {title:?} needs at least one repository"
            ));
        }
        if self.repositories.len() > MAX_PROPOSED_REPOS {
            return Err(format!(
                "proposed room {title:?} lists too many repositories"
            ));
        }
        let mut seen = HashSet::new();
        for repo in &self.repositories {
            if !seen.insert(&repo.repo_id) {
                return Err(format!("repository {} is listed twice", repo.repo_id));
            }
            if let Some(base) = &repo.base_ref {
                check_ref("base ref", base)?;
            }
        }
        if self.findings.len() > MAX_PROPOSED_FINDINGS {
            return Err(format!("proposed room {title:?} lists too many findings"));
        }
        let mut seen = HashSet::new();
        for id in &self.findings {
            if !seen.insert(id) {
                return Err(format!("finding {id} is listed twice"));
            }
        }
        check_text("notes", &self.notes, MAX_NOTES_CHARS, true)
    }
}

impl Proposal {
    pub fn empty(room: RoomId, now: String) -> Self {
        Self {
            version: PROPOSAL_VERSION,
            room,
            updated_at: now,
            updated_by: None,
            verdict: None,
            summary: String::new(),
            rooms: Vec::new(),
        }
    }

    /// Whether there is anything to show.
    pub fn is_blank(&self) -> bool {
        self.verdict.is_none() && self.summary.trim().is_empty() && self.rooms.is_empty()
    }

    pub fn parse(text: &str, room: RoomId) -> Result<Self, String> {
        let proposal: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        proposal.validate(room)?;
        Ok(proposal)
    }

    pub fn to_json(&self) -> Vec<u8> {
        let mut out = serde_json::to_vec_pretty(self).expect("a proposal always serializes");
        out.push(b'\n');
        out
    }

    pub fn validate(&self, room: RoomId) -> Result<(), String> {
        if self.version != PROPOSAL_VERSION {
            return Err(format!("unsupported proposal version {}", self.version));
        }
        if self.room != room {
            return Err(format!("the proposal belongs to room {}", self.room));
        }
        check_text("feedback", &self.summary, MAX_SUMMARY_CHARS, true)?;
        if self.rooms.len() > MAX_PROPOSED_ROOMS {
            return Err(format!(
                "a proposal suggests at most {MAX_PROPOSED_ROOMS} rooms"
            ));
        }
        for (i, r) in self.rooms.iter().enumerate() {
            r.validate()?;
            if self.rooms[..i]
                .iter()
                .any(|o| same_title(&o.title, &r.title))
            {
                return Err(format!(
                    "two proposed rooms are titled {:?}",
                    r.title.trim()
                ));
            }
        }
        Ok(())
    }

    pub fn apply(&mut self, op: ProposalOp) -> Result<(), String> {
        match op {
            ProposalOp::Feedback { verdict, summary } => {
                if let Some(v) = verdict {
                    self.verdict = Some(v);
                }
                if let Some(s) = summary {
                    self.summary = s.trim().to_owned();
                }
            }
            ProposalOp::PutRoom(mut room) => {
                room.title = room.title.trim().to_owned();
                room.notes = room.notes.trim().to_owned();
                room.validate()?;
                match self
                    .rooms
                    .iter_mut()
                    .find(|r| same_title(&r.title, &room.title))
                {
                    Some(existing) => *existing = room,
                    None => self.rooms.push(room),
                }
            }
            ProposalOp::DropRoom { title } => {
                let before = self.rooms.len();
                self.rooms.retain(|r| !same_title(&r.title, &title));
                if self.rooms.len() == before {
                    return Err(format!("no proposed room is titled {:?}", title.trim()));
                }
            }
            ProposalOp::Clear => {
                self.verdict = None;
                self.summary.clear();
                self.rooms.clear();
            }
        }
        Ok(())
    }

    /// Plain text for `atreon proposal show`.
    pub fn to_text(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        if self.is_blank() {
            return "The proposal is empty.\n".into();
        }
        let verdict = self.verdict.map_or("not given", Verdict::as_str);
        let _ = writeln!(out, "Verdict: {verdict}");
        if !self.summary.is_empty() {
            let _ = writeln!(out, "\n{}", self.summary);
        }
        for r in &self.rooms {
            let _ = writeln!(out, "\nRoom: {} ({})", r.title, r.kind);
            if let Some(branch) = &r.branch {
                let _ = writeln!(out, "  branch: {branch}");
            }
            for repo in &r.repositories {
                let base = repo.base_ref.as_deref().unwrap_or("default branch");
                let _ = writeln!(out, "  repo: {} from {base}", repo.repo_id);
            }
            for f in &r.findings {
                let _ = writeln!(out, "  finding: {f}");
            }
            for line in r.notes.lines() {
                let _ = writeln!(out, "  {line}");
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(title: &str) -> ProposedRoom {
        ProposedRoom {
            title: title.into(),
            kind: RoomKind::Feature,
            branch: Some("feat/login".into()),
            repositories: vec![ProposedRepo {
                repo_id: RepoId::new("frontend").unwrap(),
                base_ref: None,
            }],
            findings: vec![],
            notes: "Why".into(),
        }
    }

    #[test]
    fn rooms_are_added_replaced_by_title_and_dropped() {
        let id = RoomId::new(4).unwrap();
        let mut p = Proposal::empty(id, "t".into());
        assert!(p.is_blank());
        p.apply(ProposalOp::Feedback {
            verdict: Some(Verdict::Worth),
            summary: Some("Good idea".into()),
        })
        .unwrap();
        p.apply(ProposalOp::PutRoom(room("Login"))).unwrap();
        p.apply(ProposalOp::PutRoom(room("Security fixes")))
            .unwrap();
        let mut changed = room(" login ");
        changed.notes = "New notes".into();
        p.apply(ProposalOp::PutRoom(changed)).unwrap();
        assert_eq!(p.rooms.len(), 2);
        assert_eq!(p.rooms[0].title, "login");
        assert_eq!(p.rooms[0].notes, "New notes");
        p.apply(ProposalOp::DropRoom {
            title: "SECURITY FIXES".into(),
        })
        .unwrap();
        assert_eq!(p.rooms.len(), 1);
        assert!(
            p.apply(ProposalOp::DropRoom {
                title: "nope".into()
            })
            .is_err()
        );
        p.validate(id).unwrap();
        let back = Proposal::parse(&String::from_utf8(p.to_json()).unwrap(), id).unwrap();
        assert_eq!(back, p);
        assert!(
            Proposal::parse(
                &String::from_utf8(p.to_json()).unwrap(),
                RoomId::new(5).unwrap()
            )
            .is_err()
        );
        p.apply(ProposalOp::Clear).unwrap();
        assert!(p.is_blank());
    }

    #[test]
    fn invalid_rooms_are_refused() {
        let mut p = Proposal::empty(RoomId::new(1).unwrap(), "t".into());
        let mut no_repos = room("x");
        no_repos.repositories.clear();
        let mut bad_branch = room("x");
        bad_branch.branch = Some("feat/a b".into());
        let mut dup = room("x");
        dup.repositories.push(dup.repositories[0].clone());
        let mut empty = room(" ");
        empty.notes.clear();
        let mut control = room("a\u{1b}[31m");
        control.notes.clear();
        for r in [no_repos, bad_branch, dup, empty, control] {
            assert!(p.apply(ProposalOp::PutRoom(r)).is_err());
        }
        assert!(p.rooms.is_empty());
        assert_eq!(Verdict::parse("not-worth").unwrap(), Verdict::NotWorth);
        assert!(Verdict::parse("maybe").is_err());
    }
}
