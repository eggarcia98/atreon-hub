//! `ai-manager finding ...`: record and list task findings.
//!
//! Runs alongside the server (which holds the instance lock), so it never
//! takes the lock and only reads SQLite. The finding file itself is created
//! atomically under a new random ID, so it cannot collide with the server.

use std::path::{Component, Path};
use std::process::ExitCode;

use aim_core::{RepoId, TaskId};
use aim_findings::{FindingEntry, FindingType, NewFinding, Origin, Severity, TaskFiles};
use aim_instance::{Config, ManagedRoot};
use aim_store::{Store, TaskRecord};
use anyhow::{Context, Result, bail};
use clap::Subcommand;

#[derive(Debug, Subcommand)]
pub(crate) enum FindingCommand {
    /// Record a finding for the task whose worktree contains the current
    /// directory. Prints the new finding ID.
    Add {
        /// bug, security, performance, refactor or improvement.
        #[arg(long = "type", value_parser = parse_enum::<FindingType>)]
        kind: FindingType,
        /// low, medium, high or critical.
        #[arg(long, value_parser = parse_enum::<Severity>)]
        severity: Severity,
        /// One-line title.
        #[arg(long)]
        title: String,
        /// Description.
        #[arg(long)]
        body: String,
        /// Task repository the finding is about. Defaults to the repository
        /// of the current directory.
        #[arg(long)]
        repo: Option<RepoId>,
        /// Repository-relative location, for example `src/auth.rs:42`.
        #[arg(long)]
        location: Option<String>,
        /// Suggested action.
        #[arg(long)]
        action: Option<String>,
    },
    /// List the findings of the task whose worktree contains the current
    /// directory, or of `--task`.
    List {
        #[arg(long)]
        task: Option<u64>,
    },
}

fn parse_enum<T: std::str::FromStr<Err = String>>(s: &str) -> Result<T, String> {
    s.parse()
}

/// Opens the instance read-only and verifies its identity.
fn open(config_path: &Path) -> Result<(ManagedRoot, Store)> {
    let config = Config::load(config_path).context("could not load config")?;
    let root = ManagedRoot::open(&config).context("managed root failed validation")?;
    let store = Store::open_for_reading(&root.database_path())?;
    store.verify_instance(config.instance.id, &config.instance.name)?;
    Ok((root, store))
}

/// The task and repository of the task worktree containing `cwd`
/// (`<root>/tasks/task-<id>/<repo>/...`).
fn locate(tasks: &Path, cwd: &Path) -> Result<(TaskId, RepoId)> {
    let outside = || {
        anyhow::anyhow!(
            "the current directory {} is not inside a task worktree of this instance \
             ({}/task-<id>/<repository>)",
            cwd.display(),
            tasks.display()
        )
    };
    let rest = cwd.strip_prefix(tasks).map_err(|_| outside())?;
    let mut parts = rest.components();
    let (Some(Component::Normal(task_dir)), Some(Component::Normal(repo_dir))) =
        (parts.next(), parts.next())
    else {
        return Err(outside());
    };
    let task_dir = task_dir.to_str().ok_or_else(outside)?;
    let task = task_dir
        .strip_prefix("task-")
        .and_then(|n| n.parse::<u64>().ok())
        .and_then(|n| TaskId::new(n).ok())
        .filter(|t| t.dir_name() == task_dir)
        .ok_or_else(outside)?;
    let repo = repo_dir
        .to_str()
        .and_then(|r| RepoId::new(r).ok())
        .ok_or_else(outside)?;
    Ok((task, repo))
}

fn task_record(store: &Store, task: TaskId) -> Result<TaskRecord> {
    store
        .task(task)?
        .with_context(|| format!("task {task} does not exist in this instance"))
}

fn task_files(root: &ManagedRoot, task: TaskId) -> TaskFiles {
    TaskFiles::new(
        task,
        root.tasks_dir().join(task.dir_name()).join(".ai-manager"),
    )
}

fn members(record: &TaskRecord) -> Vec<RepoId> {
    record.members.iter().map(|m| m.repo_id.clone()).collect()
}

pub(crate) fn run(config: &Path, cmd: FindingCommand) -> Result<ExitCode> {
    let (root, store) = open(config)?;
    let cwd = std::env::current_dir().context("could not read the current directory")?;
    match cmd {
        FindingCommand::Add {
            kind,
            severity,
            title,
            body,
            repo,
            location,
            action,
        } => {
            let (task, cwd_repo) = locate(&root.tasks_dir(), &cwd)?;
            let record = task_record(&store, task)?;
            let members = members(&record);
            if !members.contains(&cwd_repo) {
                bail!("{cwd_repo} is not a repository of task {task}");
            }
            let files = task_files(&root, task);
            let finding = files.add_finding(
                NewFinding {
                    repository: repo.unwrap_or(cwd_repo),
                    kind,
                    severity,
                    origin: Origin::Agent,
                    title,
                    description: body,
                    location,
                    action,
                },
                &members,
            )?;
            println!("{}", finding.id);
        }
        FindingCommand::List { task } => {
            let task = match task {
                Some(id) => TaskId::new(id).context("invalid task ID")?,
                None => locate(&root.tasks_dir(), &cwd)?.0,
            };
            let record = task_record(&store, task)?;
            let files = task_files(&root, task);
            let entries = files.findings(&members(&record))?;
            if entries.is_empty() {
                println!("No findings in task {task}.");
            }
            for entry in entries {
                match entry {
                    FindingEntry::Valid(f) => {
                        println!(
                            "{}  {:<8} {:<11} {:<12} {:<8} {}: {}",
                            f.id, f.severity, f.kind, f.status, f.origin, f.repository, f.title
                        );
                    }
                    FindingEntry::Invalid { file, error } => {
                        println!("INVALID {file}: {error}");
                    }
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_task_and_repository_from_the_directory() {
        let root_path = Path::new("/srv/aim");
        let tasks = root_path.join("tasks");
        let (task, repo) = locate(&tasks, &tasks.join("task-12/backend/src/auth")).unwrap();
        assert_eq!(task.get(), 12);
        assert_eq!(repo.as_str(), "backend");
        for bad in [
            tasks.clone(),
            tasks.join("task-12"),
            tasks.join("task-012/backend"),
            tasks.join("task-0/backend"),
            tasks.join("other/backend"),
            tasks.join("task-12/Bad_Repo"),
            root_path.join("repositories/backend"),
        ] {
            assert!(locate(&tasks, &bad).is_err(), "{}", bad.display());
        }
    }
}
