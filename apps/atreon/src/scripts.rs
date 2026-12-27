//! `atreon scripts ...`: record the main commands of a room's repositories.
//!
//! Like `atreon finding`, it runs beside the server and never takes the
//! instance lock; the sheets have a lock of their own.

use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use atreon_core::{RepoId, WorktreeState};
use atreon_findings::{FilesError, Script, ScriptSheets, scripts_rules};
use atreon_instance::ManagedRoot;
use atreon_store::RoomRecord;
use atreon_workspace::{Git, script_fingerprint};
use clap::Subcommand;

use crate::finding::{locate, members, open, room_record};
use crate::plan::saved_by;

#[derive(Debug, Subcommand)]
pub(crate) enum ScriptsCommand {
    /// Replace a repository's script sheet, at most once a day. One call
    /// lists every script.
    Save {
        /// Room repository. Defaults to the one of the current directory.
        #[arg(long)]
        repo: Option<RepoId>,
        /// The command the operator types, the engine it works on and what it
        /// does in at most 4 words (repeatable).
        #[arg(
            long = "script",
            num_args = 3,
            action = clap::ArgAction::Append,
            value_names = ["COMMAND", "ENGINE", "DESCRIPTION"],
            required_unless_present = "none",
            conflicts_with = "none"
        )]
        scripts: Vec<String>,
        /// The repository has no scripts.
        #[arg(long)]
        none: bool,
    },
    /// Say whether the current repository's scripts are due for a review.
    Status,
    /// Print the sheets of the room's repositories.
    Show,
}

/// The fingerprint of a room repository, which must have its worktree.
fn fingerprint(root: &ManagedRoot, record: &RoomRecord, repo: &RepoId) -> Result<String> {
    let member = record
        .members
        .iter()
        .find(|m| &m.repo_id == repo)
        .with_context(|| format!("{repo} is not a repository of room {}", record.id))?;
    if member.state != WorktreeState::Created {
        bail!("{repo} has no worktree in room {}", record.id);
    }
    let worktree = root.rooms_dir().join(&record.dir).join(repo.as_str());
    Ok(script_fingerprint(&Git::discover()?, &worktree)?)
}

pub(crate) fn run(config: &Path, cmd: ScriptsCommand) -> Result<ExitCode> {
    let (root, store) = open(config)?;
    let cwd = std::env::current_dir().context("could not read the current directory")?;
    let (room, cwd_repo) = locate(&store, &root.rooms_dir(), &cwd)?;
    let record = room_record(&store, room)?;
    let sheets = ScriptSheets::new(root.data_dir());
    match cmd {
        ScriptsCommand::Save {
            repo,
            scripts,
            none: _,
        } => {
            if record.pre_room {
                bail!("room {room} is a pre-room: pre-rooms record no scripts");
            }
            let repo = repo.unwrap_or(cwd_repo);
            let fingerprint = fingerprint(&root, &record, &repo)?;
            // clap takes the values three at a time.
            let scripts: Vec<Script> = scripts
                .as_chunks::<3>()
                .0
                .iter()
                .map(|[command, engine, description]| Script {
                    command: command.clone(),
                    engine: engine.clone(),
                    description: description.clone(),
                })
                .collect();
            let sheet = sheets.save(&repo, scripts, fingerprint, &saved_by())?;
            println!("Saved {} scripts of {repo}.", sheet.scripts.len());
        }
        ScriptsCommand::Status => {
            if record.pre_room {
                println!("Pre-rooms record no scripts.");
                return Ok(ExitCode::SUCCESS);
            }
            let due = sheets.due(&cwd_repo, || {
                fingerprint(&root, &record, &cwd_repo).map_err(StatusError)
            });
            if due.map_err(|e| e.0)? {
                let program =
                    std::env::current_exe().context("could not locate the atreon binary")?;
                println!("{}", scripts_rules(&program, &[cwd_repo], false));
            } else {
                println!("No scripts review is due.");
            }
        }
        ScriptsCommand::Show => {
            for repo in members(&record) {
                match sheets.read(&repo) {
                    Ok(None) => println!("{repo}: not reviewed yet"),
                    Ok(Some(sheet)) => {
                        println!(
                            "{repo} (updated {} by {})",
                            sheet.updated_at, sheet.updated_by
                        );
                        if sheet.scripts.is_empty() {
                            println!("  no scripts");
                        }
                        for s in sheet.scripts {
                            println!("  {}  [{}]  {}", s.command, s.engine, s.description);
                        }
                    }
                    Err(e) => println!("{repo}: INVALID {e}"),
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Lets `ScriptSheets::due` carry this command's errors.
struct StatusError(anyhow::Error);

impl From<FilesError> for StatusError {
    fn from(e: FilesError) -> Self {
        Self(e.into())
    }
}
