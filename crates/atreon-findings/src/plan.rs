//! `plan.json`: the room's plan and progress record, kept by its agents and
//! the operator through small validated operations, and shown by the room
//! docs site.
//!
//! Agents never write the file or any HTML themselves: they run `atreon
//! plan ...`, each command becomes one or more [`PlanOp`]s, and the whole
//! document is validated and replaced atomically under a lock. The log is
//! only ever appended to. See `docs/ROOM_DOCS.md`.

use std::fmt::Write as _;

use atreon_core::RoomId;
use serde::{Deserialize, Serialize};

use crate::text::{check_multiline, check_single_line};

/// Current `plan.json` schema version.
pub const PLAN_VERSION: u32 = 1;
/// Maximum length of a title, label, file reference or list entry.
pub const MAX_LINE_CHARS: usize = 300;
/// Maximum length of a Markdown body.
pub const MAX_BODY_CHARS: usize = 40_000;
/// Maximum entries of one list (assumptions, scope, labels, files, checks).
pub const MAX_LIST: usize = 200;
/// Maximum number of work items.
pub const MAX_ITEMS: usize = 1_000;
/// Maximum number of questions, sources or sections.
pub const MAX_ENTRIES: usize = 500;
/// Maximum number of log entries.
pub const MAX_LOG: usize = 10_000;
/// Deepest nesting of work items (for example story, task, step).
pub const MAX_DEPTH: usize = 3;
/// Log entries shown by `plan show` without `--all`.
pub const SHOWN_LOG: usize = 15;

/// Where a work item stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    Todo,
    Doing,
    Blocked,
    Done,
    /// Taken out of scope; kept so the record stays complete.
    Dropped,
}

impl ItemStatus {
    pub const ALL: [Self; 5] = [
        Self::Todo,
        Self::Doing,
        Self::Blocked,
        Self::Done,
        Self::Dropped,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Doing => "doing",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Dropped => "dropped",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|v| v.as_str() == s)
            .ok_or_else(|| format!("unknown status {s:?} (todo, doing, blocked, done, dropped)"))
    }

    fn mark(self) -> &'static str {
        match self {
            Self::Todo => "[ ]",
            Self::Doing => "[~]",
            Self::Blocked => "[!]",
            Self::Done => "[x]",
            Self::Dropped => "[-]",
        }
    }
}

/// What a log entry records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogKind {
    /// Work done; also written when an item's status changes.
    Progress,
    /// A decision and its reason.
    Decision,
    /// A change from what the plan said.
    Deviation,
    /// Something that went wrong while working (not a code finding).
    Incident,
    /// Something learned that changes the work.
    Discovery,
    /// What stops the work.
    Blocker,
}

impl LogKind {
    pub const ALL: [Self; 6] = [
        Self::Progress,
        Self::Decision,
        Self::Deviation,
        Self::Incident,
        Self::Discovery,
        Self::Blocker,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Progress => "progress",
            Self::Decision => "decision",
            Self::Deviation => "deviation",
            Self::Incident => "incident",
            Self::Discovery => "discovery",
            Self::Blocker => "blocker",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        Self::ALL.into_iter().find(|v| v.as_str() == s).ok_or_else(|| {
            format!(
                "unknown log kind {s:?} (progress, decision, deviation, incident, discovery, blocker)"
            )
        })
    }
}

/// One verification of a work item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub text: String,
    #[serde(default)]
    pub done: bool,
    /// How it was verified, or what is still missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One unit of work: a story, a task or a step, by its depth.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    /// Chosen by whoever adds it (`5747`, `T1`, `api.2`); never changes.
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub title: String,
    pub status: ItemStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate_hours: Option<f64>,
    /// Layers or areas, such as `api`, `db`, `frontend`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    /// Where the work happens: `<repo>:<path>` or a path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// What to do, in Markdown.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<Check>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestionStatus {
    Open,
    Answered,
}

/// A question to settle, usually with the operator.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Question {
    /// `Q1`, `Q2`… assigned in order.
    pub id: String,
    pub text: String,
    /// What to do meanwhile, so the work is not blocked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    pub status: QuestionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

/// A reference: a ticket, pull request, document or report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A free page of the room docs (expected results, setup notes, a
/// design), in Markdown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub id: String,
    pub title: String,
    pub body: String,
}

/// One entry of the log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogEntry {
    /// UTC timestamp (RFC 3339).
    pub at: String,
    /// `operator`, or `agent:<tool>`.
    pub by: String,
    pub kind: LogKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
}

/// The `plan.json` document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub version: u32,
    pub room_id: u64,
    /// What the room's work is for, in Markdown.
    #[serde(default)]
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_hours: Option<f64>,
    #[serde(default)]
    pub assumptions: Vec<String>,
    #[serde(default)]
    pub scope_in: Vec<String>,
    #[serde(default)]
    pub scope_out: Vec<String>,
    /// What comes next, in order: where the next session starts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub next_steps: Vec<String>,
    #[serde(default)]
    pub sources: Vec<Source>,
    #[serde(default)]
    pub questions: Vec<Question>,
    /// Work items, in the order they were added; children follow their
    /// parent when shown.
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default)]
    pub sections: Vec<Section>,
    /// Oldest first; never rewritten.
    #[serde(default)]
    pub log: Vec<LogEntry>,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
}

/// One change to a plan. Commands send several in one save.
#[derive(Debug, Clone, PartialEq)]
pub enum PlanOp {
    /// Unset fields are kept; lists given are replaced.
    Overview {
        summary: Option<String>,
        budget_hours: Option<Option<f64>>,
        assumptions: Option<Vec<String>>,
        scope_in: Option<Vec<String>>,
        scope_out: Option<Vec<String>>,
    },
    /// Replaces the next steps; an empty list clears them.
    NextSteps(Vec<String>),
    AddItem(Item),
    /// Unset fields are kept; lists given are replaced. A status change
    /// is logged, with `note` as its text.
    UpdateItem {
        id: String,
        title: Option<String>,
        status: Option<ItemStatus>,
        estimate_hours: Option<Option<f64>>,
        labels: Option<Vec<String>>,
        files: Option<Vec<String>>,
        body: Option<String>,
        note: Option<String>,
    },
    AddCheck {
        item: String,
        text: String,
    },
    /// `index` counts from 1.
    SetCheck {
        item: String,
        index: usize,
        done: bool,
        note: Option<String>,
    },
    AddQuestion {
        text: String,
        proposal: Option<String>,
        item: Option<String>,
    },
    Answer {
        id: String,
        answer: String,
    },
    AddSource(Source),
    /// Adds the section, or replaces the one with the same ID.
    SetSection(Section),
    Log {
        kind: LogKind,
        item: Option<String>,
        title: String,
        body: String,
    },
}

/// What an applied operation produced, for the command's message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    Done,
    /// The new question's ID.
    Question(String),
}

/// Progress counted over leaf items (items without children); dropped
/// items are left out.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Progress {
    pub total: usize,
    pub done: usize,
    pub doing: usize,
    pub blocked: usize,
    pub estimate_hours: f64,
    pub done_hours: f64,
}

fn check_id(field: &str, id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= 32
        && id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if ok {
        Ok(())
    } else {
        Err(format!(
            "{field} {id:?} must be 1-32 letters, digits, '.', '-' or '_', starting with a letter or digit"
        ))
    }
}

fn check_line(field: &str, text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    check_single_line(field, text, MAX_LINE_CHARS)
}

fn check_list(field: &str, list: &[String]) -> Result<(), String> {
    if list.len() > MAX_LIST {
        return Err(format!("{field} must have at most {MAX_LIST} entries"));
    }
    for entry in list {
        if entry.trim().is_empty() {
            return Err(format!("{field} must not contain empty entries"));
        }
        check_multiline(field, entry, MAX_LINE_CHARS * 4)?;
    }
    Ok(())
}

fn check_hours(field: &str, hours: Option<f64>) -> Result<(), String> {
    match hours {
        Some(h) if !(h.is_finite() && (0.0..=100_000.0).contains(&h)) => {
            Err(format!("{field} must be between 0 and 100000 hours"))
        }
        _ => Ok(()),
    }
}

/// Only web and mail links: anything else could run in the reader's browser.
pub fn safe_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
}

fn clean(s: &str) -> String {
    s.replace("\r\n", "\n").trim().to_owned()
}

fn clean_opt(s: Option<String>) -> Option<String> {
    s.map(|s| clean(&s)).filter(|s| !s.is_empty())
}

fn clean_list(list: Vec<String>) -> Vec<String> {
    list.iter()
        .map(|s| clean(s))
        .filter(|s| !s.is_empty())
        .collect()
}

fn fmt_hours(h: f64) -> String {
    let s = format!("{h:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    format!("{s} h")
}

impl Plan {
    /// An empty plan for `room`.
    pub fn empty(room: RoomId, now: String) -> Self {
        Self {
            version: PLAN_VERSION,
            room_id: room.get(),
            summary: String::new(),
            budget_hours: None,
            assumptions: Vec::new(),
            scope_in: Vec::new(),
            scope_out: Vec::new(),
            next_steps: Vec::new(),
            sources: Vec::new(),
            questions: Vec::new(),
            items: Vec::new(),
            sections: Vec::new(),
            log: Vec::new(),
            updated_at: now,
            updated_by: None,
        }
    }

    pub fn parse(text: &str, room: RoomId) -> Result<Self, String> {
        let plan: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if plan.version != PLAN_VERSION {
            return Err(format!(
                "unsupported plan version {} (expected {PLAN_VERSION})",
                plan.version
            ));
        }
        plan.validate(room)?;
        Ok(plan)
    }

    pub fn to_json(&self) -> Vec<u8> {
        let mut out = serde_json::to_vec_pretty(self).expect("plan serializes");
        out.push(b'\n');
        out
    }

    /// True when nothing was written yet.
    pub fn is_blank(&self) -> bool {
        self.summary.is_empty()
            && self.items.is_empty()
            && self.log.is_empty()
            && self.sections.is_empty()
            && self.questions.is_empty()
            && self.scope_in.is_empty()
            && self.scope_out.is_empty()
            && self.next_steps.is_empty()
    }

    pub fn item(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    fn item_mut(&mut self, id: &str) -> Result<&mut Item, String> {
        self.items
            .iter_mut()
            .find(|i| i.id == id)
            .ok_or_else(|| format!("no item {id:?} in this plan"))
    }

    /// Children of `parent` (top-level items for `None`), in order.
    pub fn children<'a>(&'a self, parent: Option<&'a str>) -> impl Iterator<Item = &'a Item> + 'a {
        self.items
            .iter()
            .filter(move |i| i.parent.as_deref() == parent)
    }

    /// Depth of `id`: 1 for a top-level item.
    pub fn depth(&self, id: &str) -> usize {
        let mut depth = 0;
        let mut cur = Some(id);
        while let Some(id) = cur {
            depth += 1;
            if depth > MAX_DEPTH + 1 {
                break;
            }
            cur = self.item(id).and_then(|i| i.parent.as_deref());
        }
        depth
    }

    /// Progress of `root`'s leaves, or of the whole plan for `None`.
    pub fn progress(&self, root: Option<&str>) -> Progress {
        let mut p = Progress::default();
        let mut stack: Vec<&Item> = match root {
            Some(id) => self.item(id).into_iter().collect(),
            None => self.children(None).collect(),
        };
        while let Some(item) = stack.pop() {
            if item.status == ItemStatus::Dropped {
                continue;
            }
            let kids: Vec<&Item> = self.children(Some(&item.id)).collect();
            if kids.is_empty() {
                p.total += 1;
                let hours = item.estimate_hours.unwrap_or(0.0);
                p.estimate_hours += hours;
                match item.status {
                    ItemStatus::Done => {
                        p.done += 1;
                        p.done_hours += hours;
                    }
                    ItemStatus::Doing => p.doing += 1,
                    ItemStatus::Blocked => p.blocked += 1,
                    _ => {}
                }
            } else {
                stack.extend(kids);
            }
        }
        p
    }

    /// The status shown for `item`: its own, except that an item with
    /// children follows them (done when every counted leaf is done, in
    /// progress once any has started) unless it is blocked or dropped.
    pub fn shown_status(&self, item: &Item) -> ItemStatus {
        if matches!(item.status, ItemStatus::Blocked | ItemStatus::Dropped)
            || self.children(Some(&item.id)).next().is_none()
        {
            return item.status;
        }
        let p = self.progress(Some(&item.id));
        if p.total > 0 && p.done == p.total {
            ItemStatus::Done
        } else if p.done > 0 || p.doing > 0 || p.blocked > 0 {
            ItemStatus::Doing
        } else {
            item.status
        }
    }

    /// Log entries about `id`.
    pub fn log_of<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a LogEntry> + 'a {
        self.log
            .iter()
            .filter(move |e| e.item.as_deref() == Some(id))
    }

    pub fn validate(&self, room: RoomId) -> Result<(), String> {
        if self.room_id != room.get() {
            return Err(format!(
                "room_id is {} but the file belongs to room {room}",
                self.room_id
            ));
        }
        check_multiline("summary", &self.summary, MAX_BODY_CHARS)?;
        check_hours("budget", self.budget_hours)?;
        check_list("assumptions", &self.assumptions)?;
        check_list("scope (in)", &self.scope_in)?;
        check_list("scope (out)", &self.scope_out)?;
        check_list("next steps", &self.next_steps)?;
        if self.items.len() > MAX_ITEMS {
            return Err(format!("a plan has at most {MAX_ITEMS} items"));
        }
        if self.questions.len() > MAX_ENTRIES
            || self.sources.len() > MAX_ENTRIES
            || self.sections.len() > MAX_ENTRIES
        {
            return Err(format!(
                "a plan has at most {MAX_ENTRIES} questions, sources and sections each"
            ));
        }
        if self.log.len() > MAX_LOG {
            return Err(format!("the log has at most {MAX_LOG} entries"));
        }
        let mut seen = std::collections::HashSet::new();
        for item in &self.items {
            check_id("item ID", &item.id)?;
            if !seen.insert(item.id.as_str()) {
                return Err(format!("item {:?} appears twice", item.id));
            }
            if let Some(parent) = &item.parent
                && !seen.contains(parent.as_str())
            {
                return Err(format!(
                    "item {:?}: parent {parent:?} must be an earlier item",
                    item.id
                ));
            }
            if self.depth(&item.id) > MAX_DEPTH {
                return Err(format!(
                    "item {:?} is nested deeper than {MAX_DEPTH} levels",
                    item.id
                ));
            }
            check_line("item title", &item.title)?;
            check_hours("estimate", item.estimate_hours)?;
            check_list("labels", &item.labels)?;
            for label in &item.labels {
                check_single_line("label", label, 40)?;
            }
            check_list("files", &item.files)?;
            check_multiline("item body", &item.body, MAX_BODY_CHARS)?;
            if item.checks.len() > MAX_LIST {
                return Err(format!("an item has at most {MAX_LIST} checks"));
            }
            for check in &item.checks {
                check_line("check", &check.text)?;
                if let Some(note) = &check.note {
                    check_multiline("check note", note, MAX_LINE_CHARS * 4)?;
                }
            }
        }
        for (n, q) in self.questions.iter().enumerate() {
            if q.id != format!("Q{}", n + 1) {
                return Err(format!("question {} must have the ID Q{}", q.id, n + 1));
            }
            check_multiline("question", &q.text, MAX_LINE_CHARS * 4)?;
            for text in [&q.proposal, &q.answer].into_iter().flatten() {
                check_multiline("question", text, MAX_BODY_CHARS)?;
            }
            if let Some(item) = &q.item
                && self.item(item).is_none()
            {
                return Err(format!("question {} refers to unknown item {item:?}", q.id));
            }
        }
        for s in &self.sources {
            check_line("source title", &s.title)?;
            if let Some(url) = &s.url {
                check_single_line("source URL", url, 2_000)?;
                if !safe_url(url) {
                    return Err(format!("source URL {url:?} must be http(s) or mailto"));
                }
            }
            if let Some(note) = &s.note {
                check_multiline("source note", note, MAX_LINE_CHARS * 4)?;
            }
        }
        let mut section_ids = std::collections::HashSet::new();
        for s in &self.sections {
            check_id("section ID", &s.id)?;
            if !section_ids.insert(s.id.as_str()) {
                return Err(format!("section {:?} appears twice", s.id));
            }
            check_line("section title", &s.title)?;
            check_multiline("section body", &s.body, MAX_BODY_CHARS)?;
        }
        for e in &self.log {
            check_line("log title", &e.title)?;
            check_multiline("log body", &e.body, MAX_BODY_CHARS)?;
            check_single_line("log author", &e.by, 64)?;
        }
        Ok(())
    }

    /// Applies `op` in memory; the caller validates and saves.
    pub fn apply(&mut self, op: PlanOp, at: &str, by: &str) -> Result<Applied, String> {
        let log =
            |plan: &mut Self, kind: LogKind, item: Option<String>, title: String, body: String| {
                plan.log.push(LogEntry {
                    at: at.to_owned(),
                    by: by.to_owned(),
                    kind,
                    item,
                    title,
                    body,
                });
            };
        match op {
            PlanOp::Overview {
                summary,
                budget_hours,
                assumptions,
                scope_in,
                scope_out,
            } => {
                if let Some(s) = summary {
                    self.summary = clean(&s);
                }
                if let Some(b) = budget_hours {
                    self.budget_hours = b;
                }
                if let Some(l) = assumptions {
                    self.assumptions = clean_list(l);
                }
                if let Some(l) = scope_in {
                    self.scope_in = clean_list(l);
                }
                if let Some(l) = scope_out {
                    self.scope_out = clean_list(l);
                }
            }
            PlanOp::NextSteps(steps) => {
                self.next_steps = clean_list(steps);
            }
            PlanOp::AddItem(mut item) => {
                check_id("item ID", &item.id)?;
                if self.item(&item.id).is_some() {
                    return Err(format!("item {:?} already exists", item.id));
                }
                if let Some(parent) = &item.parent
                    && self.item(parent).is_none()
                {
                    return Err(format!("no parent item {parent:?} in this plan"));
                }
                item.title = clean(&item.title);
                item.body = clean(&item.body);
                item.labels = clean_list(item.labels);
                item.files = clean_list(item.files);
                self.items.push(item);
            }
            PlanOp::UpdateItem {
                id,
                title,
                status,
                estimate_hours,
                labels,
                files,
                body,
                note,
            } => {
                let item = self.item_mut(&id)?;
                if let Some(t) = title {
                    item.title = clean(&t);
                }
                if let Some(e) = estimate_hours {
                    item.estimate_hours = e;
                }
                if let Some(l) = labels {
                    item.labels = clean_list(l);
                }
                if let Some(f) = files {
                    item.files = clean_list(f);
                }
                if let Some(b) = body {
                    item.body = clean(&b);
                }
                let note = clean_opt(note);
                match status {
                    Some(s) if s != item.status => {
                        let title = format!("{} → {}", item.status.as_str(), s.as_str());
                        item.status = s;
                        log(
                            self,
                            LogKind::Progress,
                            Some(id),
                            title,
                            note.unwrap_or_default(),
                        );
                    }
                    _ => {
                        if let Some(note) = note {
                            log(self, LogKind::Progress, Some(id), "Note".into(), note);
                        }
                    }
                }
            }
            PlanOp::AddCheck { item, text } => {
                self.item_mut(&item)?.checks.push(Check {
                    text: clean(&text),
                    done: false,
                    note: None,
                });
            }
            PlanOp::SetCheck {
                item,
                index,
                done,
                note,
            } => {
                let it = self.item_mut(&item)?;
                let count = it.checks.len();
                let check = index
                    .checked_sub(1)
                    .and_then(|i| it.checks.get_mut(i))
                    .ok_or_else(|| {
                        format!("item {item:?} has no check {index} (it has {count})")
                    })?;
                check.done = done;
                if let Some(n) = clean_opt(note) {
                    check.note = Some(n);
                }
            }
            PlanOp::AddQuestion {
                text,
                proposal,
                item,
            } => {
                if let Some(i) = &item
                    && self.item(i).is_none()
                {
                    return Err(format!("no item {i:?} in this plan"));
                }
                let id = format!("Q{}", self.questions.len() + 1);
                self.questions.push(Question {
                    id: id.clone(),
                    text: clean(&text),
                    proposal: clean_opt(proposal),
                    item,
                    status: QuestionStatus::Open,
                    answer: None,
                });
                return Ok(Applied::Question(id));
            }
            PlanOp::Answer { id, answer } => {
                let q = self
                    .questions
                    .iter_mut()
                    .find(|q| q.id.eq_ignore_ascii_case(&id))
                    .ok_or_else(|| format!("no question {id} in this plan"))?;
                q.status = QuestionStatus::Answered;
                q.answer = clean_opt(Some(answer));
                let (qid, item, answer) = (q.id.clone(), q.item.clone(), q.answer.clone());
                log(
                    self,
                    LogKind::Decision,
                    item,
                    format!("{qid} answered"),
                    answer.unwrap_or_default(),
                );
            }
            PlanOp::AddSource(source) => self.sources.push(Source {
                title: clean(&source.title),
                url: clean_opt(source.url),
                note: clean_opt(source.note),
            }),
            PlanOp::SetSection(section) => {
                let section = Section {
                    id: section.id,
                    title: clean(&section.title),
                    body: clean(&section.body),
                };
                match self.sections.iter_mut().find(|s| s.id == section.id) {
                    Some(s) => *s = section,
                    None => self.sections.push(section),
                }
            }
            PlanOp::Log {
                kind,
                item,
                title,
                body,
            } => {
                if let Some(i) = &item
                    && self.item(i).is_none()
                {
                    return Err(format!("no item {i:?} in this plan"));
                }
                log(self, kind, item, clean(&title), clean(&body));
            }
        }
        Ok(Applied::Done)
    }

    /// The plan as text for agents (`atreon plan show`).
    pub fn to_text(&self, all: bool) -> String {
        let mut out = String::new();
        let p = self.progress(None);
        let _ = writeln!(
            out,
            "Plan of room {} (updated {}{})",
            self.room_id,
            self.updated_at,
            self.updated_by
                .as_deref()
                .map(|b| format!(" by {b}"))
                .unwrap_or_default()
        );
        let _ = write!(out, "Progress: {} of {} items done", p.done, p.total);
        if p.estimate_hours > 0.0 {
            let _ = write!(
                out,
                ", {} of {} estimated",
                fmt_hours(p.done_hours),
                fmt_hours(p.estimate_hours)
            );
        }
        if let Some(b) = self.budget_hours {
            let _ = write!(out, ", budget {}", fmt_hours(b));
        }
        out.push('\n');
        let section = |out: &mut String, title: &str| {
            let _ = write!(out, "\n## {title}\n");
        };
        if !self.summary.is_empty() {
            section(&mut out, "Summary");
            let _ = writeln!(out, "{}", self.summary);
        }
        for (title, list) in [
            ("Assumptions", &self.assumptions),
            ("In scope", &self.scope_in),
            ("Out of scope", &self.scope_out),
        ] {
            if !list.is_empty() {
                section(&mut out, title);
                for entry in list {
                    let _ = writeln!(out, "- {entry}");
                }
            }
        }
        if !self.next_steps.is_empty() {
            section(&mut out, "Next steps");
            for (n, step) in self.next_steps.iter().enumerate() {
                let _ = writeln!(out, "{}. {step}", n + 1);
            }
        }
        let open: Vec<&Question> = self
            .questions
            .iter()
            .filter(|q| q.status == QuestionStatus::Open)
            .collect();
        if !open.is_empty() {
            section(&mut out, "Open questions");
            for q in open {
                let _ = writeln!(out, "{}: {}", q.id, q.text);
                if let Some(p) = &q.proposal {
                    let _ = writeln!(out, "    proposal: {p}");
                }
            }
        }
        if !self.items.is_empty() {
            section(
                &mut out,
                "Work ([ ] todo, [~] doing, [!] blocked, [x] done, [-] dropped)",
            );
            self.write_items(&mut out, None, 0);
        }
        if !self.sections.is_empty() {
            section(&mut out, "Sections");
            for s in &self.sections {
                let _ = writeln!(
                    out,
                    "- {} ({}): {} characters",
                    s.title,
                    s.id,
                    s.body.chars().count()
                );
            }
            if all {
                for s in &self.sections {
                    let _ = write!(out, "\n### {} ({})\n{}\n", s.title, s.id, s.body);
                }
            }
        }
        if !self.sources.is_empty() {
            section(&mut out, "Sources");
            for s in &self.sources {
                let _ = write!(out, "- {}", s.title);
                if let Some(u) = &s.url {
                    let _ = write!(out, " <{u}>");
                }
                if let Some(n) = &s.note {
                    let _ = write!(out, ": {n}");
                }
                out.push('\n');
            }
        }
        if !self.log.is_empty() {
            let skip = if all {
                0
            } else {
                self.log.len().saturating_sub(SHOWN_LOG)
            };
            section(
                &mut out,
                &if skip > 0 {
                    format!(
                        "Log (latest {SHOWN_LOG} of {}; --all for every entry)",
                        self.log.len()
                    )
                } else {
                    "Log".into()
                },
            );
            for e in &self.log[skip..] {
                let _ = write!(out, "{} {} [{}]", e.at, e.by, e.kind.as_str());
                if let Some(i) = &e.item {
                    let _ = write!(out, " ({i})");
                }
                let _ = writeln!(out, " {}", e.title);
                for line in e.body.lines() {
                    let _ = writeln!(out, "    {line}");
                }
            }
        }
        if self.is_blank() {
            out.push_str("\nThe plan is empty.\n");
        }
        out
    }

    fn write_items(&self, out: &mut String, parent: Option<&str>, depth: usize) {
        for item in self.children(parent) {
            let pad = "  ".repeat(depth);
            let _ = write!(
                out,
                "{pad}{} {} {}",
                self.shown_status(item).mark(),
                item.id,
                item.title
            );
            if let Some(h) = item.estimate_hours {
                let _ = write!(out, " ({})", fmt_hours(h));
            }
            if !item.labels.is_empty() {
                let _ = write!(out, " [{}]", item.labels.join(", "));
            }
            out.push('\n');
            for f in &item.files {
                let _ = writeln!(out, "{pad}    file: {f}");
            }
            for line in item.body.lines() {
                let _ = writeln!(out, "{pad}    {line}");
            }
            for (n, c) in item.checks.iter().enumerate() {
                let _ = write!(
                    out,
                    "{pad}    check {}: [{}] {}",
                    n + 1,
                    if c.done { "x" } else { " " },
                    c.text
                );
                if let Some(note) = &c.note {
                    let _ = write!(out, " ({note})");
                }
                out.push('\n');
            }
            self.write_items(out, Some(&item.id), depth + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room() -> RoomId {
        RoomId::new(7).unwrap()
    }

    fn item(id: &str, parent: Option<&str>, hours: f64) -> Item {
        Item {
            id: id.into(),
            parent: parent.map(Into::into),
            title: format!("Item {id}"),
            status: ItemStatus::Todo,
            estimate_hours: Some(hours),
            labels: vec!["api".into()],
            files: vec!["backend:src/lib.rs".into()],
            body: "Do it.".into(),
            checks: Vec::new(),
        }
    }

    fn apply(plan: &mut Plan, op: PlanOp) -> Result<Applied, String> {
        let r = plan.apply(op, "2026-12-08T10:00:00Z", "agent:claude")?;
        plan.validate(room())?;
        Ok(r)
    }

    #[test]
    fn items_nest_and_progress_counts_leaves() {
        let mut plan = Plan::empty(room(), "t".into());
        apply(&mut plan, PlanOp::AddItem(item("S1", None, 0.0))).unwrap();
        apply(&mut plan, PlanOp::AddItem(item("T1", Some("S1"), 2.0))).unwrap();
        apply(&mut plan, PlanOp::AddItem(item("T2", Some("S1"), 3.0))).unwrap();
        apply(&mut plan, PlanOp::AddItem(item("P1", Some("T2"), 1.0))).unwrap();
        let err = apply(&mut plan, PlanOp::AddItem(item("X", Some("P1"), 1.0))).unwrap_err();
        assert!(err.contains("deeper"), "{err}");
        plan.items.pop();
        let err = apply(&mut plan, PlanOp::AddItem(item("T1", None, 1.0))).unwrap_err();
        assert!(err.contains("already exists"), "{err}");
        assert!(apply(&mut plan, PlanOp::AddItem(item("bad id", None, 1.0))).is_err());

        apply(
            &mut plan,
            PlanOp::UpdateItem {
                id: "T1".into(),
                title: None,
                status: Some(ItemStatus::Done),
                estimate_hours: None,
                labels: None,
                files: None,
                body: None,
                note: Some("Merged.".into()),
            },
        )
        .unwrap();
        let p = plan.progress(None);
        assert_eq!((p.total, p.done), (2, 1));
        assert_eq!((p.estimate_hours, p.done_hours), (3.0, 2.0));
        assert_eq!(plan.log.len(), 1);
        assert_eq!(plan.log[0].title, "todo → done");
        assert_eq!(plan.log[0].item.as_deref(), Some("T1"));
        assert_eq!(plan.log[0].body, "Merged.");
        // Parents follow their children unless blocked or dropped.
        assert_eq!(plan.shown_status(&plan.items[0]), ItemStatus::Doing);
        assert_eq!(plan.shown_status(&plan.items[1]), ItemStatus::Done);
        plan.items[0].status = ItemStatus::Blocked;
        assert_eq!(plan.shown_status(&plan.items[0]), ItemStatus::Blocked);
    }

    #[test]
    fn checks_questions_sections_and_log() {
        let mut plan = Plan::empty(room(), "t".into());
        apply(&mut plan, PlanOp::AddItem(item("T1", None, 1.0))).unwrap();
        apply(
            &mut plan,
            PlanOp::AddCheck {
                item: "T1".into(),
                text: "Migration applies".into(),
            },
        )
        .unwrap();
        apply(
            &mut plan,
            PlanOp::SetCheck {
                item: "T1".into(),
                index: 1,
                done: true,
                note: Some("Applied locally".into()),
            },
        )
        .unwrap();
        assert!(plan.items[0].checks[0].done);
        assert!(
            apply(
                &mut plan,
                PlanOp::SetCheck {
                    item: "T1".into(),
                    index: 2,
                    done: true,
                    note: None
                }
            )
            .is_err()
        );
        let q = apply(
            &mut plan,
            PlanOp::AddQuestion {
                text: "Inclusive months?".into(),
                proposal: Some("Yes".into()),
                item: Some("T1".into()),
            },
        )
        .unwrap();
        assert_eq!(q, Applied::Question("Q1".into()));
        apply(
            &mut plan,
            PlanOp::Answer {
                id: "q1".into(),
                answer: "Yes, everywhere.".into(),
            },
        )
        .unwrap();
        assert_eq!(plan.questions[0].status, QuestionStatus::Answered);
        assert_eq!(plan.log.last().unwrap().kind, LogKind::Decision);

        for body in ["one", "two"] {
            apply(
                &mut plan,
                PlanOp::SetSection(Section {
                    id: "expected".into(),
                    title: "Expected results".into(),
                    body: body.into(),
                }),
            )
            .unwrap();
        }
        assert_eq!(plan.sections.len(), 1);
        assert_eq!(plan.sections[0].body, "two");

        let bad = apply(
            &mut plan,
            PlanOp::AddSource(Source {
                title: "x".into(),
                url: Some("javascript:alert(1)".into()),
                note: None,
            }),
        );
        assert!(bad.is_err());

        plan.sources.clear();

        let text = plan.to_text(false);
        assert!(text.contains("[ ] T1 Item T1 (1 h) [api]"), "{text}");
        assert!(
            text.contains("check 1: [x] Migration applies (Applied locally)"),
            "{text}"
        );
        let parsed = Plan::parse(std::str::from_utf8(&plan.to_json()).unwrap(), room());
        assert_eq!(parsed.unwrap(), plan);
    }

    #[test]
    fn parse_rejects_other_rooms_and_versions() {
        let plan = Plan::empty(room(), "t".into());
        let json = String::from_utf8(plan.to_json()).unwrap();
        assert!(Plan::parse(&json, room()).is_ok());
        assert!(Plan::parse(&json, RoomId::new(8).unwrap()).is_err());
        let v2 = json.replace("\"version\": 1", "\"version\": 2");
        assert!(Plan::parse(&v2, room()).unwrap_err().contains("version"));
    }
}
