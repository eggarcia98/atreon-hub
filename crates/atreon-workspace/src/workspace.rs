//! Workspace operations: catalog, room provisioning, close/reopen, release
//! and startup reconciliation.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use atreon_core::RoomKind;
use atreon_core::{OperationKind, RepoId, RepoState, RoomEvent, RoomId, RoomState, WorktreeState};
use atreon_findings::{RoomFiles, ScriptSheets};
use atreon_instance::{InstanceLock, ManagedRoot};
use atreon_store::{
    MemberRecord, NewMember, NewRoom, OperationId, RepositoryRecord, RoomRecord, Store,
};

use crate::fsops;
use crate::release::{DeletePlan, DiscardPlan, ReleasePlan, check_worktree};
use crate::{Git, WorkspaceError, WorktreeEntry, script_fingerprint};

/// Maximum room title length, in characters.
const MAX_TITLE_CHARS: usize = 200;
/// Maximum base ref length, in bytes.
const MAX_REF_LEN: usize = 255;
/// Maximum remote URL length, in bytes.
const MAX_URL_LEN: usize = 2048;

/// What to create: the room's name, kind and, optionally, its ID and
/// branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomRequest {
    /// An explicit ID; the next free one in the sequence when `None`.
    pub id: Option<RoomId>,
    pub title: String,
    pub kind: RoomKind,
    /// The branch every worktree gets; `<kind prefix>/<title slug>` when
    /// `None`.
    pub branch: Option<String>,
    /// Work on `branch` as it already is instead of creating it: each
    /// worktree checks out the local branch, or creates it from
    /// `origin/<branch>` when only the remote has it. Member base refs are
    /// ignored. Requires `branch`.
    pub existing_branch: bool,
    /// A pre-room: each worktree is on a detached HEAD at its base commit
    /// and no branch is created. `branch` and `existing_branch` must be
    /// unset.
    pub pre_room: bool,
}

impl RoomRequest {
    /// A feature room with the next free ID and the default branch.
    pub fn titled(title: &str) -> Self {
        Self {
            id: None,
            title: title.to_owned(),
            kind: RoomKind::Feature,
            branch: None,
            existing_branch: false,
            pre_room: false,
        }
    }

    /// A pre-room with the next free ID.
    pub fn pre_room(title: &str) -> Self {
        Self {
            pre_room: true,
            ..Self::titled(title)
        }
    }
}

/// A repository and base ref requested for a new room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberRequest {
    pub repo_id: RepoId,
    pub base_ref: String,
}

/// What startup reconciliation changed, as human-readable lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    pub actions: Vec<String>,
}

/// Exclusive handle on one instance's catalog and room directories.
///
/// Holds the instance lock for its whole lifetime.
#[derive(Debug)]
pub struct Workspace {
    root: ManagedRoot,
    store: Store,
    git: Git,
    _lock: InstanceLock,
}

fn has_control_chars(s: &str) -> bool {
    s.chars().any(char::is_control)
}

fn validate_title(title: &str) -> Result<String, WorkspaceError> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS || has_control_chars(title) {
        return Err(WorkspaceError::InvalidInput(format!(
            "room title must be 1-{MAX_TITLE_CHARS} characters without control characters"
        )));
    }
    Ok(title.to_owned())
}

pub(crate) fn validate_ref(base_ref: &str) -> Result<(), WorkspaceError> {
    if base_ref.is_empty()
        || base_ref.len() > MAX_REF_LEN
        || base_ref.starts_with('-')
        || base_ref
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(WorkspaceError::InvalidInput(format!(
            "invalid base ref {base_ref:?}"
        )));
    }
    Ok(())
}

fn validate_url(url: &str) -> Result<(), WorkspaceError> {
    if url.is_empty() || url.len() > MAX_URL_LEN || url.starts_with('-') || has_control_chars(url) {
        return Err(WorkspaceError::InvalidInput(format!(
            "invalid remote URL {url:?}"
        )));
    }
    Ok(())
}

impl Workspace {
    /// Wraps an opened instance. The caller has validated the root,
    /// acquired the lock and verified the database's instance identity.
    pub fn new(root: ManagedRoot, store: Store, git: Git, lock: InstanceLock) -> Self {
        Self {
            root,
            store,
            git,
            _lock: lock,
        }
    }

    pub fn root(&self) -> &ManagedRoot {
        &self.root
    }

    pub fn store_mut(&mut self) -> &mut Store {
        &mut self.store
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn git(&self) -> &Git {
        &self.git
    }

    /// `<root>/repositories/<repo>`: the base checkout.
    pub fn repository_path(&self, repo: &RepoId) -> PathBuf {
        self.root.repositories_dir().join(repo.as_str())
    }

    /// `<root>/rooms/<room folder>`: named after the title for new rooms,
    /// `room-<id>` for older ones (see [`RoomRecord::dir`]).
    pub fn room_dir(&self, room: RoomId) -> PathBuf {
        let name = self
            .store
            .room_dir_name(room)
            .unwrap_or_else(|_| room.dir_name());
        self.root.rooms_dir().join(name)
    }

    /// The room whose folder under `<root>/rooms` is `dir`.
    pub fn room_by_dir(&self, dir: &str) -> Result<Option<RoomId>, WorkspaceError> {
        Ok(self.store.room_by_dir(dir)?)
    }

    /// A free folder name for a new room: the title in kebab case (with
    /// the chosen ID in front), then `-2`, `-3`… while it is taken by
    /// another room or anything on disk. `None` falls back to `room-<id>`.
    fn new_room_dir(
        &self,
        title: &str,
        id: Option<RoomId>,
    ) -> Result<Option<String>, WorkspaceError> {
        let Some(base) = atreon_core::room_dir_slug(title, id) else {
            return Ok(None);
        };
        for n in 1..=100u32 {
            let name = if n == 1 {
                base.clone()
            } else {
                format!("{base}-{n}")
            };
            if self.store.room_by_dir(&name)?.is_none()
                && !fsops::exists(&self.root.rooms_dir().join(&name))?
            {
                return Ok(Some(name));
            }
        }
        Ok(None)
    }

    /// `<root>/rooms/<room folder>/<repo>`: a room worktree.
    pub fn worktree_path(&self, room: RoomId, repo: &RepoId) -> PathBuf {
        self.room_dir(room).join(repo.as_str())
    }

    /// `<root>/rooms/<room folder>/.atreon`.
    pub fn private_dir(&self, room: RoomId) -> PathBuf {
        self.room_dir(room).join(".atreon")
    }

    /// The room's findings and plan files.
    pub fn room_files(&self, room: RoomId) -> RoomFiles {
        RoomFiles::new(room, self.private_dir(room))
    }

    /// The script sheets of the repositories.
    pub fn script_sheets(&self) -> ScriptSheets {
        ScriptSheets::new(self.root.data_dir())
    }

    /// Which of the room's `repos` are due for a scripts review. A failure is
    /// reported and counts as not due: it never stops a launch.
    pub fn scripts_due(&self, room: RoomId, repos: &[RepoId]) -> Vec<RepoId> {
        let sheets = self.script_sheets();
        let is_due = |repo: &&RepoId| {
            sheets
                .due(repo, || {
                    script_fingerprint(&self.git, &self.worktree_path(room, repo))
                        .map_err(WorkspaceError::from)
                })
                .unwrap_or_else(|e| {
                    eprintln!("scripts of {repo}: {e}");
                    false
                })
        };
        repos.iter().filter(is_due).cloned().collect()
    }

    // ----- repositories ---------------------------------------------------

    /// Clones `url` into `repositories/<id>` and verifies the result.
    pub fn clone_repository(
        &mut self,
        id: RepoId,
        url: &str,
        is_frontend: bool,
    ) -> Result<RepositoryRecord, WorkspaceError> {
        validate_url(url)?;
        let path = self.repository_path(&id);
        if self.store.repository(&id)?.is_some() {
            return Err(atreon_store::StoreError::RepositoryExists(id.to_string()).into());
        }
        if fsops::exists(&path)? {
            return Err(WorkspaceError::PathExists(path));
        }
        // A sheet left by an earlier repository with this ID.
        if let Err(e) = self.script_sheets().remove(&id) {
            eprintln!("scripts of {id}: {e}");
        }
        let op = self.store.begin_clone(&id, url, is_frontend)?;
        let result = self
            .git
            .clone_repo(url, &path)
            .map_err(WorkspaceError::from)
            .and_then(|()| self.verify_clone(&path));
        match result {
            Ok(()) => self.store.finish_clone(op, &id, Ok(()))?,
            Err(e) => {
                self.store.finish_clone(op, &id, Err(&e.to_string()))?;
                return Err(e);
            }
        }
        self.store
            .repository(&id)?
            .ok_or(WorkspaceError::RepositoryNotFound(id))
    }

    /// Clones again a repository whose clone failed, optionally from a new
    /// URL (for example SSH instead of HTTPS). Anything left at its path by
    /// the failed attempt must be removed first (`remove_repository`).
    pub fn retry_clone(
        &mut self,
        id: &RepoId,
        url: Option<&str>,
    ) -> Result<RepositoryRecord, WorkspaceError> {
        if let Some(url) = url {
            validate_url(url)?;
        }
        let current = self
            .store
            .repository(id)?
            .ok_or_else(|| WorkspaceError::RepositoryNotFound(id.clone()))?;
        if current.state != RepoState::CloneFailed {
            return Err(atreon_store::StoreError::RepositoryState {
                id: id.to_string(),
                state: current.state,
                action: "only a failed clone can be retried",
            }
            .into());
        }
        let path = self.repository_path(id);
        if fsops::exists(&path)? {
            return Err(WorkspaceError::PathExists(path));
        }
        let op = self.store.begin_retry_clone(id, url)?;
        let record = self
            .store
            .repository(id)?
            .ok_or_else(|| WorkspaceError::RepositoryNotFound(id.clone()))?;
        let result = self
            .git
            .clone_repo(&record.remote_url, &path)
            .map_err(WorkspaceError::from)
            .and_then(|()| self.verify_clone(&path));
        match result {
            Ok(()) => self.store.finish_clone(op, id, Ok(()))?,
            Err(e) => {
                self.store.finish_clone(op, id, Err(&e.to_string()))?;
                return Err(e);
            }
        }
        self.store
            .repository(id)?
            .ok_or_else(|| WorkspaceError::RepositoryNotFound(id.clone()))
    }

    /// Removes a repository from the catalog and deletes its base checkout
    /// (`repositories/<id>`), including whatever a failed clone left there.
    /// Refused while any room or session refers to it, so no room branch or
    /// worktree is ever lost.
    pub fn remove_repository(&mut self, id: &RepoId) -> Result<(), WorkspaceError> {
        let path = self.repository_path(id);
        self.store.remove_repository(id)?;
        if fsops::exists(&path)? {
            let meta =
                std::fs::symlink_metadata(&path).map_err(|e| WorkspaceError::io(&path, e))?;
            if !meta.file_type().is_dir() {
                return Err(WorkspaceError::PathExists(path));
            }
            std::fs::remove_dir_all(&path).map_err(|e| WorkspaceError::io(&path, e))?;
        }
        // The repository is gone either way; cloning the ID again retries.
        if let Err(e) = self.script_sheets().remove(id) {
            eprintln!("scripts of {id}: {e}");
        }
        Ok(())
    }

    /// Confirms `path` is a normal (non-bare) repository with its own object
    /// store and no alternates.
    pub(crate) fn verify_clone(&self, path: &Path) -> Result<(), WorkspaceError> {
        let git_dir = self.git.git_dir(path)?;
        if git_dir != path.join(".git") {
            return Err(WorkspaceError::Unexpected(format!(
                "{} has an unexpected Git directory {}",
                path.display(),
                git_dir.display()
            )));
        }
        if self
            .git
            .text(Some(path), &["rev-parse", "--is-bare-repository"])?
            != "false"
        {
            return Err(WorkspaceError::Unexpected(format!(
                "{} is a bare repository",
                path.display()
            )));
        }
        if fsops::exists(&git_dir.join("objects/info/alternates"))? {
            return Err(WorkspaceError::Unexpected(format!(
                "{} uses Git alternates, which are not allowed",
                path.display()
            )));
        }
        Ok(())
    }

    pub(crate) fn ready_repository(&self, id: &RepoId) -> Result<RepositoryRecord, WorkspaceError> {
        let repo = self
            .store
            .repository(id)?
            .ok_or_else(|| WorkspaceError::RepositoryNotFound(id.clone()))?;
        if repo.state != RepoState::Ready {
            return Err(WorkspaceError::RepositoryNotReady {
                id: id.clone(),
                state: repo.state,
            });
        }
        Ok(repo)
    }

    /// Fetches `origin` in a ready repository. Never pulls or changes the
    /// base checkout's files or branch.
    pub fn fetch_repository(&mut self, id: &RepoId) -> Result<(), WorkspaceError> {
        self.ready_repository(id)?;
        let path = self.repository_path(id);
        self.git
            .output(Some(&path), &["fetch", "--quiet", "origin"])
            .map(drop)
            .map_err(Into::into)
    }

    /// The branches a room could continue in `id`: local branches and
    /// `origin/*` remote-tracking branches, merged by name and sorted. A
    /// branch checked out in a worktree is marked `in_use`. Reads only what
    /// the clone already has; fetch first to see new remote branches.
    pub fn branches(&self, id: &RepoId) -> Result<Vec<BranchInfo>, WorkspaceError> {
        self.ready_repository(id)?;
        let path = self.repository_path(id);
        let refs = self.git.nul_list(
            &path,
            &[
                "for-each-ref",
                "--format=%(refname)%00",
                "refs/heads",
                "refs/remotes/origin",
            ],
        )?;
        let mut map: std::collections::BTreeMap<String, BranchInfo> = Default::default();
        for r in refs {
            let r = r.to_string_lossy();
            let r = r.trim();
            let (name, local) = if let Some(n) = r.strip_prefix("refs/heads/") {
                (n, true)
            } else if let Some(n) = r.strip_prefix("refs/remotes/origin/") {
                (n, false)
            } else {
                continue;
            };
            if name.is_empty() || (!local && name == "HEAD") {
                continue;
            }
            let entry = map.entry(name.to_owned()).or_insert_with(|| BranchInfo {
                name: name.to_owned(),
                local: false,
                remote: false,
                in_use: false,
            });
            if local {
                entry.local = true;
            } else {
                entry.remote = true;
            }
        }
        for w in self.git.worktrees(&path)? {
            if let Some(b) = w
                .branch
                .as_deref()
                .and_then(|b| b.strip_prefix("refs/heads/"))
                && let Some(entry) = map.get_mut(b)
            {
                entry.in_use = true;
            }
        }
        Ok(map.into_values().collect())
    }

    /// The preferred base for new rooms, falling back to the remote's
    /// default branch (`origin/HEAD`, such as `origin/main` or
    /// `origin/master`), if the clone records one.
    pub fn default_base(&self, repo: &RepoId) -> Result<Option<String>, WorkspaceError> {
        if let Some(base) = self.store.preferred_base(repo)? {
            return Ok(Some(base));
        }
        Ok(self.git.default_branch(&self.repository_path(repo))?)
    }

    /// All repositories in the catalog.
    pub fn repositories(&self) -> Result<Vec<RepositoryRecord>, WorkspaceError> {
        Ok(self.store.repositories()?)
    }

    // ----- rooms ----------------------------------------------------------

    /// One room.
    pub fn room(&self, id: RoomId) -> Result<RoomRecord, WorkspaceError> {
        self.store.room(id)?.ok_or(WorkspaceError::RoomNotFound(id))
    }

    /// All rooms, newest first.
    pub fn rooms(&self) -> Result<Vec<RoomRecord>, WorkspaceError> {
        Ok(self.store.rooms()?)
    }

    /// Creates a room with one worktree per requested repository.
    ///
    /// Base refs are resolved to commits before anything is written. On a
    /// provisioning failure the room is kept as `provision_failed` and the
    /// error names it.
    pub fn create_room(
        &mut self,
        title: &str,
        members: &[MemberRequest],
    ) -> Result<RoomRecord, WorkspaceError> {
        self.create_room_with(&RoomRequest::titled(title), members)
    }

    /// Creates and provisions a room as `request` describes. The ID, room
    /// directory and branch are checked before anything is recorded, so a
    /// conflict never leaves a half-created room.
    pub fn create_room_with(
        &mut self,
        request: &RoomRequest,
        members: &[MemberRequest],
    ) -> Result<RoomRecord, WorkspaceError> {
        let title = validate_title(&request.title)?;
        if let Some(id) = request.id {
            if self.store.room(id)?.is_some() {
                return Err(atreon_store::StoreError::RoomExists(id).into());
            }
            let dir = self.root.rooms_dir().join(id.dir_name());
            if fsops::exists(&dir)? {
                return Err(WorkspaceError::PathExists(dir));
            }
        }
        // The branch is known up front unless it falls back to an ID that
        // is only assigned when the room is recorded. A pre-room has none.
        let branch = match request.branch.as_deref().map(str::trim) {
            branch if request.pre_room => {
                if branch.is_some_and(|b| !b.is_empty()) || request.existing_branch {
                    return Err(WorkspaceError::InvalidInput(
                        "a pre-room has no branch; its worktrees start at the base commit".into(),
                    ));
                }
                None
            }
            Some(branch) if !branch.is_empty() => Some(branch.to_owned()),
            _ if request.existing_branch => {
                return Err(WorkspaceError::InvalidInput(
                    "name the existing branch to start the room from".into(),
                ));
            }
            _ => request.kind.default_branch(&title, request.id),
        };
        if let Some(branch) = &branch
            && (branch.len() > MAX_REF_LEN || !self.git.valid_branch_name(branch)?)
        {
            return Err(WorkspaceError::InvalidInput(format!(
                "invalid branch name {branch:?}"
            )));
        }
        if members.is_empty() {
            return Err(WorkspaceError::InvalidInput(
                "a room needs at least one repository".into(),
            ));
        }
        let mut resolved = Vec::with_capacity(members.len());
        for (i, member) in members.iter().enumerate() {
            if members[..i].iter().any(|m| m.repo_id == member.repo_id) {
                return Err(WorkspaceError::InvalidInput(format!(
                    "repository {} is listed more than once",
                    member.repo_id
                )));
            }
            self.ready_repository(&member.repo_id)?;
            let repo_path = self.repository_path(&member.repo_id);
            let base_ref = match &branch {
                Some(branch) if request.existing_branch => {
                    self.existing_base(&member.repo_id, branch)?
                }
                Some(branch) if self.git.branch_exists(&repo_path, branch)? => {
                    return Err(WorkspaceError::BranchExists {
                        repo: member.repo_id.clone(),
                        branch: branch.clone(),
                    });
                }
                _ => member.base_ref.clone(),
            };
            validate_ref(&base_ref)?;
            let commit = self
                .git
                .resolve_commit(&repo_path, &base_ref)?
                .ok_or_else(|| WorkspaceError::BaseRefNotFound {
                    repo: member.repo_id.clone(),
                    base_ref: base_ref.clone(),
                })?;
            resolved.push(NewMember {
                repo_id: member.repo_id.clone(),
                base_ref,
                base_commit: commit,
            });
        }
        // Pre-room folders start with `pre-`, so they stand apart on disk.
        let dir = if request.pre_room {
            self.new_room_dir(&format!("pre {title}"), request.id)?
        } else {
            self.new_room_dir(&title, request.id)?
        };
        let new = NewRoom {
            id: request.id,
            title: &title,
            kind: request.kind,
            branch: branch.as_deref(),
            dir: dir.as_deref(),
            pre_room: request.pre_room,
        };
        let (room, op) = self.store.create_room(&new, &resolved)?;
        self.provision(room, op, true)
    }

    /// The base ref of a room started from the existing `branch` of `repo`:
    /// the local branch when there is one, otherwise `origin/<branch>`.
    /// The branch must not be checked out in another worktree.
    fn existing_base(&self, repo: &RepoId, branch: &str) -> Result<String, WorkspaceError> {
        let repo_path = self.repository_path(repo);
        if self.git.branch_exists(&repo_path, branch)? {
            self.ensure_branch_free(repo, branch)?;
            return Ok(format!("refs/heads/{branch}"));
        }
        let remote = format!("origin/{branch}");
        if self
            .git
            .resolve_commit(&repo_path, &format!("refs/remotes/{remote}"))?
            .is_some()
        {
            return Ok(remote);
        }
        Err(WorkspaceError::BranchNotFound {
            repo: repo.clone(),
            branch: branch.to_owned(),
        })
    }

    /// Fails when `branch` is checked out in any worktree of `repo`, the
    /// base checkout included: Git allows a branch in one worktree only.
    fn ensure_branch_free(&self, repo: &RepoId, branch: &str) -> Result<(), WorkspaceError> {
        let full = format!("refs/heads/{branch}");
        let worktrees = self.git.worktrees(&self.repository_path(repo))?;
        match worktrees
            .into_iter()
            .find(|w| w.branch.as_deref() == Some(full.as_str()))
        {
            Some(w) => Err(WorkspaceError::BranchInUse {
                repo: repo.clone(),
                branch: branch.to_owned(),
                path: w.path,
            }),
            None => Ok(()),
        }
    }

    /// Retries a `provision_failed` room, creating only missing worktrees.
    pub fn retry_provision(&mut self, room: RoomId) -> Result<RoomRecord, WorkspaceError> {
        let record = self.room(room)?;
        if record.state != RoomState::ProvisionFailed {
            return Err(WorkspaceError::InvalidRoomState {
                room,
                state: record.state,
                action: "retry provisioning",
            });
        }
        self.store
            .apply_room_event(room, RoomEvent::RetryProvision, None)?;
        let op = self
            .store
            .begin_operation(OperationKind::Provision, Some(room), None)?;
        self.provision(room, op, false)
    }

    fn provision(
        &mut self,
        room: RoomId,
        op: OperationId,
        fresh: bool,
    ) -> Result<RoomRecord, WorkspaceError> {
        match self.provision_steps(room, fresh) {
            Ok(()) => {
                self.store
                    .apply_room_event(room, RoomEvent::ProvisionSucceeded, None)?;
                self.store.finish_operation(op, Ok(()))?;
                self.room(room)
            }
            Err(e) => {
                let message = e.to_string();
                self.store
                    .apply_room_event(room, RoomEvent::ProvisionFailed, Some(&message))?;
                self.store.finish_operation(op, Err(&message))?;
                Err(WorkspaceError::ProvisionFailed { room, message })
            }
        }
    }

    fn provision_steps(&mut self, room: RoomId, fresh: bool) -> Result<(), WorkspaceError> {
        let record = self.room(room)?;
        self.prepare_room_dir(&record, fresh)?;
        for member in &record.members {
            match member.state {
                WorktreeState::Created => self.verify_member(room, member, true)?,
                WorktreeState::Pending => self.create_member(room, member)?,
                WorktreeState::Removing | WorktreeState::Removed => {
                    return Err(WorkspaceError::Unexpected(format!(
                        "worktree for {} is {}; cannot provision it",
                        member.repo_id, member.state
                    )));
                }
            }
        }
        Ok(())
    }

    /// Creates the room directory and `.atreon/` with its initial files.
    ///
    /// A fresh room directory must not exist. On retry, an existing room
    /// directory is only accepted if it already contains `.atreon/`,
    /// which proves the manager created it.
    fn prepare_room_dir(&self, record: &RoomRecord, fresh: bool) -> Result<(), WorkspaceError> {
        let dir = self.room_dir(record.id);
        let private = self.private_dir(record.id);
        if fresh || !fsops::exists(&dir)? {
            fsops::create_private_dir(&dir)?;
        } else if !fsops::exists(&private)? {
            return Err(WorkspaceError::PathExists(dir));
        }
        fsops::ensure_private_dir(&private)?;
        fsops::ensure_private_dir(&private.join("findings"))?;
        // Created last: its presence marks the room directory complete.
        fsops::ensure_private_dir(&private.join("sessions"))?;
        Ok(())
    }

    fn create_member(&mut self, room: RoomId, member: &MemberRecord) -> Result<(), WorkspaceError> {
        let repo_path = self.repository_path(&member.repo_id);
        let path = self.worktree_path(room, &member.repo_id);

        // A previous attempt may have created the worktree before it could
        // record success; adopt it only if it is exactly what we create.
        if self.registered(&repo_path, &path)?.is_some() {
            self.verify_member(room, member, true)?;
            self.store
                .set_worktree_state(room, &member.repo_id, WorktreeState::Created)?;
            return Ok(());
        }
        if fsops::exists(&path)? {
            return Err(WorkspaceError::PathExists(path));
        }
        let Some(branch) = &member.branch else {
            // A pre-room: a detached HEAD at the base commit, no branch.
            let args: [&OsStr; 6] = [
                "worktree".as_ref(),
                "add".as_ref(),
                "--quiet".as_ref(),
                "--detach".as_ref(),
                path.as_os_str(),
                member.base_commit.as_ref(),
            ];
            self.git.output(Some(&repo_path), &args)?;
            self.verify_member(room, member, true)?;
            self.store
                .set_worktree_state(room, &member.repo_id, WorktreeState::Created)?;
            return Ok(());
        };
        if self.git.branch_exists(&repo_path, branch)? {
            // An existing branch is checked out as it is only when the room
            // was started from it and it has not moved since. Anything else
            // could be someone else's work.
            let local = format!("refs/heads/{branch}");
            let tip = self.git.resolve_commit(&repo_path, &local)?;
            if member.base_ref != local || tip.as_deref() != Some(member.base_commit.as_str()) {
                return Err(WorkspaceError::BranchExists {
                    repo: member.repo_id.clone(),
                    branch: branch.clone(),
                });
            }
            self.ensure_branch_free(&member.repo_id, branch)?;
            let args: [&OsStr; 5] = [
                "worktree".as_ref(),
                "add".as_ref(),
                "--quiet".as_ref(),
                path.as_os_str(),
                branch.as_ref(),
            ];
            self.git.output(Some(&repo_path), &args)?;
        } else {
            let args: [&OsStr; 7] = [
                "worktree".as_ref(),
                "add".as_ref(),
                "--quiet".as_ref(),
                "-b".as_ref(),
                branch.as_ref(),
                path.as_os_str(),
                member.base_commit.as_ref(),
            ];
            self.git.output(Some(&repo_path), &args)?;
            // A room started from `origin/<branch>` pushes back to it.
            if member.base_ref == format!("origin/{branch}") {
                let upstream = format!("--set-upstream-to=origin/{branch}");
                self.git.output(
                    Some(&path),
                    &["branch", "--quiet", upstream.as_str(), branch.as_str()],
                )?;
            }
        }
        self.verify_member(room, member, true)?;
        self.store
            .set_worktree_state(room, &member.repo_id, WorktreeState::Created)?;
        Ok(())
    }

    /// Git's entry for `path` in `repo_path`'s worktree list.
    fn registered(
        &self,
        repo_path: &Path,
        path: &Path,
    ) -> Result<Option<WorktreeEntry>, WorkspaceError> {
        Ok(self
            .git
            .worktrees(repo_path)?
            .into_iter()
            .find(|e| e.path == path))
    }

    /// Confirms a member's worktree is registered and present. With
    /// `require_room_branch`, it must also be on the room branch (only
    /// right after creation; agents may switch branches later).
    fn verify_member(
        &self,
        room: RoomId,
        member: &MemberRecord,
        require_room_branch: bool,
    ) -> Result<(), WorkspaceError> {
        let repo_path = self.repository_path(&member.repo_id);
        let path = self.worktree_path(room, &member.repo_id);
        let entry = self.registered(&repo_path, &path)?.ok_or_else(|| {
            WorkspaceError::Unexpected(format!(
                "{} is not registered as a worktree of {}",
                path.display(),
                member.repo_id
            ))
        })?;
        if entry.prunable || !fsops::exists(&path.join(".git"))? {
            return Err(WorkspaceError::Unexpected(format!(
                "worktree {} is missing on disk",
                path.display()
            )));
        }
        if !require_room_branch {
            return Ok(());
        }
        match &member.branch {
            Some(branch) => {
                let expected = format!("refs/heads/{branch}");
                if entry.branch.as_deref() != Some(expected.as_str()) {
                    return Err(WorkspaceError::Unexpected(format!(
                        "worktree {} is not on branch {branch}",
                        path.display()
                    )));
                }
            }
            None => {
                if !entry.detached || entry.head.as_deref() != Some(member.base_commit.as_str()) {
                    return Err(WorkspaceError::Unexpected(format!(
                        "worktree {} is not detached at {}",
                        path.display(),
                        member.base_commit
                    )));
                }
            }
        }
        Ok(())
    }

    /// The directory an agent for `room` must start in: the verified room
    /// worktree of `anchor`. Requires a ready room. Never the room root or a
    /// base checkout.
    pub fn launch_dir(&self, room: RoomId, anchor: &RepoId) -> Result<PathBuf, WorkspaceError> {
        let record = self.room(room)?;
        if !record.state.allows_launch() {
            return Err(WorkspaceError::InvalidRoomState {
                room,
                state: record.state,
                action: "launch an agent",
            });
        }
        let member = record
            .members
            .iter()
            .find(|m| &m.repo_id == anchor)
            .ok_or_else(|| {
                WorkspaceError::InvalidInput(format!(
                    "repository {anchor} is not part of room {room}"
                ))
            })?;
        self.verify_member(room, member, false)?;
        Ok(self.worktree_path(room, anchor))
    }

    /// Closes a ready room. Worktrees and files are kept.
    pub fn close_room(&mut self, room: RoomId) -> Result<RoomRecord, WorkspaceError> {
        let record = self.room(room)?;
        refuse_pre_room(&record, "close")?;
        if record.state != RoomState::Ready {
            return Err(WorkspaceError::InvalidRoomState {
                room,
                state: record.state,
                action: "close",
            });
        }
        if let Some(run) = self.store.any_active_run(room)? {
            return Err(WorkspaceError::ActiveRun { room, run });
        }
        self.store.apply_room_event(room, RoomEvent::Close, None)?;
        self.room(room)
    }

    /// Reopens a closed room whose worktrees are all present.
    pub fn reopen_room(&mut self, room: RoomId) -> Result<RoomRecord, WorkspaceError> {
        let record = self.room(room)?;
        refuse_pre_room(&record, "reopen")?;
        if record.state != RoomState::Closed {
            return Err(WorkspaceError::InvalidRoomState {
                room,
                state: record.state,
                action: "reopen",
            });
        }
        for member in &record.members {
            if member.state != WorktreeState::Created {
                return Err(WorkspaceError::Unexpected(format!(
                    "room {room} cannot be reopened: worktree for {} is {}",
                    member.repo_id, member.state
                )));
            }
            self.verify_member(room, member, false)?;
        }
        self.store.apply_room_event(room, RoomEvent::Reopen, None)?;
        self.room(room)
    }

    // ----- release --------------------------------------------------------

    /// Checks every worktree a release would remove, without changing
    /// anything.
    pub fn plan_release(&self, room: RoomId) -> Result<ReleasePlan, WorkspaceError> {
        let record = self.room(room)?;
        refuse_pre_room(&record, "release")?;
        if !record.state.allows_release() {
            return Err(WorkspaceError::InvalidRoomState {
                room,
                state: record.state,
                action: "release",
            });
        }
        let mut worktrees = Vec::new();
        for member in &record.members {
            if let Some(check) = self.check_member(room, member)? {
                worktrees.push(check);
            }
        }
        Ok(ReleasePlan { room, worktrees })
    }

    /// Everything deleting `room` would remove, and what blocks it. Changes
    /// nothing.
    pub fn plan_delete(&self, room: RoomId) -> Result<DeletePlan, WorkspaceError> {
        let record = self.room(room)?;
        refuse_pre_room(&record, "delete")?;
        let mut worktrees = Vec::new();
        for member in &record.members {
            if let Some(check) = self.check_member(room, member)? {
                worktrees.push(check);
            }
        }
        let unexpected = self.unexpected_entries(&record)?;
        Ok(DeletePlan {
            room,
            release: ReleasePlan { room, worktrees },
            active_run: self.store.any_active_run(room)?,
            unexpected,
            provisioning: record.state == RoomState::Provisioning,
        })
    }

    /// Deletes a room: closes it if it is ready, removes its worktrees with
    /// the normal release (never forced), deletes its directory (findings,
    /// handoff, terminal logs) and its records (sessions, runs). Branches,
    /// base checkouts and the tools' own conversation history are kept.
    /// Nothing changes when any check blocks.
    pub fn delete_room(&mut self, room: RoomId) -> Result<(), WorkspaceError> {
        let plan = self.plan_delete(room)?;
        if plan.is_blocked() {
            return Err(WorkspaceError::DeleteBlocked {
                room,
                reasons: plan.describe_blockers(),
            });
        }
        let record = self.room(room)?;
        if record.state == RoomState::Ready {
            self.store.apply_room_event(room, RoomEvent::Close, None)?;
        }
        if self.room(room)?.state.allows_release() {
            self.release_room(room)?;
        }
        let dir = self.root.rooms_dir().join(&record.dir);
        if fsops::exists(&dir)? {
            // After the release only `.atreon/` may remain; anything else
            // that appeared meanwhile stops the deletion.
            let entries = std::fs::read_dir(&dir).map_err(|e| WorkspaceError::io(&dir, e))?;
            for entry in entries {
                let entry = entry.map_err(|e| WorkspaceError::io(&dir, e))?;
                if entry.file_name() != ".atreon" {
                    return Err(WorkspaceError::PathExists(entry.path()));
                }
            }
            std::fs::remove_dir_all(&dir).map_err(|e| WorkspaceError::io(&dir, e))?;
        }
        self.store.delete_room(room)?;
        Ok(())
    }

    /// Entries of a room directory other than `.atreon/` and the room's
    /// worktree directories.
    fn unexpected_entries(&self, record: &RoomRecord) -> Result<Vec<PathBuf>, WorkspaceError> {
        let dir = self.room_dir(record.id);
        let mut unexpected = Vec::new();
        if fsops::exists(&dir)? {
            let entries = std::fs::read_dir(&dir).map_err(|e| WorkspaceError::io(&dir, e))?;
            for entry in entries {
                let entry = entry.map_err(|e| WorkspaceError::io(&dir, e))?;
                let name = entry.file_name();
                let known = name == ".atreon"
                    || record
                        .members
                        .iter()
                        .any(|m| name.as_os_str() == OsStr::new(m.repo_id.as_str()));
                if !known {
                    unexpected.push(entry.path());
                }
            }
        }
        Ok(unexpected)
    }

    // ----- pre-rooms ------------------------------------------------------

    /// Everything discarding a pre-room would delete, and what blocks it.
    /// Changes nothing.
    pub fn plan_discard(&self, room: RoomId) -> Result<DiscardPlan, WorkspaceError> {
        let record = self.room(room)?;
        if !record.pre_room {
            return Err(WorkspaceError::NotPreRoom(room));
        }
        let mut worktrees = Vec::new();
        for member in &record.members {
            if let Some(mut check) = self.check_member(room, member)? {
                // Still at the base commit: nothing of the pre-room's own
                // would be lost, even when no local branch contains it.
                check.blockers.retain(|b| {
                    !matches!(b, crate::Blocker::DetachedUnreachable(head)
                        if *head == member.base_commit)
                });
                worktrees.push(check);
            }
        }
        Ok(DiscardPlan {
            room,
            worktrees,
            active_run: self.store.any_active_run(room)?,
            unexpected: self.unexpected_entries(&record)?,
            provisioning: record.state == RoomState::Provisioning,
        })
    }

    /// Discards a pre-room: removes its worktrees with `git worktree remove
    /// --force`, whatever changes or commits they hold (the owner's
    /// exception to the release rule, for pre-rooms only), then deletes its
    /// directory and records. Branches and base checkouts are kept. Blocked
    /// by an active run or console, an unfinished creation, and any path
    /// that is not the worktree the hub created.
    ///
    /// The removals are journaled like a release, so an interrupted discard
    /// is reconciled on startup and can be repeated.
    pub fn discard_pre_room(&mut self, room: RoomId) -> Result<(), WorkspaceError> {
        let plan = self.plan_discard(room)?;
        if plan.is_blocked() {
            return Err(WorkspaceError::DiscardBlocked {
                room,
                reasons: plan.describe_blockers(),
            });
        }
        let record = self.room(room)?;
        if record.state == RoomState::Ready {
            self.store.apply_room_event(room, RoomEvent::Close, None)?;
        }
        if self.room(room)?.state.allows_release() {
            let op = self
                .store
                .begin_operation(OperationKind::Release, Some(room), None)?;
            match self.discard_steps(room) {
                Ok(()) => {
                    self.store
                        .apply_room_event(room, RoomEvent::ReleaseCompleted, None)?;
                    self.store.finish_operation(op, Ok(()))?;
                }
                Err(e) => {
                    let message = e.to_string();
                    self.store.set_room_error(room, Some(&message))?;
                    self.store.finish_operation(op, Err(&message))?;
                    return Err(e);
                }
            }
        }
        let dir = self.root.rooms_dir().join(&record.dir);
        if fsops::exists(&dir)? {
            let entries = std::fs::read_dir(&dir).map_err(|e| WorkspaceError::io(&dir, e))?;
            for entry in entries {
                let entry = entry.map_err(|e| WorkspaceError::io(&dir, e))?;
                if entry.file_name() != ".atreon" {
                    return Err(WorkspaceError::PathExists(entry.path()));
                }
            }
            std::fs::remove_dir_all(&dir).map_err(|e| WorkspaceError::io(&dir, e))?;
        }
        self.store.delete_room(room)?;
        Ok(())
    }

    fn discard_steps(&mut self, room: RoomId) -> Result<(), WorkspaceError> {
        let record = self.room(room)?;
        for member in &record.members {
            let Some(check) = self.check_member(room, member)? else {
                continue;
            };
            if check.blockers.iter().any(crate::Blocker::blocks_discard) {
                return Err(WorkspaceError::DiscardBlocked {
                    room,
                    reasons: check
                        .blockers
                        .iter()
                        .filter(|b| b.blocks_discard())
                        .map(|b| format!("  {}: {b}", member.repo_id))
                        .collect::<Vec<_>>()
                        .join("\n"),
                });
            }
            let repo_path = self.repository_path(&member.repo_id);
            let path = check.path;
            self.store
                .set_worktree_state(room, &member.repo_id, WorktreeState::Removing)?;
            let args: [&OsStr; 4] = [
                "worktree".as_ref(),
                "remove".as_ref(),
                "--force".as_ref(),
                path.as_os_str(),
            ];
            let removed = self.git.output(Some(&repo_path), &args).map(drop);
            if let Err(e) = removed {
                self.store
                    .set_worktree_state(room, &member.repo_id, WorktreeState::Created)?;
                return Err(WorkspaceError::ReleaseFailed {
                    room,
                    message: format!("{}: {e}", member.repo_id),
                });
            }
            if self.registered(&repo_path, &path)?.is_some() || fsops::exists(&path)? {
                self.store
                    .set_worktree_state(room, &member.repo_id, WorktreeState::Created)?;
                return Err(WorkspaceError::ReleaseFailed {
                    room,
                    message: format!(
                        "{}: git reported success but {} still exists",
                        member.repo_id,
                        path.display()
                    ),
                });
            }
            self.store
                .set_worktree_state(room, &member.repo_id, WorktreeState::Removed)?;
        }
        Ok(())
    }

    /// Release check for one member, or `None` if there is nothing to
    /// remove (already removed, or never created and absent).
    fn check_member(
        &self,
        room: RoomId,
        member: &MemberRecord,
    ) -> Result<Option<crate::WorktreeCheck>, WorkspaceError> {
        if member.state == WorktreeState::Removed {
            return Ok(None);
        }
        let repo_path = self.repository_path(&member.repo_id);
        let path = self.worktree_path(room, &member.repo_id);
        let registered = self.registered(&repo_path, &path)?;
        let expected = member.state != WorktreeState::Pending;
        if !expected && registered.is_none() && !fsops::exists(&path)? {
            return Ok(None);
        }
        check_worktree(
            &self.git,
            &member.repo_id,
            &repo_path,
            &path,
            registered.as_ref(),
            expected,
        )
        .map(Some)
    }

    /// Removes every remaining worktree of a closed or `provision_failed`
    /// room with normal `git worktree remove` (never `--force`).
    ///
    /// Each worktree is checked again just before its removal. If anything
    /// blocks or fails, the room keeps its state, completed removals are
    /// recorded, and a later call continues with the rest. Branches, base
    /// checkouts and `.atreon/` are never removed.
    pub fn release_room(&mut self, room: RoomId) -> Result<RoomRecord, WorkspaceError> {
        let plan = self.plan_release(room)?;
        if plan.is_blocked() {
            self.store
                .set_room_error(room, Some(&plan.describe_blockers()))?;
            return Err(WorkspaceError::ReleaseBlocked(Box::new(plan)));
        }
        let op = self
            .store
            .begin_operation(OperationKind::Release, Some(room), None)?;
        match self.release_steps(room) {
            Ok(()) => {
                self.store
                    .apply_room_event(room, RoomEvent::ReleaseCompleted, None)?;
                self.store.finish_operation(op, Ok(()))?;
                self.room(room)
            }
            Err(e) => {
                let message = e.to_string();
                self.store.set_room_error(room, Some(&message))?;
                self.store.finish_operation(op, Err(&message))?;
                Err(e)
            }
        }
    }

    fn release_steps(&mut self, room: RoomId) -> Result<(), WorkspaceError> {
        let record = self.room(room)?;
        for member in &record.members {
            let Some(check) = self.check_member(room, member)? else {
                continue;
            };
            if !check.blockers.is_empty() {
                return Err(WorkspaceError::ReleaseBlocked(Box::new(ReleasePlan {
                    room,
                    worktrees: vec![check],
                })));
            }
            let repo_path = self.repository_path(&member.repo_id);
            let path = check.path;
            self.store
                .set_worktree_state(room, &member.repo_id, WorktreeState::Removing)?;
            let args: [&OsStr; 3] = ["worktree".as_ref(), "remove".as_ref(), path.as_os_str()];
            if let Err(e) = self.git.output(Some(&repo_path), &args) {
                self.store
                    .set_worktree_state(room, &member.repo_id, WorktreeState::Created)?;
                return Err(WorkspaceError::ReleaseFailed {
                    room,
                    message: format!("{}: {e}", member.repo_id),
                });
            }
            if self.registered(&repo_path, &path)?.is_some() || fsops::exists(&path)? {
                self.store
                    .set_worktree_state(room, &member.repo_id, WorktreeState::Created)?;
                return Err(WorkspaceError::ReleaseFailed {
                    room,
                    message: format!(
                        "{}: git reported success but {} still exists",
                        member.repo_id,
                        path.display()
                    ),
                });
            }
            self.store
                .set_worktree_state(room, &member.repo_id, WorktreeState::Removed)?;
        }
        Ok(())
    }

    // ----- reconciliation -------------------------------------------------

    /// Resolves operations left `running` by an interrupted process, using
    /// actual Git and filesystem state. Never repeats a destructive step.
    pub fn reconcile(&mut self) -> Result<ReconcileReport, WorkspaceError> {
        let mut report = ReconcileReport::default();
        if let Some((old, new, origin)) = self.store.pending_repository_edit()? {
            self.recover_repository_edit(&old, &new, origin)?;
            report
                .actions
                .push(format!("Reconciled interrupted repository edit for {old}"));
        }
        for op in self.store.running_operations()? {
            match op.kind {
                OperationKind::Clone => self.reconcile_clone(op.id, op.repo_id, &mut report)?,
                OperationKind::Provision => {
                    self.reconcile_provision(op.id, op.room_id, &mut report)?
                }
                OperationKind::Release => self.reconcile_release(op.id, op.room_id, &mut report)?,
            }
        }
        Ok(report)
    }

    fn reconcile_clone(
        &mut self,
        op: OperationId,
        repo: Option<RepoId>,
        report: &mut ReconcileReport,
    ) -> Result<(), WorkspaceError> {
        let Some(repo) = repo else {
            self.store
                .finish_operation(op, Err("interrupted; no repository recorded"))?;
            return Ok(());
        };
        let path = self.repository_path(&repo);
        let message = if fsops::exists(&path)? {
            format!(
                "clone was interrupted; inspect {} before cloning again",
                path.display()
            )
        } else {
            "clone was interrupted; nothing was left on disk".to_owned()
        };
        self.store.finish_clone(op, &repo, Err(&message))?;
        report.actions.push(format!("repository {repo}: {message}"));
        Ok(())
    }

    fn reconcile_provision(
        &mut self,
        op: OperationId,
        room: Option<RoomId>,
        report: &mut ReconcileReport,
    ) -> Result<(), WorkspaceError> {
        let Some(room) = room else {
            self.store
                .finish_operation(op, Err("interrupted; no room recorded"))?;
            return Ok(());
        };
        let record = self.room(room)?;
        if record.state != RoomState::Provisioning {
            self.store.finish_operation(op, Err("interrupted"))?;
            return Ok(());
        }
        let mut complete = fsops::exists(&self.private_dir(room).join("sessions"))?;
        for member in &record.members {
            let confirmed = match member.state {
                WorktreeState::Created => self.verify_member(room, member, false).is_ok(),
                WorktreeState::Pending => {
                    let ok = self.verify_member(room, member, true).is_ok();
                    if ok {
                        self.store.set_worktree_state(
                            room,
                            &member.repo_id,
                            WorktreeState::Created,
                        )?;
                    }
                    ok
                }
                WorktreeState::Removing | WorktreeState::Removed => false,
            };
            complete &= confirmed;
        }
        if complete {
            self.store
                .apply_room_event(room, RoomEvent::ProvisionSucceeded, None)?;
            self.store.finish_operation(op, Ok(()))?;
            report.actions.push(format!(
                "room {room}: interrupted provisioning was complete; room is ready"
            ));
        } else {
            let message = "provisioning was interrupted; retry to create missing worktrees";
            self.store
                .apply_room_event(room, RoomEvent::ProvisionFailed, Some(message))?;
            self.store.finish_operation(op, Err(message))?;
            report.actions.push(format!("room {room}: {message}"));
        }
        Ok(())
    }

    fn reconcile_release(
        &mut self,
        op: OperationId,
        room: Option<RoomId>,
        report: &mut ReconcileReport,
    ) -> Result<(), WorkspaceError> {
        let Some(room) = room else {
            self.store
                .finish_operation(op, Err("interrupted; no room recorded"))?;
            return Ok(());
        };
        let record = self.room(room)?;
        for member in &record.members {
            if member.state != WorktreeState::Removing {
                continue;
            }
            let repo_path = self.repository_path(&member.repo_id);
            let path = self.worktree_path(room, &member.repo_id);
            let gone = self.registered(&repo_path, &path)?.is_none() && !fsops::exists(&path)?;
            let state = if gone {
                WorktreeState::Removed
            } else {
                WorktreeState::Created
            };
            self.store
                .set_worktree_state(room, &member.repo_id, state)?;
            report.actions.push(format!(
                "room {room}: interrupted removal of {} reconciled as {state}",
                member.repo_id
            ));
        }
        let record = self.room(room)?;
        let mut remaining = false;
        for member in &record.members {
            remaining |= self.check_member(room, member)?.is_some();
        }
        if !remaining && record.state.allows_release() {
            self.store
                .apply_room_event(room, RoomEvent::ReleaseCompleted, None)?;
            self.store.finish_operation(op, Ok(()))?;
            report.actions.push(format!(
                "room {room}: interrupted release was complete; room is released"
            ));
        } else {
            let message = if record.pre_room {
                "discard was interrupted; discard the pre-room again to continue"
            } else {
                "release was interrupted; run release again to continue"
            };
            self.store.set_room_error(room, Some(message))?;
            self.store.finish_operation(op, Err(message))?;
            report.actions.push(format!("room {room}: {message}"));
        }
        Ok(())
    }
}

/// Refuses a room action that pre-rooms replace with discard.
fn refuse_pre_room(record: &RoomRecord, action: &'static str) -> Result<(), WorkspaceError> {
    if record.pre_room {
        return Err(WorkspaceError::PreRoom {
            room: record.id,
            action,
        });
    }
    Ok(())
}

/// One branch a room could continue: see [`Workspace::branches`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchInfo {
    pub name: String,
    /// `refs/heads/<name>` exists.
    pub local: bool,
    /// `refs/remotes/origin/<name>` exists.
    pub remote: bool,
    /// Checked out in a worktree (the base checkout or a room).
    pub in_use: bool,
}
