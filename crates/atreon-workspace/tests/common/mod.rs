//! Test fixtures: a temporary managed root and local origin repositories.

#![allow(dead_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use atreon_core::{InstanceName, RepoId, RoomId};
use atreon_instance::{Config, InstanceLock, ManagedRoot};
use atreon_store::Store;
use atreon_workspace::{Git, MemberRequest, Workspace};
use tempfile::TempDir;

pub struct Fixture {
    pub tmp: TempDir,
    pub config: Config,
    pub ws: Option<Workspace>,
}

/// Runs git with a fixed identity and returns trimmed stdout; panics on failure.
pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "advice.detachedHead=false",
        ])
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} in {} failed: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Runs git and returns whether it succeeded, without panicking.
pub fn git_ok(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args)
        .output()
        .expect("run git")
        .status
        .success()
}

pub fn repo(id: &str) -> RepoId {
    RepoId::new(id).unwrap()
}

pub fn member(id: &str, base_ref: &str) -> MemberRequest {
    MemberRequest {
        repo_id: repo(id),
        base_ref: base_ref.to_owned(),
    }
}

impl Fixture {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let config = Config::generate(
            InstanceName::new("dev").unwrap(),
            7401,
            tmp.path().join("root"),
            vec![],
        )
        .unwrap();
        let root = ManagedRoot::create(&config).unwrap();
        {
            let mut store = Store::create(&root.database_path()).unwrap();
            store
                .bind_instance(config.instance.id, &config.instance.name)
                .unwrap();
        }
        let mut fixture = Self {
            tmp,
            config,
            ws: None,
        };
        fixture.ws = Some(fixture.open());
        fixture
    }

    /// Opens the workspace as a fresh process would.
    fn open(&self) -> Workspace {
        let root = ManagedRoot::open(&self.config).unwrap();
        // Tests run in parallel threads. A `git` child spawned by another
        // test briefly inherits a copy of every open descriptor between
        // fork and exec, including the lock file, so a just-released lock
        // can look held for a moment. Retry briefly instead of failing.
        let mut attempts = 0;
        let lock = loop {
            match InstanceLock::acquire(&root) {
                Ok(lock) => break lock,
                Err(atreon_instance::InstanceError::AlreadyLocked(_)) if attempts < 100 => {
                    attempts += 1;
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(e) => panic!("{e}"),
            }
        };
        let store = Store::open_existing(&root.database_path()).unwrap();
        Workspace::new(root, store, Git::discover().unwrap(), lock)
    }

    /// Simulates a process restart: drops the workspace (releasing the
    /// lock) and opens it again.
    pub fn restart(&mut self) {
        self.ws = None;
        self.ws = Some(self.open());
    }

    pub fn ws(&mut self) -> &mut Workspace {
        self.ws.as_mut().unwrap()
    }

    pub fn db_path(&self) -> PathBuf {
        self.tmp.path().join("root/data/manager.db")
    }

    /// A second, raw connection used to simulate interrupted operations.
    pub fn raw_db(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.db_path()).unwrap()
    }

    /// Creates a local origin repository with one commit on `main` and a
    /// `.gitignore` that ignores `node_modules/`.
    pub fn origin(&self, name: &str) -> PathBuf {
        let path = self.tmp.path().join("origins").join(name);
        fs::create_dir_all(&path).unwrap();
        git(&path, &["init", "-q", "-b", "main"]);
        fs::write(path.join("README.md"), format!("# {name}\n")).unwrap();
        fs::write(path.join(".gitignore"), "node_modules/\n").unwrap();
        git(&path, &["add", "."]);
        git(&path, &["commit", "-q", "-m", "initial"]);
        path
    }

    /// Creates an origin and clones it into the catalog.
    pub fn add_repo(&mut self, name: &str) -> RepoId {
        let origin = self.origin(name);
        let id = repo(name);
        self.ws()
            .clone_repository(id.clone(), origin.to_str().unwrap(), false)
            .unwrap();
        id
    }

    pub fn base_path(&mut self, name: &str) -> PathBuf {
        let id = repo(name);
        self.ws().repository_path(&id)
    }

    pub fn wt(&mut self, room: RoomId, name: &str) -> PathBuf {
        let id = repo(name);
        self.ws().worktree_path(room, &id)
    }
}
