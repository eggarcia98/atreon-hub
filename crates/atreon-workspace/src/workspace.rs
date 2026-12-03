//! Workspace operations: catalog, task provisioning, close/reopen, release
//! and startup reconciliation.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use atreon_core::TaskKind;
use atreon_core::{OperationKind, RepoId, RepoState, TaskEvent, TaskId, TaskState, WorktreeState};
use atreon_findings::TaskFiles;
use atreon_instance::{InstanceLock, ManagedRoot};
use atreon_store::{
    MemberRecord, NewMember, NewTask, OperationId, RepositoryRecord, Store, TaskRecord,
};

use crate::fsops;
use crate::release::{DeletePlan, ReleasePlan, check_worktree};
use crate::{Git, WorkspaceError, WorktreeEntry};

/// Maximum task title length, in characters.
const MAX_TITLE_CHARS: usize = 200;
/// Maximum base ref length, in bytes.
const MAX_REF_LEN: usize = 255;
/// Maximum remote URL length, in bytes.
const MAX_URL_LEN: usize = 2048;

/// What to create: the task's name, kind and, optionally, its ID and
/// branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRequest {
    /// An explicit ID; the next free one in the sequence when `None`.
    pub id: Option<TaskId>,
    pub title: String,
    pub kind: TaskKind,
    /// The branch every worktree gets; `<kind prefix>/<title slug>` when
    /// `None`.
    pub branch: Option<String>,
}

impl TaskRequest {
    /// A feature task with the next free ID and the default branch.
    pub fn titled(title: &str) -> Self {
        Self {
            id: None,
            title: title.to_owned(),
            kind: TaskKind::Feature,
            branch: None,
        }
    }
}

/// A repository and base ref requested for a new task.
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

/// Exclusive handle on one instance's catalog and task directories.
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
            "task title must be 1-{MAX_TITLE_CHARS} characters without control characters"
        )));
    }
    Ok(title.to_owned())
}

fn validate_ref(base_ref: &str) -> Result<(), WorkspaceError> {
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

    /// `<root>/tasks/task-<id>`.
    pub fn task_dir(&self, task: TaskId) -> PathBuf {
        self.root.tasks_dir().join(task.dir_name())
    }

    /// `<root>/tasks/task-<id>/<repo>`: a task worktree.
    pub fn worktree_path(&self, task: TaskId, repo: &RepoId) -> PathBuf {
        self.task_dir(task).join(repo.as_str())
    }

    /// `<root>/tasks/task-<id>/.atreon`.
    pub fn private_dir(&self, task: TaskId) -> PathBuf {
        self.task_dir(task).join(".atreon")
    }

    /// The task's findings and handoff files.
    pub fn task_files(&self, task: TaskId) -> TaskFiles {
        TaskFiles::new(task, self.private_dir(task))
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
    /// Refused while any task or session refers to it, so no task branch or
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
        Ok(())
    }

    /// Confirms `path` is a normal (non-bare) repository with its own object
    /// store and no alternates.
    fn verify_clone(&self, path: &Path) -> Result<(), WorkspaceError> {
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

    fn ready_repository(&self, id: &RepoId) -> Result<RepositoryRecord, WorkspaceError> {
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

    /// All repositories in the catalog.
    /// The base ref a new task uses by default for `repo`: the remote's
    /// default branch (`origin/HEAD`, such as `origin/main` or
    /// `origin/master`), if the clone records one.
    pub fn default_base(&self, repo: &RepoId) -> Result<Option<String>, WorkspaceError> {
        Ok(self.git.default_branch(&self.repository_path(repo))?)
    }

    pub fn repositories(&self) -> Result<Vec<RepositoryRecord>, WorkspaceError> {
        Ok(self.store.repositories()?)
    }

    // ----- tasks ----------------------------------------------------------

    /// One task.
    pub fn task(&self, id: TaskId) -> Result<TaskRecord, WorkspaceError> {
        self.store.task(id)?.ok_or(WorkspaceError::TaskNotFound(id))
    }

    /// All tasks, newest first.
    pub fn tasks(&self) -> Result<Vec<TaskRecord>, WorkspaceError> {
        Ok(self.store.tasks()?)
    }

    /// Creates a task with one worktree per requested repository.
    ///
    /// Base refs are resolved to commits before anything is written. On a
    /// provisioning failure the task is kept as `provision_failed` and the
    /// error names it.
    pub fn create_task(
        &mut self,
        title: &str,
        members: &[MemberRequest],
    ) -> Result<TaskRecord, WorkspaceError> {
        self.create_task_with(&TaskRequest::titled(title), members)
    }

    /// Creates and provisions a task as `request` describes. The ID, task
    /// directory and branch are checked before anything is recorded, so a
    /// conflict never leaves a half-created task.
    pub fn create_task_with(
        &mut self,
        request: &TaskRequest,
        members: &[MemberRequest],
    ) -> Result<TaskRecord, WorkspaceError> {
        let title = validate_title(&request.title)?;
        if let Some(id) = request.id {
            if self.store.task(id)?.is_some() {
                return Err(atreon_store::StoreError::TaskExists(id).into());
            }
            let dir = self.task_dir(id);
            if fsops::exists(&dir)? {
                return Err(WorkspaceError::PathExists(dir));
            }
        }
        // The branch is known up front unless it falls back to an ID that
        // is only assigned when the task is recorded.
        let branch = match request.branch.as_deref().map(str::trim) {
            Some(branch) if !branch.is_empty() => Some(branch.to_owned()),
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
                "a task needs at least one repository".into(),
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
            validate_ref(&member.base_ref)?;
            self.ready_repository(&member.repo_id)?;
            if let Some(branch) = &branch
                && self
                    .git
                    .branch_exists(&self.repository_path(&member.repo_id), branch)?
            {
                return Err(WorkspaceError::BranchExists {
                    repo: member.repo_id.clone(),
                    branch: branch.clone(),
                });
            }
            let commit = self
                .git
                .resolve_commit(&self.repository_path(&member.repo_id), &member.base_ref)?
                .ok_or_else(|| WorkspaceError::BaseRefNotFound {
                    repo: member.repo_id.clone(),
                    base_ref: member.base_ref.clone(),
                })?;
            resolved.push(NewMember {
                repo_id: member.repo_id.clone(),
                base_ref: member.base_ref.clone(),
                base_commit: commit,
            });
        }
        let new = NewTask {
            id: request.id,
            title: &title,
            kind: request.kind,
            branch: branch.as_deref(),
        };
        let (task, op) = self.store.create_task(&new, &resolved)?;
        self.provision(task, op, true)
    }

    /// Retries a `provision_failed` task, creating only missing worktrees.
    pub fn retry_provision(&mut self, task: TaskId) -> Result<TaskRecord, WorkspaceError> {
        let record = self.task(task)?;
        if record.state != TaskState::ProvisionFailed {
            return Err(WorkspaceError::InvalidTaskState {
                task,
                state: record.state,
                action: "retry provisioning",
            });
        }
        self.store
            .apply_task_event(task, TaskEvent::RetryProvision, None)?;
        let op = self
            .store
            .begin_operation(OperationKind::Provision, Some(task), None)?;
        self.provision(task, op, false)
    }

    fn provision(
        &mut self,
        task: TaskId,
        op: OperationId,
        fresh: bool,
    ) -> Result<TaskRecord, WorkspaceError> {
        match self.provision_steps(task, fresh) {
            Ok(()) => {
                self.store
                    .apply_task_event(task, TaskEvent::ProvisionSucceeded, None)?;
                self.store.finish_operation(op, Ok(()))?;
                self.task(task)
            }
            Err(e) => {
                let message = e.to_string();
                self.store
                    .apply_task_event(task, TaskEvent::ProvisionFailed, Some(&message))?;
                self.store.finish_operation(op, Err(&message))?;
                Err(WorkspaceError::ProvisionFailed { task, message })
            }
        }
    }

    fn provision_steps(&mut self, task: TaskId, fresh: bool) -> Result<(), WorkspaceError> {
        let record = self.task(task)?;
        self.prepare_task_dir(&record, fresh)?;
        for member in &record.members {
            match member.state {
                WorktreeState::Created => self.verify_member(task, member, true)?,
                WorktreeState::Pending => self.create_member(task, member)?,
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

    /// Creates the task directory and `.atreon/` with its initial files.
    ///
    /// A fresh task directory must not exist. On retry, an existing task
    /// directory is only accepted if it already contains `.atreon/`,
    /// which proves the manager created it.
    fn prepare_task_dir(&self, record: &TaskRecord, fresh: bool) -> Result<(), WorkspaceError> {
        let dir = self.task_dir(record.id);
        let private = self.private_dir(record.id);
        if fresh || !fsops::exists(&dir)? {
            fsops::create_private_dir(&dir)?;
        } else if !fsops::exists(&private)? {
            return Err(WorkspaceError::PathExists(dir));
        }
        fsops::ensure_private_dir(&private)?;
        fsops::ensure_private_dir(&private.join("findings"))?;
        fsops::ensure_private_dir(&private.join("sessions"))?;
        let repositories = record.members.iter().map(|m| m.repo_id.clone()).collect();
        self.task_files(record.id).init_handoff(repositories)?;
        Ok(())
    }

    fn create_member(&mut self, task: TaskId, member: &MemberRecord) -> Result<(), WorkspaceError> {
        let repo_path = self.repository_path(&member.repo_id);
        let path = self.worktree_path(task, &member.repo_id);

        // A previous attempt may have created the worktree before it could
        // record success; adopt it only if it is exactly what we create.
        if self.registered(&repo_path, &path)?.is_some() {
            self.verify_member(task, member, true)?;
            self.store
                .set_worktree_state(task, &member.repo_id, WorktreeState::Created)?;
            return Ok(());
        }
        if fsops::exists(&path)? {
            return Err(WorkspaceError::PathExists(path));
        }
        if self.git.branch_exists(&repo_path, &member.branch)? {
            return Err(WorkspaceError::BranchExists {
                repo: member.repo_id.clone(),
                branch: member.branch.clone(),
            });
        }
        let args: [&OsStr; 7] = [
            "worktree".as_ref(),
            "add".as_ref(),
            "--quiet".as_ref(),
            "-b".as_ref(),
            member.branch.as_ref(),
            path.as_os_str(),
            member.base_commit.as_ref(),
        ];
        self.git.output(Some(&repo_path), &args)?;
        self.verify_member(task, member, true)?;
        self.store
            .set_worktree_state(task, &member.repo_id, WorktreeState::Created)?;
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
    /// `require_task_branch`, it must also be on the task branch (only
    /// right after creation; agents may switch branches later).
    fn verify_member(
        &self,
        task: TaskId,
        member: &MemberRecord,
        require_task_branch: bool,
    ) -> Result<(), WorkspaceError> {
        let repo_path = self.repository_path(&member.repo_id);
        let path = self.worktree_path(task, &member.repo_id);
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
        let expected = format!("refs/heads/{}", member.branch);
        if require_task_branch && entry.branch.as_deref() != Some(expected.as_str()) {
            return Err(WorkspaceError::Unexpected(format!(
                "worktree {} is not on branch {}",
                path.display(),
                member.branch
            )));
        }
        Ok(())
    }

    /// The directory an agent for `task` must start in: the verified task
    /// worktree of `anchor`. Requires a ready task. Never the task root or a
    /// base checkout.
    pub fn launch_dir(&self, task: TaskId, anchor: &RepoId) -> Result<PathBuf, WorkspaceError> {
        let record = self.task(task)?;
        if !record.state.allows_launch() {
            return Err(WorkspaceError::InvalidTaskState {
                task,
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
                    "repository {anchor} is not part of task {task}"
                ))
            })?;
        self.verify_member(task, member, false)?;
        Ok(self.worktree_path(task, anchor))
    }

    /// Closes a ready task. Worktrees and files are kept.
    pub fn close_task(&mut self, task: TaskId) -> Result<TaskRecord, WorkspaceError> {
        let record = self.task(task)?;
        if record.state != TaskState::Ready {
            return Err(WorkspaceError::InvalidTaskState {
                task,
                state: record.state,
                action: "close",
            });
        }
        if let Some(run) = self.store.any_active_run(task)? {
            return Err(WorkspaceError::ActiveRun { task, run });
        }
        self.store.apply_task_event(task, TaskEvent::Close, None)?;
        self.task(task)
    }

    /// Reopens a closed task whose worktrees are all present.
    pub fn reopen_task(&mut self, task: TaskId) -> Result<TaskRecord, WorkspaceError> {
        let record = self.task(task)?;
        if record.state != TaskState::Closed {
            return Err(WorkspaceError::InvalidTaskState {
                task,
                state: record.state,
                action: "reopen",
            });
        }
        for member in &record.members {
            if member.state != WorktreeState::Created {
                return Err(WorkspaceError::Unexpected(format!(
                    "task {task} cannot be reopened: worktree for {} is {}",
                    member.repo_id, member.state
                )));
            }
            self.verify_member(task, member, false)?;
        }
        self.store.apply_task_event(task, TaskEvent::Reopen, None)?;
        self.task(task)
    }

    // ----- release --------------------------------------------------------

    /// Checks every worktree a release would remove, without changing
    /// anything.
    pub fn plan_release(&self, task: TaskId) -> Result<ReleasePlan, WorkspaceError> {
        let record = self.task(task)?;
        if !record.state.allows_release() {
            return Err(WorkspaceError::InvalidTaskState {
                task,
                state: record.state,
                action: "release",
            });
        }
        let mut worktrees = Vec::new();
        for member in &record.members {
            if let Some(check) = self.check_member(task, member)? {
                worktrees.push(check);
            }
        }
        Ok(ReleasePlan { task, worktrees })
    }

    /// Everything deleting `task` would remove, and what blocks it. Changes
    /// nothing.
    pub fn plan_delete(&self, task: TaskId) -> Result<DeletePlan, WorkspaceError> {
        let record = self.task(task)?;
        let mut worktrees = Vec::new();
        for member in &record.members {
            if let Some(check) = self.check_member(task, member)? {
                worktrees.push(check);
            }
        }
        // Only `.atreon/` and the task's worktree directories are expected.
        let dir = self.task_dir(task);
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
        Ok(DeletePlan {
            task,
            release: ReleasePlan { task, worktrees },
            active_run: self.store.any_active_run(task)?,
            unexpected,
            provisioning: record.state == TaskState::Provisioning,
        })
    }

    /// Deletes a task: closes it if it is ready, removes its worktrees with
    /// the normal release (never forced), deletes its directory (findings,
    /// handoff, terminal logs) and its records (sessions, runs). Branches,
    /// base checkouts and the tools' own conversation history are kept.
    /// Nothing changes when any check blocks.
    pub fn delete_task(&mut self, task: TaskId) -> Result<(), WorkspaceError> {
        let plan = self.plan_delete(task)?;
        if plan.is_blocked() {
            return Err(WorkspaceError::DeleteBlocked {
                task,
                reasons: plan.describe_blockers(),
            });
        }
        let record = self.task(task)?;
        if record.state == TaskState::Ready {
            self.store.apply_task_event(task, TaskEvent::Close, None)?;
        }
        if self.task(task)?.state.allows_release() {
            self.release_task(task)?;
        }
        let dir = self.task_dir(task);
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
        self.store.delete_task(task)?;
        Ok(())
    }

    /// Release check for one member, or `None` if there is nothing to
    /// remove (already removed, or never created and absent).
    fn check_member(
        &self,
        task: TaskId,
        member: &MemberRecord,
    ) -> Result<Option<crate::WorktreeCheck>, WorkspaceError> {
        if member.state == WorktreeState::Removed {
            return Ok(None);
        }
        let repo_path = self.repository_path(&member.repo_id);
        let path = self.worktree_path(task, &member.repo_id);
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
    /// task with normal `git worktree remove` (never `--force`).
    ///
    /// Each worktree is checked again just before its removal. If anything
    /// blocks or fails, the task keeps its state, completed removals are
    /// recorded, and a later call continues with the rest. Branches, base
    /// checkouts and `.atreon/` are never removed.
    pub fn release_task(&mut self, task: TaskId) -> Result<TaskRecord, WorkspaceError> {
        let plan = self.plan_release(task)?;
        if plan.is_blocked() {
            self.store
                .set_task_error(task, Some(&plan.describe_blockers()))?;
            return Err(WorkspaceError::ReleaseBlocked(Box::new(plan)));
        }
        let op = self
            .store
            .begin_operation(OperationKind::Release, Some(task), None)?;
        match self.release_steps(task) {
            Ok(()) => {
                self.store
                    .apply_task_event(task, TaskEvent::ReleaseCompleted, None)?;
                self.store.finish_operation(op, Ok(()))?;
                self.task(task)
            }
            Err(e) => {
                let message = e.to_string();
                self.store.set_task_error(task, Some(&message))?;
                self.store.finish_operation(op, Err(&message))?;
                Err(e)
            }
        }
    }

    fn release_steps(&mut self, task: TaskId) -> Result<(), WorkspaceError> {
        let record = self.task(task)?;
        for member in &record.members {
            let Some(check) = self.check_member(task, member)? else {
                continue;
            };
            if !check.blockers.is_empty() {
                return Err(WorkspaceError::ReleaseBlocked(Box::new(ReleasePlan {
                    task,
                    worktrees: vec![check],
                })));
            }
            let repo_path = self.repository_path(&member.repo_id);
            let path = check.path;
            self.store
                .set_worktree_state(task, &member.repo_id, WorktreeState::Removing)?;
            let args: [&OsStr; 3] = ["worktree".as_ref(), "remove".as_ref(), path.as_os_str()];
            if let Err(e) = self.git.output(Some(&repo_path), &args) {
                self.store
                    .set_worktree_state(task, &member.repo_id, WorktreeState::Created)?;
                return Err(WorkspaceError::ReleaseFailed {
                    task,
                    message: format!("{}: {e}", member.repo_id),
                });
            }
            if self.registered(&repo_path, &path)?.is_some() || fsops::exists(&path)? {
                self.store
                    .set_worktree_state(task, &member.repo_id, WorktreeState::Created)?;
                return Err(WorkspaceError::ReleaseFailed {
                    task,
                    message: format!(
                        "{}: git reported success but {} still exists",
                        member.repo_id,
                        path.display()
                    ),
                });
            }
            self.store
                .set_worktree_state(task, &member.repo_id, WorktreeState::Removed)?;
        }
        Ok(())
    }

    // ----- reconciliation -------------------------------------------------

    /// Resolves operations left `running` by an interrupted process, using
    /// actual Git and filesystem state. Never repeats a destructive step.
    pub fn reconcile(&mut self) -> Result<ReconcileReport, WorkspaceError> {
        let mut report = ReconcileReport::default();
        for op in self.store.running_operations()? {
            match op.kind {
                OperationKind::Clone => self.reconcile_clone(op.id, op.repo_id, &mut report)?,
                OperationKind::Provision => {
                    self.reconcile_provision(op.id, op.task_id, &mut report)?
                }
                OperationKind::Release => self.reconcile_release(op.id, op.task_id, &mut report)?,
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
        task: Option<TaskId>,
        report: &mut ReconcileReport,
    ) -> Result<(), WorkspaceError> {
        let Some(task) = task else {
            self.store
                .finish_operation(op, Err("interrupted; no task recorded"))?;
            return Ok(());
        };
        let record = self.task(task)?;
        if record.state != TaskState::Provisioning {
            self.store.finish_operation(op, Err("interrupted"))?;
            return Ok(());
        }
        let mut complete = fsops::exists(&self.private_dir(task).join("handoff.json"))?;
        for member in &record.members {
            let confirmed = match member.state {
                WorktreeState::Created => self.verify_member(task, member, false).is_ok(),
                WorktreeState::Pending => {
                    let ok = self.verify_member(task, member, true).is_ok();
                    if ok {
                        self.store.set_worktree_state(
                            task,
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
                .apply_task_event(task, TaskEvent::ProvisionSucceeded, None)?;
            self.store.finish_operation(op, Ok(()))?;
            report.actions.push(format!(
                "task {task}: interrupted provisioning was complete; task is ready"
            ));
        } else {
            let message = "provisioning was interrupted; retry to create missing worktrees";
            self.store
                .apply_task_event(task, TaskEvent::ProvisionFailed, Some(message))?;
            self.store.finish_operation(op, Err(message))?;
            report.actions.push(format!("task {task}: {message}"));
        }
        Ok(())
    }

    fn reconcile_release(
        &mut self,
        op: OperationId,
        task: Option<TaskId>,
        report: &mut ReconcileReport,
    ) -> Result<(), WorkspaceError> {
        let Some(task) = task else {
            self.store
                .finish_operation(op, Err("interrupted; no task recorded"))?;
            return Ok(());
        };
        let record = self.task(task)?;
        for member in &record.members {
            if member.state != WorktreeState::Removing {
                continue;
            }
            let repo_path = self.repository_path(&member.repo_id);
            let path = self.worktree_path(task, &member.repo_id);
            let gone = self.registered(&repo_path, &path)?.is_none() && !fsops::exists(&path)?;
            let state = if gone {
                WorktreeState::Removed
            } else {
                WorktreeState::Created
            };
            self.store
                .set_worktree_state(task, &member.repo_id, state)?;
            report.actions.push(format!(
                "task {task}: interrupted removal of {} reconciled as {state}",
                member.repo_id
            ));
        }
        let record = self.task(task)?;
        let mut remaining = false;
        for member in &record.members {
            remaining |= self.check_member(task, member)?.is_some();
        }
        if !remaining && record.state.allows_release() {
            self.store
                .apply_task_event(task, TaskEvent::ReleaseCompleted, None)?;
            self.store.finish_operation(op, Ok(()))?;
            report.actions.push(format!(
                "task {task}: interrupted release was complete; task is released"
            ));
        } else {
            let message = "release was interrupted; run release again to continue";
            self.store.set_task_error(task, Some(message))?;
            self.store.finish_operation(op, Err(message))?;
            report.actions.push(format!("task {task}: {message}"));
        }
        Ok(())
    }
}
