//! `atreon task ...`.

use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use atreon_core::{RepoId, TaskId};
use atreon_store::TaskRecord;
use atreon_workspace::{MemberRequest, ReleasePlan, TaskRequest, Workspace};

use crate::TaskCommand;

fn task_id(id: u64) -> Result<TaskId> {
    TaskId::new(id).context("invalid task ID")
}

/// `<repo-id>=<ref>`, or `<repo-id>` alone for the repository's default
/// branch (`origin/HEAD`).
fn parse_member(ws: &Workspace, spec: &str) -> Result<MemberRequest> {
    let (repo, base_ref) = match spec.split_once('=') {
        Some((repo, base_ref)) => (repo, Some(base_ref.to_owned())),
        None => (spec, None),
    };
    let repo_id = RepoId::new(repo).with_context(|| format!("--repo {spec:?}"))?;
    let base_ref = match base_ref {
        Some(base_ref) => base_ref,
        None => ws.default_base(&repo_id)?.with_context(|| {
            format!(
                "repository {repo_id} records no default branch (origin/HEAD); \
                 give one as --repo {repo_id}=<ref>"
            )
        })?,
    };
    Ok(MemberRequest { repo_id, base_ref })
}

fn print_task(ws: &Workspace, task: &TaskRecord) {
    println!("Task {}: {}", task.id, task.title);
    println!("  kind:    {}", task.kind);
    println!("  state:   {}", task.state);
    println!("  created: {}", task.created_at);
    if let Some(err) = &task.last_error {
        println!("  last error:");
        for line in err.lines() {
            println!("    {line}");
        }
    }
    for m in &task.members {
        println!(
            "  - {}  {}  branch {}  base {} ({})",
            m.repo_id,
            m.state,
            m.branch,
            m.base_ref,
            &m.base_commit[..m.base_commit.len().min(12)]
        );
        println!("      {}", ws.worktree_path(task.id, &m.repo_id).display());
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

pub fn run(ws: &mut Workspace, cmd: TaskCommand) -> Result<ExitCode> {
    match cmd {
        TaskCommand::Create {
            title,
            id,
            kind,
            branch,
            repos,
        } => {
            let members = repos
                .iter()
                .map(|s| parse_member(ws, s))
                .collect::<Result<Vec<_>>>()?;
            let request = TaskRequest {
                id: id.map(task_id).transpose()?,
                title,
                kind,
                branch,
            };
            let task = ws.create_task_with(&request, &members)?;
            print_task(ws, &task);
        }
        TaskCommand::List => {
            let tasks = ws.tasks()?;
            if tasks.is_empty() {
                println!("No tasks.");
            }
            for task in tasks {
                let repos: Vec<_> = task.members.iter().map(|m| m.repo_id.as_str()).collect();
                println!(
                    "{:>5}  {:<16}  {}  [{}]",
                    task.id,
                    task.state.as_str(),
                    task.title,
                    repos.join(", ")
                );
            }
        }
        TaskCommand::Show { id } => print_task(ws, &ws.task(task_id(id)?)?),
        TaskCommand::Retry { id } => {
            let task = ws.retry_provision(task_id(id)?)?;
            print_task(ws, &task);
        }
        TaskCommand::Close { id } => {
            let task = ws.close_task(task_id(id)?)?;
            println!("Task {} closed. Worktrees are kept.", task.id);
        }
        TaskCommand::Reopen { id } => {
            let task = ws.reopen_task(task_id(id)?)?;
            println!("Task {} reopened.", task.id);
        }
        TaskCommand::Delete { id, confirm } => {
            let id = task_id(id)?;
            let plan = ws.plan_delete(id)?;
            print_plan(&plan.release);
            if plan.is_blocked() {
                println!("Deletion is blocked:");
                println!("{}", plan.describe_blockers());
                return Ok(ExitCode::FAILURE);
            }
            let task = ws.task(id)?;
            for m in &task.members {
                println!("  keeps branch {} in {}", m.branch, m.repo_id);
            }
            if !confirm {
                println!(
                    "This deletes task {id}, its findings, handoff, terminal logs and history. \
                     Run again with --confirm to delete."
                );
                return Ok(ExitCode::SUCCESS);
            }
            ws.delete_task(id)?;
            println!("Deleted task {id}.");
        }
        TaskCommand::Release { id, confirm } => {
            let id = task_id(id)?;
            let plan = ws.plan_release(id)?;
            println!("Release checks for task {id}:");
            print_plan(&plan);
            if plan.is_blocked() {
                bail!("release is blocked; resolve the items above and try again");
            }
            if !confirm {
                println!("Run again with --confirm to remove these worktrees.");
                return Ok(ExitCode::SUCCESS);
            }
            let task = ws.release_task(id)?;
            println!(
                "Task {} released. Branches, base checkouts and .atreon/ were kept.",
                task.id
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}
