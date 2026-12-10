//! `atreon proposal ...`: the agent's proposal in a pre-room.
//!
//! Run from inside a pre-room worktree. Each command becomes validated
//! operations applied under the proposal lock. The web UI shows the result
//! in a pop-up; accepting a proposed room opens the room creation form
//! prefilled with it. The proposal never creates anything by itself.

use std::io::Read as _;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use atreon_core::{FindingId, RepoId, RoomKind};
use atreon_findings::{FindingEntry, ProposalOp, ProposedRepo, ProposedRoom, Verdict};
use atreon_store::Store;
use clap::Subcommand;

use crate::finding::{locate, members, open, room_files, room_record};
use crate::plan::saved_by;

#[derive(Debug, Subcommand)]
pub(crate) enum ProposalCommand {
    /// Print the proposal.
    Show {
        /// The raw proposal.json document.
        #[arg(long)]
        json: bool,
    },
    /// Set the verdict on the idea and the feedback behind it. Unset
    /// fields are kept.
    Feedback {
        /// worth, not-worth or unsure.
        #[arg(long, value_parser = Verdict::parse)]
        verdict: Option<Verdict>,
        /// The feedback, in Markdown (`-` reads standard input): why it is
        /// worth a room or not, risks and vulnerabilities found, open
        /// questions.
        #[arg(long, allow_hyphen_values = true)]
        summary: Option<String>,
    },
    /// Add a room to open, or replace the proposed room with the same
    /// title. The operator sees it prefilled in the room creation form.
    Room {
        /// The room title.
        #[arg(long)]
        title: String,
        /// feature, bug, task or hotfix.
        #[arg(long, default_value = "feature")]
        kind: RoomKind,
        /// The branch name; the kind's default (`feat/<title>`…) when
        /// absent.
        #[arg(long)]
        branch: Option<String>,
        /// Repository and base ref as `<repo-id>=<ref>`, or `<repo-id>`
        /// for its default branch (repeatable; order is kept).
        #[arg(long = "repo", value_name = "REPO[=REF]", required = true)]
        repos: Vec<String>,
        /// A finding ID (of any room) this room should take on
        /// (repeatable). See `atreon finding list --all-rooms`.
        #[arg(long = "finding", value_name = "ID")]
        findings: Vec<FindingId>,
        /// Why this room and what it covers, in Markdown (`-` reads
        /// standard input).
        #[arg(long, allow_hyphen_values = true, default_value = "")]
        notes: String,
    },
    /// Remove a proposed room by its title.
    DropRoom {
        #[arg(long)]
        title: String,
    },
    /// Empty the proposal.
    Clear,
}

fn read_value(value: String) -> Result<String> {
    if value != "-" {
        return Ok(value);
    }
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .context("could not read standard input")?;
    Ok(text)
}

fn parse_repo(spec: &str) -> Result<ProposedRepo> {
    let (repo, base_ref) = match spec.split_once('=') {
        Some((repo, base_ref)) => (repo, Some(base_ref.trim().to_owned())),
        None => (spec, None),
    };
    let repo_id = RepoId::new(repo.trim()).with_context(|| format!("--repo {spec:?}"))?;
    Ok(ProposedRepo {
        repo_id,
        base_ref: base_ref.filter(|b| !b.is_empty()),
    })
}

/// Fails when a repository is not in the catalog or a finding is not an
/// open finding of any room, so a mistake shows now rather than in the
/// operator's form.
fn check_references(
    root: &atreon_instance::ManagedRoot,
    store: &Store,
    room: &ProposedRoom,
) -> Result<()> {
    for repo in &room.repositories {
        if store.repository(&repo.repo_id)?.is_none() {
            bail!(
                "repository {} is not in this instance's catalog",
                repo.repo_id
            );
        }
    }
    if room.findings.is_empty() {
        return Ok(());
    }
    let mut known = Vec::new();
    for record in store.rooms()? {
        if record.pre_room {
            continue;
        }
        let Ok(entries) = room_files(root, store, record.id)?.findings(&members(&record)) else {
            continue;
        };
        known.extend(entries.into_iter().filter_map(|e| match e {
            FindingEntry::Valid(f) => Some(f.id),
            FindingEntry::Invalid { .. } => None,
        }));
    }
    for id in &room.findings {
        if !known.contains(id) {
            bail!("finding {id} is not a finding of any room");
        }
    }
    Ok(())
}

pub(crate) fn run(config: &Path, cmd: ProposalCommand) -> Result<ExitCode> {
    let (root, store) = open(config)?;
    let cwd = std::env::current_dir().context("could not read the current directory")?;
    let (room, _) = locate(&store, &root.rooms_dir(), &cwd)?;
    let record = room_record(&store, room)?;
    if !record.pre_room {
        bail!(
            "room {room} is a room, not a pre-room: proposals are made in pre-rooms; \
             keep this room's work in its plan (atreon plan)"
        );
    }
    let files = room_files(&root, &store, room)?;
    let op = match cmd {
        ProposalCommand::Show { json } => {
            match files.proposal()? {
                Some(p) if json => print!("{}", String::from_utf8_lossy(&p.to_json())),
                Some(p) => print!("{}", p.to_text()),
                None => println!("The proposal is empty."),
            }
            return Ok(ExitCode::SUCCESS);
        }
        ProposalCommand::Feedback { verdict, summary } => {
            if verdict.is_none() && summary.is_none() {
                bail!("give --verdict, --summary or both");
            }
            ProposalOp::Feedback {
                verdict,
                summary: summary.map(read_value).transpose()?,
            }
        }
        ProposalCommand::Room {
            title,
            kind,
            branch,
            repos,
            findings,
            notes,
        } => {
            let proposed = ProposedRoom {
                title,
                kind,
                branch: branch
                    .map(|b| b.trim().to_owned())
                    .filter(|b| !b.is_empty()),
                repositories: repos.iter().map(|s| parse_repo(s)).collect::<Result<_>>()?,
                findings,
                notes: read_value(notes)?,
            };
            check_references(&root, &store, &proposed)?;
            ProposalOp::PutRoom(proposed)
        }
        ProposalCommand::DropRoom { title } => ProposalOp::DropRoom { title },
        ProposalCommand::Clear => ProposalOp::Clear,
    };
    let proposal = files.apply_proposal(vec![op], &saved_by())?;
    println!(
        "Proposal of pre-room {room} saved at {}: {} room(s). The operator sees it in the web UI.",
        proposal.updated_at,
        proposal.rooms.len()
    );
    Ok(ExitCode::SUCCESS)
}
