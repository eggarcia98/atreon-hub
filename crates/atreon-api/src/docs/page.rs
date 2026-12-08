//! HTML of the room docs site: one shell (masthead, room rail, page,
//! "on this page" contents) and the index and room pages. No scripts.

use std::fmt::Write as _;

use atreon_core::RoomState;
use atreon_findings::{
    Finding, FindingStatus, Handoff, Item, ItemStatus, LogEntry, LogKind, Plan, Progress,
    QuestionStatus,
};
use atreon_store::RoomRecord;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::markdown;

/// HTML-escapes text for element content and quoted attributes.
pub(crate) fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// A room as the rail and the index show it.
pub(crate) struct RoomSummary {
    pub record: RoomRecord,
    /// The plan, or why it could not be read.
    pub plan: Result<Plan, String>,
}

impl RoomSummary {
    fn progress(&self) -> Progress {
        self.plan
            .as_ref()
            .map(|p| p.progress(None))
            .unwrap_or_default()
    }

    fn href(&self) -> String {
        format!("/rooms/{}", esc(&self.record.dir))
    }
}

/// Everything a room page shows besides the rail.
pub(crate) struct RoomDetail {
    pub handoff: Option<Handoff>,
    pub findings: Vec<Finding>,
}

fn pct(p: &Progress) -> Option<u32> {
    (p.total > 0).then(|| ((p.done as f64 / p.total as f64) * 100.0).round() as u32)
}

/// A room's progress in the rail: a short track and the percentage while
/// work remains, a check once everything is done, nothing without a plan.
fn rail_progress(p: &Progress) -> String {
    match pct(p) {
        None => String::new(),
        Some(100) => "<span class=\"rp done\"><svg viewBox=\"0 0 16 16\" aria-hidden=\"true\"><path d=\"m3.5 8.5 3 3 6-7\"/></svg><span class=\"sr\">Complete</span></span>".into(),
        Some(n) => format!(
            "<span class=\"rp\"><span class=\"mini\" aria-hidden=\"true\"><i class=\"w{n}\"></i></span>{n}%</span>"
        ),
    }
}

fn hours(h: f64) -> String {
    let s = format!("{h:.2}");
    format!("{} h", s.trim_end_matches('0').trim_end_matches('.'))
}

/// "3 h ago", with the exact time for the tooltip.
fn when(at: &str, now: OffsetDateTime) -> String {
    let Ok(t) = OffsetDateTime::parse(at, &Rfc3339) else {
        return esc(at);
    };
    let secs = (now - t).whole_seconds().max(0);
    let rel = match secs {
        0..60 => "just now".to_owned(),
        60..3_600 => format!("{} min ago", secs / 60),
        3_600..86_400 => format!("{} h ago", secs / 3_600),
        86_400..2_592_000 => format!("{} d ago", secs / 86_400),
        _ => t.date().to_string(),
    };
    format!(
        "<time datetime=\"{a}\" title=\"{a}\">{rel}</time>",
        a = esc(at)
    )
}

fn state_label(state: RoomState) -> &'static str {
    match state {
        RoomState::Provisioning => "Provisioning",
        RoomState::Ready => "Open",
        RoomState::Closed => "Closed",
        RoomState::Released => "Released",
        RoomState::ProvisionFailed => "Provision failed",
    }
}

fn status_label(s: ItemStatus) -> &'static str {
    match s {
        ItemStatus::Todo => "To do",
        ItemStatus::Doing => "In progress",
        ItemStatus::Blocked => "Blocked",
        ItemStatus::Done => "Done",
        ItemStatus::Dropped => "Dropped",
    }
}

/// A 16 px status glyph; the label next to it carries the meaning.
fn status_icon(s: ItemStatus) -> &'static str {
    match s {
        ItemStatus::Todo => {
            r#"<svg class="ico" viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="6"/></svg>"#
        }
        ItemStatus::Doing => {
            r#"<svg class="ico" viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="6"/><path class="fill" d="M8 2a6 6 0 0 1 0 12z"/></svg>"#
        }
        ItemStatus::Blocked => {
            r#"<svg class="ico" viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="6"/><path d="M5 8h6"/></svg>"#
        }
        ItemStatus::Done => {
            r#"<svg class="ico" viewBox="0 0 16 16" aria-hidden="true"><circle class="fill" cx="8" cy="8" r="6.5"/><path class="knock" d="m5.2 8.2 1.9 1.9 3.7-4"/></svg>"#
        }
        ItemStatus::Dropped => {
            r#"<svg class="ico" viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="6"/><path d="m4 12 8-8"/></svg>"#
        }
    }
}

fn status_pill(s: ItemStatus) -> String {
    format!(
        "<span class=\"status s-{}\">{}{}</span>",
        s.as_str(),
        status_icon(s),
        status_label(s)
    )
}

fn kind_label(k: LogKind) -> &'static str {
    match k {
        LogKind::Progress => "Progress",
        LogKind::Decision => "Decision",
        LogKind::Deviation => "Deviation",
        LogKind::Incident => "Incident",
        LogKind::Discovery => "Discovery",
        LogKind::Blocker => "Blocker",
    }
}

/// The bar under a title: done, in progress, blocked and to do, in that
/// order. Decorative: the sentence next to it says the same.
fn bar(p: &Progress) -> String {
    if p.total == 0 {
        return String::new();
    }
    let w = |n: usize| (n as f64 * 100.0 / p.total as f64).round() as u32;
    let todo = p.total - p.done - p.doing - p.blocked;
    format!(
        "<span class=\"bar\" aria-hidden=\"true\"><i class=\"b-done w{}\"></i><i class=\"b-doing w{}\"></i><i class=\"b-blocked w{}\"></i><i class=\"b-todo w{}\"></i></span>",
        w(p.done),
        w(p.doing),
        w(p.blocked),
        w(todo)
    )
}

fn progress_sentence(p: &Progress, budget: Option<f64>) -> String {
    let mut s = format!("{} of {} done", p.done, p.total);
    if p.doing > 0 {
        let _ = write!(s, " · {} in progress", p.doing);
    }
    if p.blocked > 0 {
        let _ = write!(s, " · {} blocked", p.blocked);
    }
    if p.estimate_hours > 0.0 {
        let _ = write!(
            s,
            " · {} of {} estimated",
            hours(p.done_hours),
            hours(p.estimate_hours)
        );
    }
    if let Some(b) = budget {
        let _ = write!(s, " · budget {}", hours(b));
    }
    s
}

const STYLE_LINKS: &str = r#"<link rel="preload" href="/assets/plex-sans-400.woff2" as="font" type="font/woff2" crossorigin><link rel="stylesheet" href="/assets/docs.css">"#;

/// What to ask a room's agent, and the command it runs. Agents learn the
/// commands from their session instructions and the managed skills.
const CHEAT_SHEET: &str = "<section class=\"cheat\" aria-labelledby=\"cheat-h\"><p class=\"toc-h\" id=\"cheat-h\">Ask an agent</p><dl>\
<div><dt>Plan</dt><dd>“Update the room plan”</dd><dd><code>atreon plan show</code></dd></div>\
<div><dt>Handoff</dt><dd>“Update the handoff before you stop”</dd><dd><code>atreon handoff show</code></dd></div>\
<div><dt>Findings</dt><dd>“Record this as a finding”</dd><dd><code>atreon finding add</code></dd></div>\
<div><dt>Azure DevOps</dt><dd>“Read work item 5745”</dd><dd><code>atreon azure</code></dd></div>\
</dl><p class=\"cheat-n\">Run inside the room. Every agent knows these.</p></section>";

/// The page shell. `toc` entries are (anchor, label, depth).
fn shell(
    instance: &str,
    title: &str,
    rooms: &[RoomSummary],
    current: Option<&str>,
    main: &str,
    toc: &[(String, String, u8)],
) -> String {
    let mut rail = String::new();
    let groups: [(&str, &[RoomState], bool); 3] = [
        (
            "Open",
            &[
                RoomState::Ready,
                RoomState::Provisioning,
                RoomState::ProvisionFailed,
            ],
            true,
        ),
        ("Closed", &[RoomState::Closed], true),
        ("Released", &[RoomState::Released], false),
    ];
    for (label, states, open) in groups {
        let members: Vec<&RoomSummary> = rooms
            .iter()
            .filter(|r| states.contains(&r.record.state))
            .collect();
        if members.is_empty() {
            continue;
        }
        let has_current = members
            .iter()
            .any(|r| Some(r.record.dir.as_str()) == current);
        let _ = write!(
            rail,
            "<details class=\"group\"{}><summary>{label} <span class=\"count\">{}</span></summary><ul>",
            if open || has_current { " open" } else { "" },
            members.len()
        );
        for r in members {
            let p = r.progress();
            let here = Some(r.record.dir.as_str()) == current;
            let _ = write!(
                rail,
                "<li><a href=\"{}\"{}><span class=\"rt\">{}</span>{}</a></li>",
                r.href(),
                if here { " aria-current=\"page\"" } else { "" },
                esc(&r.record.title),
                rail_progress(&p)
            );
        }
        rail.push_str("</ul></details>");
    }
    if rooms.is_empty() {
        rail.push_str("<p class=\"empty\">No rooms yet.</p>");
    }

    let mut toc_html =
        String::from("<aside class=\"toc\" aria-label=\"On this page and cheat sheet\">");
    if !toc.is_empty() {
        toc_html.push_str("<nav class=\"toc-nav\" aria-label=\"On this page\"><p class=\"toc-h\">On this page</p><ul>");
        for (anchor, label, depth) in toc {
            let _ = write!(
                toc_html,
                "<li class=\"d{depth}\"><a href=\"#{}\">{}</a></li>",
                esc(anchor),
                esc(label)
            );
        }
        toc_html.push_str("</ul></nav>");
    }
    toc_html.push_str(CHEAT_SHEET);
    toc_html.push_str("</aside>");

    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta name=\"robots\" content=\"noindex,nofollow\"><meta name=\"referrer\" content=\"no-referrer\"><title>{title} · Atreon Hub</title>{STYLE_LINKS}</head><body>\
<a class=\"skip\" href=\"#main\">Skip to content</a>\
<input type=\"checkbox\" id=\"nav\" class=\"navt\" aria-label=\"Show the room list\">\
<header class=\"mast\"><a class=\"brand\" href=\"/\"><svg viewBox=\"0 0 20 20\" aria-hidden=\"true\"><path d=\"M3 17V8l7-5 7 5v9\"/><path d=\"M7 17v-5h6v5\"/></svg>Atreon Hub</a><span class=\"inst\">{instance}</span><span class=\"mast-sp\"></span><label class=\"mast-menu\" for=\"nav\" aria-hidden=\"true\"><svg viewBox=\"0 0 16 16\"><path d=\"M2.5 4.5h11M2.5 8h11M2.5 11.5h11\"/></svg>Rooms</label><span class=\"mast-note\">Room docs</span></header>\
<div class=\"shell\"><nav class=\"rail\" aria-label=\"Rooms\"><a class=\"rail-all\" href=\"/\"{all_current}>All rooms</a>{rail}</nav>\
<main id=\"main\">{main}</main>{toc_html}</div></body></html>",
        title = esc(title),
        instance = esc(instance),
        all_current = if current.is_none() {
            " aria-current=\"page\""
        } else {
            ""
        },
    )
}

/// `/`: every room in one table.
pub(crate) fn index(instance: &str, rooms: &[RoomSummary], now: OffsetDateTime) -> String {
    let open = rooms
        .iter()
        .filter(|r| r.record.state == RoomState::Ready)
        .count();
    let mut main = format!(
        "<article class=\"doc\"><h1>Rooms</h1><p class=\"lede\">{} rooms, {open} open. Each room's page has its scope, work, open questions and log, kept by the room's agents and you through <code>atreon plan</code>.</p>",
        rooms.len()
    );
    if rooms.is_empty() {
        main.push_str(
            "<p>No rooms yet. Create one in Atreon Hub; its plan appears here.</p></article>",
        );
        return shell(instance, "Rooms", rooms, None, &main, &[]);
    }
    main.push_str("<div class=\"table stack\"><table class=\"rooms\"><thead><tr><th scope=\"col\">Room</th><th scope=\"col\">State</th><th scope=\"col\">Progress</th><th scope=\"col\">Open questions</th><th scope=\"col\">Plan updated</th></tr></thead><tbody>");
    for r in rooms {
        let p = r.progress();
        let (questions, updated) = match &r.plan {
            Ok(plan) => (
                plan.questions
                    .iter()
                    .filter(|q| q.status == QuestionStatus::Open)
                    .count()
                    .to_string(),
                if plan.updated_at.is_empty() {
                    "<span class=\"muted\">No plan yet</span>".to_owned()
                } else {
                    when(&plan.updated_at, now)
                },
            ),
            Err(_) => (
                "—".into(),
                "<span class=\"warn-t\">plan.json is invalid</span>".into(),
            ),
        };
        let _ = write!(
            main,
            "<tr><td><a href=\"{}\">{}</a><span class=\"sub\"><span class=\"mono\">#{}</span> · {}</span></td><td data-label=\"State\">{}</td><td class=\"prog\" data-label=\"Progress\"><span>{}<span>{}</span></span></td><td class=\"num\" data-label=\"Open questions\">{}</td><td data-label=\"Plan updated\">{}</td></tr>",
            r.href(),
            esc(&r.record.title),
            r.record.id,
            r.record.kind.as_str(),
            state_label(r.record.state),
            bar(&p),
            if p.total > 0 {
                format!("{} of {}", p.done, p.total)
            } else {
                "—".into()
            },
            questions,
            updated
        );
    }
    main.push_str("</tbody></table></div></article>");
    shell(instance, "Rooms", rooms, None, &main, &[])
}

struct Toc(Vec<(String, String, u8)>);

impl Toc {
    fn add(&mut self, anchor: &str, label: &str, depth: u8) {
        self.0.push((anchor.to_owned(), label.to_owned(), depth));
    }
}

fn item_anchor(id: &str) -> String {
    format!("i-{id}")
}

/// A status change the plan logged itself, as `old → new`.
fn transition(title: &str) -> Option<(ItemStatus, ItemStatus)> {
    let (from, to) = title.split_once(" → ")?;
    Some((ItemStatus::parse(from).ok()?, ItemStatus::parse(to).ok()?))
}

/// Log entries, newest first. Each leads with what happened: a status
/// change shows the item and its new status; anything else shows its
/// title, with the item it is about underneath. The kind, time and
/// author follow in the meta line.
fn log_entries(
    out: &mut String,
    plan: &Plan,
    entries: &[&LogEntry],
    now: OffsetDateTime,
    show_item: bool,
) {
    out.push_str("<ol class=\"log\">");
    for e in entries {
        let item = e.item.as_deref().and_then(|id| plan.item(id));
        let item_link = |i: &Item| {
            format!(
                "<a class=\"lref\" href=\"#{}\"><span class=\"mono\">{}</span> {}</a>",
                esc(&item_anchor(&i.id)),
                esc(&i.id),
                esc(&i.title)
            )
        };
        let (head, from) = match (transition(&e.title), item) {
            (Some((from, to)), Some(i)) if show_item => {
                (format!("{} {}", status_pill(to), item_link(i)), Some(from))
            }
            (Some((from, to)), _) => (status_pill(to), Some(from)),
            (None, Some(i)) if show_item => (
                format!(
                    "<span class=\"lt\">{}</span><span class=\"labout\">{}</span>",
                    esc(&e.title),
                    item_link(i)
                ),
                None,
            ),
            (None, _) => (format!("<span class=\"lt\">{}</span>", esc(&e.title)), None),
        };
        let _ = write!(
            out,
            "<li class=\"k-{}\"><div class=\"lh\">{head}</div><div class=\"lm\">{} · {} · {}</div>",
            e.kind.as_str(),
            match from {
                Some(f) => format!("Was {}", status_label(f).to_lowercase()),
                None => kind_label(e.kind).to_owned(),
            },
            when(&e.at, now),
            esc(&e.by),
        );
        if !e.body.is_empty() {
            let _ = write!(out, "<div class=\"md\">{}</div>", markdown::render(&e.body));
        }
        out.push_str("</li>");
    }
    out.push_str("</ol>");
}

fn item_html(
    out: &mut String,
    toc: &mut Toc,
    plan: &Plan,
    item: &Item,
    depth: u8,
    now: OffsetDateTime,
) {
    let anchor = item_anchor(&item.id);
    let level = (depth + 1).min(4);
    if depth <= 2 {
        toc.add(&anchor, &item.title, depth);
    }
    let kids: Vec<&Item> = plan.children(Some(&item.id)).collect();
    let _ = write!(
        out,
        "<section class=\"item depth{depth}{}\" id=\"{}\" aria-labelledby=\"{anchor}-h\"><div class=\"ih\"><span class=\"iid mono\">{}</span><h{level} id=\"{anchor}-h\">{}</h{level}><div class=\"im\">{}{}{}</div></div>",
        if item.status == ItemStatus::Dropped {
            " dropped"
        } else {
            ""
        },
        esc(&anchor),
        esc(&item.id),
        esc(&item.title),
        status_pill(plan.shown_status(item)),
        item.estimate_hours
            .map(|h| format!("<span class=\"hrs mono\">{}</span>", hours(h)))
            .unwrap_or_default(),
        item.labels
            .iter()
            .map(|l| format!("<span class=\"label\">{}</span>", esc(l)))
            .collect::<String>()
    );
    if !kids.is_empty() {
        let p = plan.progress(Some(&item.id));
        let _ = write!(
            out,
            "<p class=\"iprog\">{}<span>{}</span></p>",
            bar(&p),
            esc(&progress_sentence(&p, None))
        );
    }
    let has_where = !item.files.is_empty();
    if has_where || !item.body.is_empty() {
        out.push_str("<div class=\"ib\">");
        if !item.body.is_empty() {
            let _ = write!(
                out,
                "<div class=\"md what\">{}</div>",
                markdown::render(&item.body)
            );
        }
        if has_where {
            out.push_str("<div class=\"where\"><p class=\"cap\">Where</p><ul>");
            for f in &item.files {
                let (repo, path) = f.split_once(':').unwrap_or(("", f));
                let _ = write!(
                    out,
                    "<li>{}<code>{}</code></li>",
                    if repo.is_empty() {
                        String::new()
                    } else {
                        format!("<span class=\"repo\">{}</span>", esc(repo))
                    },
                    esc(path)
                );
            }
            out.push_str("</ul></div>");
        }
        out.push_str("</div>");
    }
    if !item.checks.is_empty() {
        let done = item.checks.iter().filter(|c| c.done).count();
        let _ = write!(
            out,
            "<div class=\"checks\"><p class=\"cap\">Verify <span class=\"count\">{done} of {}</span></p><ul>",
            item.checks.len()
        );
        for c in &item.checks {
            let _ = write!(
                out,
                "<li class=\"{}\"><span class=\"box\" aria-hidden=\"true\"></span><span class=\"sr\">{}</span><span>{}{}</span></li>",
                if c.done { "on" } else { "off" },
                if c.done { "Done: " } else { "Not done: " },
                esc(&c.text),
                c.note
                    .as_deref()
                    .map(|n| format!("<em class=\"note\">{}</em>", esc(n)))
                    .unwrap_or_default()
            );
        }
        out.push_str("</ul></div>");
    }
    let entries: Vec<&LogEntry> = plan.log_of(&item.id).collect();
    if !entries.is_empty() {
        let latest: Vec<&LogEntry> = entries.iter().rev().copied().collect();
        let _ = write!(
            out,
            "<details class=\"ilog\"{}><summary>Log <span class=\"count\">{}</span></summary>",
            if depth >= 2 && entries.len() <= 6 {
                " open"
            } else {
                ""
            },
            entries.len()
        );
        log_entries(out, plan, &latest, now, false);
        out.push_str("</details>");
    }
    for kid in kids {
        item_html(out, toc, plan, kid, depth + 1, now);
    }
    out.push_str("</section>");
}

/// `/rooms/<dir>`: the room's docs.
pub(crate) fn room(
    instance: &str,
    rooms: &[RoomSummary],
    room: &RoomSummary,
    detail: &RoomDetail,
    now: OffsetDateTime,
) -> String {
    let r = &room.record;
    let mut toc = Toc(Vec::new());
    let mut m = String::new();
    let _ = write!(
        m,
        "<article class=\"doc\"><nav class=\"crumbs\" aria-label=\"Breadcrumb\"><a href=\"/\">Rooms</a><span aria-hidden=\"true\">/</span><span>{}</span></nav><h1>{}</h1><dl class=\"meta\"><div><dt>Room</dt><dd>#{}</dd></div><div><dt>Type</dt><dd>{}</dd></div><div><dt>State</dt><dd>{}</dd></div><div><dt>Folder</dt><dd>{}</dd></div>",
        esc(&r.title),
        esc(&r.title),
        r.id,
        r.kind.as_str(),
        state_label(r.state),
        esc(&r.dir)
    );
    let plan = match &room.plan {
        Ok(plan) => {
            if !plan.updated_at.is_empty() {
                let _ = write!(
                    m,
                    "<div><dt>Plan updated</dt><dd>{}{}</dd></div>",
                    when(&plan.updated_at, now),
                    plan.updated_by
                        .as_deref()
                        .map(|b| format!(" by {}", esc(b)))
                        .unwrap_or_default()
                );
            }
            m.push_str("</dl>");
            Some(plan)
        }
        Err(e) => {
            let _ = write!(
                m,
                "</dl><div class=\"callout bad\" role=\"note\"><p class=\"ct\">The plan cannot be shown</p><p><code>.atreon/plan.json</code> is invalid: {}. It was left as it is; fix it by hand. Agents cannot change it until then.</p></div>",
                esc(e)
            );
            None
        }
    };

    if let Some(plan) = plan {
        let p = plan.progress(None);
        if p.total > 0 {
            let _ = write!(
                m,
                "<p class=\"progress\">{}<span>{}</span></p>",
                bar(&p),
                esc(&progress_sentence(&p, plan.budget_hours))
            );
        }
        if plan.is_blank() {
            m.push_str("<div class=\"callout\" role=\"note\"><p class=\"ct\">No plan yet</p><p>Agents in this room write it with <code>atreon plan</code> as soon as the work has more than one step. You can ask one to: “write the plan for this room”.</p></div>");
        }
        if !plan.summary.is_empty() || !plan.assumptions.is_empty() {
            toc.add("overview", "Overview", 1);
            m.push_str("<section id=\"overview\"><h2>Overview</h2>");
            if !plan.summary.is_empty() {
                let _ = write!(
                    m,
                    "<div class=\"md\">{}</div>",
                    markdown::render(&plan.summary)
                );
            }
            if !plan.assumptions.is_empty() {
                m.push_str("<h3>Assumptions</h3><ul>");
                for a in &plan.assumptions {
                    let _ = write!(m, "<li>{}</li>", esc(a));
                }
                m.push_str("</ul>");
            }
            m.push_str("</section>");
        }
        if !plan.scope_in.is_empty() || !plan.scope_out.is_empty() {
            toc.add("scope", "Scope", 1);
            m.push_str("<section id=\"scope\"><h2>Scope</h2><div class=\"scope\">");
            for (cls, title, list) in [
                ("in", "In scope", &plan.scope_in),
                ("out", "Out of scope", &plan.scope_out),
            ] {
                let _ = write!(m, "<div class=\"{cls}\"><h3>{title}</h3>");
                if list.is_empty() {
                    m.push_str("<p class=\"muted\">Nothing listed.</p>");
                } else {
                    m.push_str("<ul>");
                    for e in list {
                        let _ = write!(m, "<li>{}</li>", esc(e));
                    }
                    m.push_str("</ul>");
                }
                m.push_str("</div>");
            }
            m.push_str("</div></section>");
        }
        if !plan.questions.is_empty() {
            let open: Vec<_> = plan
                .questions
                .iter()
                .filter(|q| q.status == QuestionStatus::Open)
                .collect();
            let answered: Vec<_> = plan
                .questions
                .iter()
                .filter(|q| q.status == QuestionStatus::Answered)
                .collect();
            toc.add("questions", "Questions", 1);
            let _ = write!(
                m,
                "<section id=\"questions\"><h2>Questions</h2><p class=\"muted\">{} open, {} answered.</p>",
                open.len(),
                answered.len()
            );
            let q_html = |m: &mut String, q: &atreon_findings::Question| {
                let _ = write!(
                    m,
                    "<li><span class=\"qid mono\">{}</span><div><p class=\"qt\">{}</p>",
                    esc(&q.id),
                    esc(&q.text)
                );
                if let Some(i) = &q.item {
                    let _ = write!(
                        m,
                        "<p class=\"qx\">About <a class=\"mono\" href=\"#{}\">{}</a></p>",
                        esc(&item_anchor(i)),
                        esc(i)
                    );
                }
                if let Some(p) = &q.proposal {
                    let _ = write!(
                        m,
                        "<p class=\"qx\"><strong>Meanwhile:</strong> {}</p>",
                        esc(p)
                    );
                }
                if let Some(a) = &q.answer {
                    let _ = write!(
                        m,
                        "<div class=\"qa md\"><strong>Answer:</strong> {}</div>",
                        markdown::render(a)
                    );
                }
                m.push_str("</div></li>");
            };
            if !open.is_empty() {
                m.push_str("<ol class=\"qs open\">");
                for q in open {
                    q_html(&mut m, q);
                }
                m.push_str("</ol>");
            }
            if !answered.is_empty() {
                let _ = write!(
                    m,
                    "<details class=\"answered\"><summary>Answered questions <span class=\"count\">{}</span></summary><ol class=\"qs\">",
                    answered.len()
                );
                for q in answered {
                    q_html(&mut m, q);
                }
                m.push_str("</ol></details>");
            }
            m.push_str("</section>");
        }
        let top: Vec<&Item> = plan.children(None).collect();
        if !top.is_empty() {
            toc.add("work", "Work", 1);
            m.push_str("<section id=\"work\"><h2>Work</h2>");
            for item in top {
                item_html(&mut m, &mut toc, plan, item, 2, now);
            }
            m.push_str("</section>");
        }
        for s in &plan.sections {
            let anchor = format!("s-{}", s.id);
            toc.add(&anchor, &s.title, 1);
            let _ = write!(
                m,
                "<section id=\"{}\"><h2>{}</h2><div class=\"md\">{}</div></section>",
                esc(&anchor),
                esc(&s.title),
                markdown::render(&s.body)
            );
        }
    }

    let open_findings: Vec<&Finding> = detail
        .findings
        .iter()
        .filter(|f| matches!(f.status, FindingStatus::Open | FindingStatus::Acknowledged))
        .collect();
    if !open_findings.is_empty() {
        toc.add("findings", "Findings", 1);
        m.push_str("<section id=\"findings\"><h2>Findings</h2><p class=\"muted\">Risks, bugs and improvements recorded in this room that are still open.</p><div class=\"table stack\"><table><thead><tr><th scope=\"col\">Finding</th><th scope=\"col\">Severity</th><th scope=\"col\">Type</th><th scope=\"col\">Repository</th></tr></thead><tbody>");
        for f in open_findings {
            let _ = write!(
                m,
                "<tr><td>{}{}</td><td data-label=\"Severity\"><span><span class=\"sev v-{}\">{}</span></span></td><td data-label=\"Type\">{}</td><td class=\"mono\" data-label=\"Repository\">{}</td></tr>",
                esc(&f.title),
                f.location
                    .as_deref()
                    .map(|l| format!("<span class=\"sub mono\">{}</span>", esc(l)))
                    .unwrap_or_default(),
                f.severity.as_str(),
                f.severity.as_str(),
                f.kind.as_str(),
                esc(f.repository.as_str())
            );
        }
        m.push_str("</tbody></table></div></section>");
    }

    if let Some(h) = &detail.handoff
        && (!h.goal.is_empty() || !h.next_steps.is_empty())
    {
        toc.add("handoff", "Handoff", 1);
        m.push_str("<section id=\"handoff\"><h2>Handoff</h2><p class=\"muted\">What the next agent session starts from.</p>");
        if !h.goal.is_empty() {
            let _ = write!(
                m,
                "<h3>Goal</h3><div class=\"md\">{}</div>",
                markdown::render(&h.goal)
            );
        }
        if !h.next_steps.is_empty() {
            m.push_str("<h3>Next steps</h3><ol>");
            for s in &h.next_steps {
                let _ = write!(m, "<li>{}</li>", esc(s));
            }
            m.push_str("</ol>");
        }
        m.push_str("</section>");
    }

    toc.add("repositories", "Repositories", 1);
    m.push_str("<section id=\"repositories\"><h2>Repositories</h2><div class=\"table stack\"><table><thead><tr><th scope=\"col\">Repository</th><th scope=\"col\">Branch</th><th scope=\"col\">Base</th><th scope=\"col\">Worktree</th></tr></thead><tbody>");
    for member in &r.members {
        let _ = write!(
            m,
            "<tr><td class=\"mono\">{}</td><td class=\"mono\" data-label=\"Branch\">{}</td><td class=\"mono\" data-label=\"Base\"><span>{} <span class=\"muted\">{}</span></span></td><td data-label=\"Worktree\">{}</td></tr>",
            esc(member.repo_id.as_str()),
            esc(&member.branch),
            esc(&member.base_ref),
            esc(member.base_commit.get(..8).unwrap_or(&member.base_commit)),
            esc(member.state.as_str())
        );
    }
    m.push_str("</tbody></table></div></section>");

    if let Some(plan) = plan {
        if !plan.sources.is_empty() {
            toc.add("sources", "Sources", 1);
            m.push_str("<section id=\"sources\"><h2>Sources</h2><ul class=\"sources\">");
            for s in &plan.sources {
                let title = match &s.url {
                    Some(u) if atreon_findings::safe_url(u) => {
                        format!(
                            "<a href=\"{}\" rel=\"noreferrer noopener\">{}</a>",
                            esc(u),
                            esc(&s.title)
                        )
                    }
                    _ => esc(&s.title),
                };
                let _ = write!(
                    m,
                    "<li>{title}{}</li>",
                    s.note
                        .as_deref()
                        .map(|n| format!("<span class=\"sub\">{}</span>", esc(n)))
                        .unwrap_or_default()
                );
            }
            m.push_str("</ul></section>");
        }
        if !plan.log.is_empty() {
            const SHOWN: usize = 60;
            toc.add("activity", "Activity", 1);
            let latest: Vec<&LogEntry> = plan.log.iter().rev().take(SHOWN).collect();
            let _ = write!(
                m,
                "<section id=\"activity\"><h2>Activity</h2><p class=\"muted\">{}</p>",
                if plan.log.len() > SHOWN {
                    format!(
                        "The latest {SHOWN} of {} entries, newest first. <code>atreon plan show --all</code> lists every one.",
                        plan.log.len()
                    )
                } else {
                    "Newest first.".into()
                }
            );
            log_entries(&mut m, plan, &latest, now, true);
            m.push_str("</section>");
        }
    }
    m.push_str("</article>");
    shell(instance, &r.title, rooms, Some(&r.dir), &m, &toc.0)
}

/// A plain page for errors and missing rooms.
pub(crate) fn message(instance: &str, rooms: &[RoomSummary], title: &str, text: &str) -> String {
    let main = format!(
        "<article class=\"doc\"><h1>{}</h1><p class=\"lede\">{}</p><p><a href=\"/\">All rooms</a></p></article>",
        esc(title),
        esc(text)
    );
    shell(instance, title, rooms, None, &main, &[])
}
