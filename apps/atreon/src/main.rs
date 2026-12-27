//! `atreon` command-line entry point.

mod azure;
mod finding;
mod instance;
mod open_url;
mod plan;
mod proposal;
mod repo;
mod room;
mod scripts;
mod serve;
mod system;
mod update;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use atreon_core::{InstanceName, RepoId};
use atreon_instance::{Config, InstanceLock, ManagedRoot};
use atreon_store::Store;
use atreon_workspace::{Git, Workspace};
use clap::{Args, Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "atreon", version = env!("ATREON_VERSION_TEXT"), about = "Atreon Hub")]
struct Cli {
    /// Path of the instance config file.
    #[arg(long, global = true, env = "ATREON_CONFIG")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create or validate an instance.
    #[command(subcommand)]
    Instance(InstanceCommand),
    /// Manage the repository catalog.
    #[command(subcommand)]
    Repo(RepoCommand),
    /// Create and manage rooms.
    #[command(subcommand)]
    Room(RoomCommand),
    /// Record or list room findings (also used by agents).
    #[command(subcommand)]
    Finding(finding::FindingCommand),
    /// Read or update the room's plan, shown on the room docs site (also
    /// used by agents).
    Plan(plan::PlanArgs),
    /// Read or update a pre-room's proposal: the verdict on an idea and the
    /// rooms to open (used by agents in pre-rooms).
    #[command(subcommand)]
    Proposal(proposal::ProposalCommand),
    /// Record or show the main commands of the room's repositories (used by
    /// agents).
    #[command(subcommand)]
    Scripts(scripts::ScriptsCommand),
    /// Read Azure DevOps work items, link them to a room and post comments
    /// (also used by agents).
    #[command(subcommand)]
    Azure(azure::AzureCommand),
    /// Open a link in the operator's own browser (the `BROWSER` of every
    /// run): the attached web UI or desktop app offers it.
    OpenUrl {
        /// The http or https link.
        url: String,
    },
    /// Helpers for updates from the web UI (used by the rollback unit).
    #[command(subcommand, hide = true)]
    Update(update::UpdateCommand),
    /// Run the server: HTTP API, terminal WebSocket and web UI on loopback.
    Serve {
        /// Directory with the built web UI (apps/web/dist).
        #[arg(long)]
        web_dir: Option<PathBuf>,
    },
    /// Copy the database (online, consistent) and the config to a new
    /// backup directory.
    Backup {
        /// Directory to create for this backup. Defaults to
        /// ~/.local/state/atreon/<instance>/backups/<UTC time>.
        #[arg(long)]
        dest: Option<PathBuf>,
    },
    /// Install an instance as a systemd service (run with sudo).
    Install(system::InstallArgs),
    /// Replace an installed instance's binary (and web UI) after a backup.
    /// Refuses while any run is unfinished (run with sudo).
    Upgrade(system::UpgradeArgs),
    /// Remove an instance's service, binary and web UI. Never removes its
    /// config, repositories, rooms, findings, database or backups.
    Uninstall(system::UninstallArgs),
}

#[derive(Debug, Subcommand)]
enum InstanceCommand {
    /// Create a new instance: config file, managed root and database.
    Init(InitArgs),
    /// Validate an existing instance without changing it.
    Check,
    /// Print the API token, to paste into a client connection profile.
    Token,
    /// Print how many runs are unfinished (starting or running). Safe while
    /// the server runs.
    ActiveRuns {
        /// Exit with an error when the count is not zero.
        #[arg(long)]
        require_none: bool,
    },
}

#[derive(Debug, Args)]
struct InitArgs {
    /// Instance name, for example `dev` or `prod`.
    #[arg(long)]
    name: InstanceName,
    /// Absolute managed root (absent or an empty private directory).
    #[arg(long)]
    root: PathBuf,
    /// Loopback port for the server.
    #[arg(long)]
    port: u16,
    /// Absolute path the managed root must not overlap (repeatable), such as
    /// the other instance's root or the source checkout.
    #[arg(long = "exclude")]
    exclude: Vec<PathBuf>,
}

#[derive(Debug, Subcommand)]
enum RepoCommand {
    /// Clone a remote into the catalog as repositories/<id>.
    Clone {
        /// Repository ID: lowercase letters, digits and hyphens. Defaults to
        /// the repository name in the URL (for example `frontend` for
        /// `git@github.com:acme/frontend.git`).
        #[arg(long)]
        id: Option<RepoId>,
        /// Remote URL (or a local path for fixtures).
        #[arg(long)]
        url: String,
        /// Label the repository as frontend (preferred launch anchor).
        #[arg(long)]
        frontend: bool,
    },
    /// Fetch from origin. Never pulls or changes the base checkout.
    Fetch {
        #[arg(long)]
        id: RepoId,
    },
    /// List repositories in the catalog.
    List,
    /// Clone again a repository whose clone failed, optionally from another
    /// URL (for example the SSH URL instead of HTTPS).
    Retry {
        #[arg(long)]
        id: RepoId,
        #[arg(long)]
        url: Option<String>,
    },
    /// Remove a repository from the catalog and delete its base checkout.
    /// Refused while any room uses it.
    Remove {
        #[arg(long)]
        id: RepoId,
    },
}

#[derive(Debug, Subcommand)]
enum RoomCommand {
    /// Create a room with one worktree per repository.
    Create {
        /// Room title.
        #[arg(long)]
        title: String,
        /// Room ID (its directory is `rooms/room-<id>`). Defaults to the
        /// next number in the sequence.
        #[arg(long)]
        id: Option<u64>,
        /// feature, bug, task or hotfix. Sets the default branch prefix
        /// (feat/, fix/, chore/, hotfix/).
        #[arg(long, default_value = "feature")]
        kind: atreon_core::RoomKind,
        /// Branch for every worktree. Defaults to `<prefix>/<title in
        /// kebab case>`, for example `feat/fix-login-timeout`.
        #[arg(long, required_if_eq("existing_branch", "true"))]
        branch: Option<String>,
        /// Work on `--branch` as it already is: each worktree checks out
        /// the local branch, or creates it from `origin/<branch>`. Base
        /// refs are then not used.
        #[arg(long)]
        existing_branch: bool,
        /// Create a pre-room: a short-lived room for talking an idea
        /// through with an agent. Its worktrees are detached at each base
        /// commit, with no branch, and it is discarded instead of closed.
        #[arg(long, conflicts_with_all = ["branch", "existing_branch"])]
        pre_room: bool,
        /// Repository and base ref as `<repo-id>=<ref>`, for example
        /// `frontend=origin/develop`, or `<repo-id>` alone for the
        /// repository's default branch (repeatable; order is kept).
        #[arg(long = "repo", value_name = "REPO[=REF]", required = true)]
        repos: Vec<String>,
    },
    /// List rooms, newest first.
    List,
    /// Show one room with its worktrees.
    Show {
        #[arg(long)]
        id: u64,
    },
    /// Retry provisioning a room that failed.
    Retry {
        #[arg(long)]
        id: u64,
    },
    /// Close a ready room. Nothing is deleted.
    Close {
        #[arg(long)]
        id: u64,
    },
    /// Reopen a closed room.
    Reopen {
        #[arg(long)]
        id: u64,
    },
    /// Check, and with --confirm perform, deletion of a room: its
    /// worktrees (after the release checks), directory (findings, plan,
    /// logs) and history. Branches are kept; the ID becomes free.
    Delete {
        #[arg(long)]
        id: u64,
        /// Delete after showing the checks.
        #[arg(long)]
        confirm: bool,
    },
    /// Check, and with --confirm perform, discarding a pre-room: its
    /// worktrees are removed whatever changes or commits they hold, then
    /// its directory and history. Branches are kept.
    Discard {
        #[arg(long)]
        id: u64,
        /// Discard after showing what will be lost.
        #[arg(long)]
        confirm: bool,
    },
    /// Check, and with --confirm perform, removal of a room's worktrees.
    /// Branches, base checkouts and .atreon/ are always kept.
    Release {
        #[arg(long)]
        id: u64,
        /// Remove the worktrees after showing the checks.
        #[arg(long)]
        confirm: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = run(cli);
    match result {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {}", describe(&err));
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    let command = match cli.command {
        Command::Install(args) => return system::install(args),
        Command::Upgrade(args) => return system::upgrade(args),
        Command::Uninstall(args) => return system::uninstall(args),
        Command::OpenUrl { url } => return open_url::run(&url),
        other => other,
    };
    let config = cli
        .config
        .context("--config (or ATREON_CONFIG) is required")?;
    match command {
        Command::Instance(InstanceCommand::Init(args)) => instance::init(&config, args),
        Command::Instance(InstanceCommand::Check) => instance::check(&config),
        Command::Instance(InstanceCommand::Token) => instance::token(&config),
        Command::Instance(InstanceCommand::ActiveRuns { require_none }) => {
            instance::active_runs(&config, require_none)
        }
        Command::Backup { dest } => instance::backup(&config, dest),
        Command::Install(_)
        | Command::Upgrade(_)
        | Command::Uninstall(_)
        | Command::OpenUrl { .. } => {
            unreachable!("handled above")
        }
        Command::Serve { web_dir } => serve::run(&config, web_dir),
        Command::Repo(cmd) => repo::run(&mut open_workspace(&config)?, cmd),
        Command::Room(cmd) => room::run(&mut open_workspace(&config)?, cmd),
        Command::Finding(cmd) => finding::run(&config, cmd),
        Command::Plan(args) => plan::run(&config, args),
        Command::Proposal(cmd) => proposal::run(&config, cmd),
        Command::Scripts(cmd) => scripts::run(&config, cmd),
        Command::Azure(cmd) => azure::run(&config, cmd),
        Command::Update(cmd) => update::run(&config, cmd),
    }
}

/// Opens an instance for changes: validates config and root, takes the
/// instance lock, verifies the database identity, then reconciles any
/// operation an earlier process left unfinished.
pub(crate) fn open_workspace(config_path: &std::path::Path) -> Result<Workspace> {
    let config = Config::load(config_path).context("could not load config")?;
    let root = ManagedRoot::open(&config).context("managed root failed validation")?;
    let lock = InstanceLock::acquire(&root)?;
    let store = Store::open_existing(&root.database_path())?;
    store.verify_instance(config.instance.id, &config.instance.name)?;
    let git = Git::discover()?;
    let mut ws = Workspace::new(root, store, git, lock);
    let report = ws.reconcile().context("startup reconciliation failed")?;
    for action in report.actions {
        eprintln!("reconciled: {action}");
    }
    Ok(ws)
}

/// Joins an error and its causes with ": ", skipping a cause whose text the
/// message already contains. Several errors include their cause in their
/// own message, which `{:#}` would otherwise print twice.
fn describe(err: &anyhow::Error) -> String {
    let mut out = String::new();
    for cause in err.chain() {
        let text = cause.to_string();
        if out.contains(&text) {
            continue;
        }
        if !out.is_empty() {
            out.push_str(": ");
        }
        out.push_str(&text);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::describe;
    use std::io;

    #[derive(Debug, thiserror::Error)]
    #[error("/etc/x.toml: {source}")]
    struct WithPath {
        #[source]
        source: io::Error,
    }

    #[test]
    fn repeated_causes_are_printed_once() {
        let inner = WithPath {
            source: io::Error::new(io::ErrorKind::NotFound, "config file not found"),
        };
        let err = anyhow::Error::new(inner).context("could not load config");
        assert_eq!(
            describe(&err),
            "could not load config: /etc/x.toml: config file not found"
        );
    }

    #[test]
    fn distinct_causes_are_all_kept() {
        let err = anyhow::anyhow!("low level")
            .context("middle")
            .context("top");
        assert_eq!(describe(&err), "top: middle: low level");
    }
}
