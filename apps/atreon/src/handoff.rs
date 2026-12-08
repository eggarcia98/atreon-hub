//! `atreon handoff ...`: read and update the room's handoff.
//!
//! Agents run these from inside a room worktree, as the managed
//! `atreon-handoff` skill and the session instructions describe: they read
//! the handoff before starting work and keep it up to date. Progress and
//! decisions are appended to the handoff's log with the time and the tool;
//! a lock serializes saves with the server.

use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result};
use atreon_core::{FindingId, RoomId};
use atreon_findings::{FilesError, HandoffPatch};
use clap::Subcommand;

use crate::finding::{locate, members, open, room_files, room_record};

#[derive(Debug, Subcommand)]
pub(crate) enum HandoffCommand {
    /// Print the handoff of the room whose worktree contains the current
    /// directory, or of `--room`.
    Show {
        #[arg(long)]
        room: Option<u64>,
        /// Every update of the log, not only the latest ones.
        #[arg(long)]
        all: bool,
    },
    /// Update the handoff of the room whose worktree contains the current
    /// directory; creates it when the room has none. Unset fields are kept.
    Update {
        /// What the room's work is for. Replaces the goal.
        #[arg(long, allow_hyphen_values = true)]
        goal: Option<String>,
        /// What changed and where the work stands now. Adds an entry to
        /// the log.
        #[arg(long, allow_hyphen_values = true)]
        progress: Option<String>,
        /// A decision, with its reason, for the new entry. Repeatable.
        #[arg(long = "decision", allow_hyphen_values = true)]
        decisions: Vec<String>,
        /// The next steps, in order. Repeatable; replaces the list.
        #[arg(long = "next-step", allow_hyphen_values = true)]
        next_steps: Vec<String>,
        /// Empty the next steps (when the work is done).
        #[arg(long, conflicts_with = "next_steps")]
        clear_next_steps: bool,
        /// A finding of this room to reference. Repeatable.
        #[arg(long = "finding")]
        findings: Vec<FindingId>,
    },
}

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

pub(crate) fn run(config: &Path, cmd: HandoffCommand) -> Result<ExitCode> {
    let (root, store) = open(config)?;
    let cwd = std::env::current_dir().context("could not read the current directory")?;
    match cmd {
        HandoffCommand::Show { room, all } => {
            let room = match room {
                Some(id) => RoomId::new(id).context("invalid room ID")?,
                None => locate(&store, &root.rooms_dir(), &cwd)?.0,
            };
            room_record(&store, room)?;
            match room_files(&root, &store, room)?.handoff() {
                Ok(h) => print!("{}", h.to_text(all)),
                Err(FilesError::MissingHandoff) => println!("No handoff yet for this room."),
                Err(e) => return Err(e.into()),
            }
        }
        HandoffCommand::Update {
            goal,
            progress,
            decisions,
            next_steps,
            clear_next_steps,
            findings,
        } => {
            let (room, _) = locate(&store, &root.rooms_dir(), &cwd)?;
            let record = room_record(&store, room)?;
            let patch = HandoffPatch {
                goal,
                progress,
                decisions,
                next_steps: if clear_next_steps {
                    Some(Vec::new())
                } else if next_steps.is_empty() {
                    None
                } else {
                    Some(next_steps)
                },
                add_finding_ids: findings,
            };
            if patch.is_empty() {
                anyhow::bail!(
                    "nothing to update: give --goal, --progress, --decision, --next-step, \
                     --clear-next-steps or --finding"
                );
            }
            let saved = room_files(&root, &store, room)?.update_handoff(
                &patch,
                &members(&record),
                &saved_by(),
            )?;
            println!("Handoff of {} saved at {}.", record.dir, saved.updated_at);
        }
    }
    Ok(ExitCode::SUCCESS)
}
