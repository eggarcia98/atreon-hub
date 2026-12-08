//! `atreon finding ...`: record and list room findings.
//!
//! Runs alongside the server (which holds the instance lock), so it never
//! takes the lock and only reads SQLite. The finding file itself is created
//! atomically under a new random ID, so it cannot collide with the server.

use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use atreon_core::{RepoId, RoomId};
use atreon_findings::{FindingEntry, FindingType, NewFinding, Origin, RoomFiles, Severity};
use atreon_instance::{Config, ManagedRoot};
use atreon_store::{RoomRecord, Store};
use clap::Subcommand;

#[derive(Debug, Subcommand)]
pub(crate) enum FindingCommand {
    /// Record a finding for the room whose worktree contains the current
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
        /// Room repository the finding is about. Defaults to the repository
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
    /// List the findings of the room whose worktree contains the current
    /// directory, or of `--room`.
    List {
        #[arg(long)]
        room: Option<u64>,
    },
}

fn parse_enum<T: std::str::FromStr<Err = String>>(s: &str) -> Result<T, String> {
    s.parse()
}

/// Opens the instance read-only and verifies its identity.
pub(crate) fn open(config_path: &Path) -> Result<(ManagedRoot, Store)> {
    let config = Config::load(config_path).context("could not load config")?;
    let root = ManagedRoot::open(&config).context("managed root failed validation")?;
    let store = Store::open_for_reading(&root.database_path())?;
    store.verify_instance(config.instance.id, &config.instance.name)?;
    Ok((root, store))
}

/// The room folder and repository of the room worktree containing `cwd`
/// (`<root>/rooms/<room folder>/<repo>/...`).
fn room_path(rooms: &Path, cwd: &Path) -> Option<(String, RepoId)> {
    let rest = cwd.strip_prefix(rooms).ok()?;
    let mut parts = rest.components();
    let (Some(Component::Normal(room_dir)), Some(Component::Normal(repo_dir))) =
        (parts.next(), parts.next())
    else {
        return None;
    };
    let room_dir = room_dir.to_str()?;
    if room_dir.starts_with('.') {
        return None;
    }
    let repo = repo_dir.to_str().and_then(|r| RepoId::new(r).ok())?;
    Some((room_dir.to_owned(), repo))
}

/// The room and repository of the room worktree containing `cwd`.
pub(crate) fn locate(store: &Store, rooms: &Path, cwd: &Path) -> Result<(RoomId, RepoId)> {
    let outside = || {
        anyhow::anyhow!(
            "the current directory {} is not inside a room worktree of this instance \
             ({}/<room>/<repository>)",
            cwd.display(),
            rooms.display()
        )
    };
    let (dir, repo) = room_path(rooms, cwd).ok_or_else(outside)?;
    let room = store.room_by_dir(&dir)?.ok_or_else(outside)?;
    Ok((room, repo))
}

pub(crate) fn room_record(store: &Store, room: RoomId) -> Result<RoomRecord> {
    store
        .room(room)?
        .with_context(|| format!("room {room} does not exist in this instance"))
}

pub(crate) fn room_files(root: &ManagedRoot, store: &Store, room: RoomId) -> Result<RoomFiles> {
    Ok(RoomFiles::new(room, private_dir(root, store, room)?))
}

/// `<root>/rooms/<room folder>/.atreon`.
pub(crate) fn private_dir(root: &ManagedRoot, store: &Store, room: RoomId) -> Result<PathBuf> {
    Ok(root
        .rooms_dir()
        .join(store.room_dir_name(room)?)
        .join(".atreon"))
}

pub(crate) fn members(record: &RoomRecord) -> Vec<RepoId> {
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
            let (room, cwd_repo) = locate(&store, &root.rooms_dir(), &cwd)?;
            let record = room_record(&store, room)?;
            let members = members(&record);
            if !members.contains(&cwd_repo) {
                bail!("{cwd_repo} is not a repository of room {room}");
            }
            let files = room_files(&root, &store, room)?;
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
        FindingCommand::List { room } => {
            let room = match room {
                Some(id) => RoomId::new(id).context("invalid room ID")?,
                None => locate(&store, &root.rooms_dir(), &cwd)?.0,
            };
            let record = room_record(&store, room)?;
            let files = room_files(&root, &store, room)?;
            let entries = files.findings(&members(&record))?;
            if entries.is_empty() {
                println!("No findings in room {room}.");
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
    fn locates_room_and_repository_from_the_directory() {
        let root_path = Path::new("/srv/aim");
        let rooms = root_path.join("rooms");
        for (dir, wanted) in [("room-12", "room-12"), ("fix-login", "fix-login")] {
            let (room, repo) =
                room_path(&rooms, &rooms.join(dir).join("backend/src/auth")).unwrap();
            assert_eq!(room, wanted);
            assert_eq!(repo.as_str(), "backend");
        }
        for bad in [
            rooms.clone(),
            rooms.join("room-12"),
            rooms.join(".atreon/backend"),
            rooms.join("room-12/Bad_Repo"),
            root_path.join("repositories/backend"),
        ] {
            assert!(room_path(&rooms, &bad).is_none(), "{}", bad.display());
        }
    }
}
