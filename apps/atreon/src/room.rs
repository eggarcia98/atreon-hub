//! `atreon room ...`.

use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use atreon_core::{RepoId, RoomId};
use atreon_store::RoomRecord;
use atreon_workspace::{MemberRequest, ReleasePlan, RoomRequest, Workspace};

use crate::RoomCommand;

fn room_id(id: u64) -> Result<RoomId> {
    RoomId::new(id).context("invalid room ID")
}

/// `<repo-id>=<ref>`, or `<repo-id>` alone for the repository's default
/// branch (`origin/HEAD`). A room started from an existing branch needs
/// no base ref.
fn parse_member(ws: &Workspace, spec: &str, existing_branch: bool) -> Result<MemberRequest> {
    let (repo, base_ref) = match spec.split_once('=') {
        Some((repo, base_ref)) => (repo, Some(base_ref.to_owned())),
        None => (spec, None),
    };
    let repo_id = RepoId::new(repo).with_context(|| format!("--repo {spec:?}"))?;
    let base_ref = match base_ref {
        Some(base_ref) => base_ref,
        None if existing_branch => String::new(),
        None => ws.default_base(&repo_id)?.with_context(|| {
            format!(
                "repository {repo_id} records no default branch (origin/HEAD); \
                 give one as --repo {repo_id}=<ref>"
            )
        })?,
    };
    Ok(MemberRequest { repo_id, base_ref })
}

fn print_room(ws: &Workspace, room: &RoomRecord) {
    if room.pre_room {
        println!("Pre-room {}: {}", room.id, room.title);
    } else {
        println!("Room {}: {}", room.id, room.title);
        println!("  kind:    {}", room.kind);
    }
    println!("  state:   {}", room.state);
    println!("  created: {}", room.created_at);
    if let Some(err) = &room.last_error {
        println!("  last error:");
        for line in err.lines() {
            println!("    {line}");
        }
    }
    for m in &room.members {
        println!(
            "  - {}  {}  {}  base {} ({})",
            m.repo_id,
            m.state,
            m.branch
                .as_deref()
                .map_or_else(|| "detached".to_owned(), |b| format!("branch {b}")),
            m.base_ref,
            &m.base_commit[..m.base_commit.len().min(12)]
        );
        println!("      {}", ws.worktree_path(room.id, &m.repo_id).display());
    }
}

fn print_plan(plan: &ReleasePlan) {
    if plan.worktrees.is_empty() {
        println!("No worktrees remain to remove.");
    }
    for check in &plan.worktrees {
        println!("  - {}  {}", check.repo_id, check.path.display());
        for blocker in &check.blockers {
            println!("      BLOCKED: {blocker}");
        }
        if check.blockers.is_empty() {
            if check.ignored.is_empty() {
                println!("      ok; no ignored files");
            } else {
                println!("      ok; these ignored paths will be deleted:");
                for path in &check.ignored {
                    println!("        {}", path.display());
                }
            }
        }
    }
}

pub fn run(ws: &mut Workspace, cmd: RoomCommand) -> Result<ExitCode> {
    match cmd {
        RoomCommand::Create {
            title,
            id,
            kind,
            branch,
            existing_branch,
            pre_room,
            repos,
        } => {
            let members = repos
                .iter()
                .map(|s| parse_member(ws, s, existing_branch))
                .collect::<Result<Vec<_>>>()?;
            let request = RoomRequest {
                id: id.map(room_id).transpose()?,
                title,
                kind,
                branch,
                existing_branch,
                pre_room,
            };
            let room = ws.create_room_with(&request, &members)?;
            print_room(ws, &room);
        }
        RoomCommand::List => {
            let rooms = ws.rooms()?;
            if rooms.is_empty() {
                println!("No rooms.");
            }
            for room in rooms {
                let repos: Vec<_> = room.members.iter().map(|m| m.repo_id.as_str()).collect();
                let title = if room.pre_room {
                    format!("{} (pre-room)", room.title)
                } else {
                    room.title
                };
                println!(
                    "{:>5}  {:<16}  {}  [{}]",
                    room.id,
                    room.state.as_str(),
                    title,
                    repos.join(", ")
                );
            }
        }
        RoomCommand::Show { id } => print_room(ws, &ws.room(room_id(id)?)?),
        RoomCommand::Retry { id } => {
            let room = ws.retry_provision(room_id(id)?)?;
            print_room(ws, &room);
        }
        RoomCommand::Close { id } => {
            let room = ws.close_room(room_id(id)?)?;
            println!("Room {} closed. Worktrees are kept.", room.id);
        }
        RoomCommand::Reopen { id } => {
            let room = ws.reopen_room(room_id(id)?)?;
            println!("Room {} reopened.", room.id);
        }
        RoomCommand::Delete { id, confirm } => {
            let id = room_id(id)?;
            let plan = ws.plan_delete(id)?;
            print_plan(&plan.release);
            if plan.is_blocked() {
                println!("Deletion is blocked:");
                println!("{}", plan.describe_blockers());
                return Ok(ExitCode::FAILURE);
            }
            let room = ws.room(id)?;
            for m in &room.members {
                if let Some(branch) = &m.branch {
                    println!("  keeps branch {branch} in {}", m.repo_id);
                }
            }
            if !confirm {
                println!(
                    "This deletes room {id}, its findings, plan, terminal logs and history. \
                     Run again with --confirm to delete."
                );
                return Ok(ExitCode::SUCCESS);
            }
            ws.delete_room(id)?;
            println!("Deleted room {id}.");
        }
        RoomCommand::Discard { id, confirm } => {
            let id = room_id(id)?;
            let plan = ws.plan_discard(id)?;
            println!("Discard checks for pre-room {id}:");
            if plan.is_blocked() {
                println!("Discarding is blocked:");
                println!("{}", plan.describe_blockers());
                return Ok(ExitCode::FAILURE);
            }
            let losses = plan.describe_losses();
            if losses.is_empty() {
                println!("  nothing besides the base commit will be lost");
            } else {
                println!("  these changes and commits will be lost:");
                println!("{losses}");
            }
            if !confirm {
                println!("Run again with --confirm to discard the pre-room.");
                return Ok(ExitCode::SUCCESS);
            }
            ws.discard_pre_room(id)?;
            println!("Discarded pre-room {id}.");
        }
        RoomCommand::Release { id, confirm } => {
            let id = room_id(id)?;
            let plan = ws.plan_release(id)?;
            println!("Release checks for room {id}:");
            print_plan(&plan);
            if plan.is_blocked() {
                bail!("release is blocked; resolve the items above and try again");
            }
            if !confirm {
                println!("Run again with --confirm to remove these worktrees.");
                return Ok(ExitCode::SUCCESS);
            }
            let room = ws.release_room(id)?;
            println!(
                "Room {} released. Branches, base checkouts and .atreon/ were kept.",
                room.id
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}
