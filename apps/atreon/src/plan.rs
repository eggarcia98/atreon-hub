//! `atreon plan ...`: read and update the room's plan.
//!
//! Agents run these from inside a room worktree, as the managed
//! `atreon-plan` skill and the session instructions describe. Every
//! command becomes validated operations applied under the plan lock; the
//! room docs site renders the result. Agents never write `plan.json` or
//! HTML themselves.

use std::io::Read as _;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use atreon_core::RoomId;
use atreon_findings::{Applied, Item, ItemStatus, LogKind, PlanOp, Section, Source};
use clap::{Args, Subcommand};

use crate::finding::{locate, open, room_files, room_record};

/// Who an agent's save is recorded as: `agent:<tool>`, from the
/// `ATREON_TOOL` the hub sets when it launches the agent.
pub(crate) fn saved_by() -> String {
    let tool = std::env::var("ATREON_TOOL").unwrap_or_default();
    let ok = !tool.is_empty()
        && tool.len() <= 32
        && tool
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        format!("agent:{tool}")
    } else {
        "agent".into()
    }
}

#[derive(Debug, Args)]
pub(crate) struct PlanArgs {
    /// The room; defaults to the room whose worktree contains the current
    /// directory.
    #[arg(long, global = true)]
    room: Option<u64>,
    #[command(subcommand)]
    command: PlanCommand,
}

#[derive(Debug, Subcommand)]
enum PlanCommand {
    /// Print the plan.
    Show {
        /// Every log entry and the full text of every section.
        #[arg(long)]
        all: bool,
        /// The raw plan.json document.
        #[arg(long, conflicts_with = "all")]
        json: bool,
    },
    /// Set the summary, budget, assumptions and scope. Unset fields are
    /// kept; lists given replace the old ones.
    Overview {
        /// What the room's work is for and its context, in Markdown (`-`
        /// reads standard input).
        #[arg(long, allow_hyphen_values = true)]
        summary: Option<String>,
        /// Hours budgeted for the whole room.
        #[arg(long)]
        budget: Option<f64>,
        /// Remove the budget.
        #[arg(long, conflicts_with = "budget")]
        no_budget: bool,
        /// An assumption the plan relies on. Repeatable.
        #[arg(long = "assumption", allow_hyphen_values = true)]
        assumptions: Vec<String>,
        /// Something in scope. Repeatable.
        #[arg(long = "in", allow_hyphen_values = true)]
        scope_in: Vec<String>,
        /// Something out of scope, with its estimate if known. Repeatable.
        #[arg(long = "out", allow_hyphen_values = true)]
        scope_out: Vec<String>,
    },
    /// Set the next steps, in order: where the next session starts.
    Next {
        /// A next step. Repeatable; replaces the list.
        #[arg(
            long = "step",
            allow_hyphen_values = true,
            required_unless_present = "clear"
        )]
        steps: Vec<String>,
        /// Empty the next steps (when nothing is left).
        #[arg(long, conflicts_with = "steps")]
        clear: bool,
    },
    /// Add a work item (a story, task or step by its depth).
    Add {
        /// A short stable ID: letters, digits, '.', '-', '_'.
        id: String,
        #[arg(long, allow_hyphen_values = true)]
        title: String,
        /// The item it belongs to.
        #[arg(long)]
        parent: Option<String>,
        /// Estimated hours.
        #[arg(long)]
        estimate: Option<f64>,
        /// A layer or area, such as api, db or frontend. Repeatable.
        #[arg(long = "label", allow_hyphen_values = true)]
        labels: Vec<String>,
        /// Where the work happens: <repo>:<path>. Repeatable.
        #[arg(long = "file", allow_hyphen_values = true)]
        files: Vec<String>,
        /// What to do, in Markdown (`-` reads standard input).
        #[arg(long, allow_hyphen_values = true)]
        body: Option<String>,
        /// How to verify it. Repeatable.
        #[arg(long = "check", allow_hyphen_values = true)]
        checks: Vec<String>,
        #[arg(long, value_parser = parse_status, default_value = "todo")]
        status: ItemStatus,
    },
    /// Change a work item. Unset fields are kept; lists given replace the
    /// old ones. A status change is logged with the note.
    Set {
        id: String,
        #[arg(long, allow_hyphen_values = true)]
        title: Option<String>,
        /// todo, doing, blocked, done or dropped.
        #[arg(long, value_parser = parse_status)]
        status: Option<ItemStatus>,
        /// What was done and how it was verified (`-` reads standard input).
        #[arg(long, allow_hyphen_values = true)]
        note: Option<String>,
        #[arg(long)]
        estimate: Option<f64>,
        #[arg(long, conflicts_with = "estimate")]
        no_estimate: bool,
        #[arg(long = "label", allow_hyphen_values = true)]
        labels: Vec<String>,
        #[arg(long = "file", allow_hyphen_values = true)]
        files: Vec<String>,
        /// Replaces the item's text (`-` reads standard input).
        #[arg(long, allow_hyphen_values = true)]
        body: Option<String>,
    },
    /// Tick check <n> of an item, untick it, or add a check.
    Check {
        id: String,
        /// The check's number, as `plan show` lists it.
        #[arg(required_unless_present = "add")]
        n: Option<usize>,
        /// Mark it not done.
        #[arg(long)]
        undo: bool,
        /// How it was verified, or what is missing.
        #[arg(long, allow_hyphen_values = true)]
        note: Option<String>,
        /// Add a new check with this text instead.
        #[arg(long, allow_hyphen_values = true, conflicts_with_all = ["n", "undo", "note"])]
        add: Option<String>,
    },
    /// Add an open question; prints its ID (Q1, Q2…).
    Question {
        #[arg(allow_hyphen_values = true)]
        text: String,
        /// What will be done meanwhile, so the work is not blocked.
        #[arg(long, allow_hyphen_values = true)]
        proposal: Option<String>,
        #[arg(long)]
        item: Option<String>,
    },
    /// Record the answer to a question.
    Answer {
        id: String,
        /// The answer (`-` reads standard input).
        #[arg(allow_hyphen_values = true)]
        answer: String,
    },
    /// Add a reference: ticket, pull request, document or report.
    Source {
        #[arg(long, allow_hyphen_values = true)]
        title: String,
        /// An http(s) or mailto link.
        #[arg(long)]
        url: Option<String>,
        #[arg(long, allow_hyphen_values = true)]
        note: Option<String>,
    },
    /// Add or replace a free section of the room docs.
    Section {
        id: String,
        #[arg(long, allow_hyphen_values = true)]
        title: String,
        /// Markdown (`-` reads standard input).
        #[arg(long, allow_hyphen_values = true)]
        body: String,
    },
    /// Add a log entry.
    Log {
        /// progress, decision, deviation, incident, discovery or blocker.
        #[arg(long, value_parser = parse_kind)]
        kind: LogKind,
        #[arg(long, allow_hyphen_values = true)]
        title: String,
        #[arg(long)]
        item: Option<String>,
        /// Details in Markdown (`-` reads standard input).
        #[arg(long, allow_hyphen_values = true)]
        body: Option<String>,
    },
}

fn parse_status(s: &str) -> Result<ItemStatus, String> {
    ItemStatus::parse(s)
}

fn parse_kind(s: &str) -> Result<LogKind, String> {
    LogKind::parse(s)
}

/// Reads `-` from standard input, at most once per command.
struct Input {
    used: bool,
}

impl Input {
    fn text(&mut self, value: Option<String>) -> Result<Option<String>> {
        match value.as_deref() {
            Some("-") => {
                if self.used {
                    bail!("only one value can be read from standard input");
                }
                self.used = true;
                let mut text = String::new();
                std::io::stdin()
                    .take(1024 * 1024)
                    .read_to_string(&mut text)
                    .context("could not read standard input")?;
                Ok(Some(text))
            }
            _ => Ok(value),
        }
    }
}

fn list(values: Vec<String>) -> Option<Vec<String>> {
    (!values.is_empty()).then_some(values)
}

pub(crate) fn run(config: &Path, args: PlanArgs) -> Result<ExitCode> {
    let (root, store) = open(config)?;
    let room = match args.room {
        Some(id) => RoomId::new(id).context("invalid room ID")?,
        None => {
            let cwd = std::env::current_dir().context("could not read the current directory")?;
            locate(&store, &root.rooms_dir(), &cwd)?.0
        }
    };
    let record = room_record(&store, room)?;
    if record.pre_room && !matches!(args.command, PlanCommand::Show { .. }) {
        bail!(
            "room {room} is a pre-room: it keeps no plan. Record your verdict, feedback and \
             the rooms to open with atreon proposal"
        );
    }
    let files = room_files(&root, &store, room)?;
    let mut input = Input { used: false };

    let op = match args.command {
        PlanCommand::Show { all, json } => {
            let plan = files.plan()?;
            if json {
                print!("{}", String::from_utf8_lossy(&plan.to_json()));
            } else {
                print!("{}", plan.to_text(all));
            }
            return Ok(ExitCode::SUCCESS);
        }
        PlanCommand::Overview {
            summary,
            budget,
            no_budget,
            assumptions,
            scope_in,
            scope_out,
        } => {
            let op = PlanOp::Overview {
                summary: input.text(summary)?,
                budget_hours: if no_budget {
                    Some(None)
                } else {
                    budget.map(Some)
                },
                assumptions: list(assumptions),
                scope_in: list(scope_in),
                scope_out: list(scope_out),
            };
            if op
                == (PlanOp::Overview {
                    summary: None,
                    budget_hours: None,
                    assumptions: None,
                    scope_in: None,
                    scope_out: None,
                })
            {
                bail!(
                    "nothing to update: give --summary, --budget, --no-budget, --assumption, \
                     --in or --out"
                );
            }
            vec![op]
        }
        PlanCommand::Next { steps, .. } => vec![PlanOp::NextSteps(steps)],
        PlanCommand::Add {
            id,
            title,
            parent,
            estimate,
            labels,
            files: paths,
            body,
            checks,
            status,
        } => {
            let mut ops = vec![PlanOp::AddItem(Item {
                id: id.clone(),
                parent,
                title,
                status,
                estimate_hours: estimate,
                labels,
                files: paths,
                body: input.text(body)?.unwrap_or_default(),
                checks: Vec::new(),
            })];
            ops.extend(checks.into_iter().map(|text| PlanOp::AddCheck {
                item: id.clone(),
                text,
            }));
            ops
        }
        PlanCommand::Set {
            id,
            title,
            status,
            note,
            estimate,
            no_estimate,
            labels,
            files: paths,
            body,
        } => {
            let note = input.text(note)?;
            let body = input.text(body)?;
            let op = PlanOp::UpdateItem {
                id: id.clone(),
                title,
                status,
                estimate_hours: if no_estimate {
                    Some(None)
                } else {
                    estimate.map(Some)
                },
                labels: list(labels),
                files: list(paths),
                body,
                note,
            };
            if op
                == (PlanOp::UpdateItem {
                    id,
                    title: None,
                    status: None,
                    estimate_hours: None,
                    labels: None,
                    files: None,
                    body: None,
                    note: None,
                })
            {
                bail!(
                    "nothing to update: give --status, --note, --title, --estimate, --label, --file or --body"
                );
            }
            vec![op]
        }
        PlanCommand::Check {
            id,
            n,
            undo,
            note,
            add,
        } => match (add, n) {
            (Some(text), _) => vec![PlanOp::AddCheck { item: id, text }],
            (None, Some(index)) => vec![PlanOp::SetCheck {
                item: id,
                index,
                done: !undo,
                note: input.text(note)?,
            }],
            (None, None) => bail!("give the check's number or --add"),
        },
        PlanCommand::Question {
            text,
            proposal,
            item,
        } => vec![PlanOp::AddQuestion {
            text,
            proposal,
            item,
        }],
        PlanCommand::Answer { id, answer } => vec![PlanOp::Answer {
            id,
            answer: input.text(Some(answer))?.unwrap_or_default(),
        }],
        PlanCommand::Source { title, url, note } => {
            vec![PlanOp::AddSource(Source { title, url, note })]
        }
        PlanCommand::Section { id, title, body } => vec![PlanOp::SetSection(Section {
            id,
            title,
            body: input.text(Some(body))?.unwrap_or_default(),
        })],
        PlanCommand::Log {
            kind,
            title,
            item,
            body,
        } => vec![PlanOp::Log {
            kind,
            item,
            title,
            body: input.text(body)?.unwrap_or_default(),
        }],
    };

    let (plan, applied) = files.apply_plan(op, &saved_by())?;
    for a in applied {
        if let Applied::Question(id) = a {
            println!("{id}");
        }
    }
    println!("Plan of {} saved at {}.", record.dir, plan.updated_at);
    Ok(ExitCode::SUCCESS)
}
