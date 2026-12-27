//! A repository edit spans Git, the catalog and room-private documents.
//! Before the catalog transaction commits, recovery returns to the old
//! paths. After commit it finishes the idempotent document updates.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use atreon_core::{RepoId, RoomId, WorktreeState};
use atreon_store::{RepositoryRecord, RoomRecord};
use rustix::fs::{CWD, RenameFlags, renameat_with};

use crate::{Workspace, WorkspaceError as Error, fsops, workspace::validate_ref};

fn directory(path: &Path) -> Result<(), Error> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| Error::io(path, e))?;
    if !meta.is_dir() {
        return Err(Error::PathExists(path.to_owned()));
    }
    Ok(())
}

fn regular_file(path: &Path) -> Result<(), Error> {
    if !std::fs::symlink_metadata(path)
        .map_err(|e| Error::io(path, e))?
        .is_file()
    {
        return Err(Error::PathExists(path.to_owned()));
    }
    Ok(())
}

fn vacant(path: &Path) -> Result<(), Error> {
    if fsops::exists(path)? {
        return Err(Error::PathExists(path.to_owned()));
    }
    Ok(())
}

impl Workspace {
    /// Save a local ID, an optional preferred origin ref and an optional
    /// canonical GitHub URL verified by the API.
    pub fn edit_repository(
        &mut self,
        old: &RepoId,
        new: &RepoId,
        base: Option<&str>,
        github_url: Option<&str>,
    ) -> Result<RepositoryRecord, Error> {
        let record = self.ready_repository(old)?;
        let path = self.repository_path(old);
        directory(&self.root().repositories_dir())?;
        directory(&self.root().rooms_dir())?;
        let url = github_url.unwrap_or(&record.remote_url);
        let origin = url != record.remote_url;
        directory(&path)?;
        directory(&path.join(".git"))?;
        self.verify_clone(&path)?;
        if let Some(base) = base {
            validate_ref(base)?;
            let branch = base
                .strip_prefix("origin/")
                .ok_or_else(|| Error::InvalidInput("Choose an origin branch".into()))?;
            if branch == "HEAD"
                || !self.git().valid_branch_name(branch)?
                || !self.git().check(
                    Some(&path),
                    &[
                        "show-ref",
                        "--verify",
                        "--quiet",
                        &format!("refs/remotes/{base}"),
                    ],
                )?
            {
                return Err(Error::InvalidInput(format!(
                    "Fetch origin first, then choose an available remote branch ({base} is missing or invalid)"
                )));
            }
        }

        if self.store().pending_repository_edit()?.is_some() {
            return Err(Error::Unexpected(
                "An interrupted repository edit needs startup reconciliation".into(),
            ));
        }
        if old == new && !origin {
            self.store_mut()
                .commit_repository_edit(old, new, url, base)?;
            return self.ready_repository(new);
        }
        if origin
            && self
                .git()
                .text(Some(&path), &["config", "--get-all", "remote.origin.url"])?
                != record.remote_url
        {
            return Err(Error::InvalidInput(
                "The origin URL differs from the catalog. Check the checkout before syncing."
                    .into(),
            ));
        }
        let rooms = self.repository_rooms(old)?;
        for room in &rooms {
            if let Some(run) = self.store().any_active_run(room.id)? {
                return Err(Error::ActiveRun { room: room.id, run });
            }
        }
        if old != new {
            if self.store().repository(new)?.is_some() {
                return Err(atreon_store::StoreError::RepositoryExists(new.to_string()).into());
            }
            vacant(&self.repository_path(new))?;
            self.check_moves(old, new, &rooms)?;
            self.edit_references(old, new, false)?;
            // A sheet left by an earlier repository with the new ID. Not in
            // `finish_edit`: recovery repeats it, after the sheet has moved.
            if let Err(e) = self.script_sheets().remove(new) {
                eprintln!("scripts of {new}: {e}");
            }
        }
        self.store().begin_repository_edit(old, new, origin)?;
        let result = (|| -> Result<(), Error> {
            if origin {
                self.set_origin(&path, url)?;
            }
            if old != new {
                for room in &rooms {
                    if has_worktree(room, old) {
                        self.move_worktree(&path, room.id, old, new)?;
                    }
                }
                self.move_checkout(&path, &self.repository_path(new))?;
                self.verify_paths(new, &rooms, old)?;
            }
            self.store_mut()
                .commit_repository_edit(old, new, url, base)?;
            Ok(())
        })();
        if let Err(error) = result {
            if let Err(rollback) = self.recover_repository_edit(old, new, origin) {
                return Err(Error::Unexpected(format!(
                    "{error}. Recovery pending: {rollback}. Resolve the conflict and restart Atreon."
                )));
            }
            return Err(error);
        }
        self.finish_edit(old, new).map_err(|e| Error::Unexpected(format!(
            "Saved {new}, but room documents still need reconciliation. Fix the error and restart Atreon: {e}"
        )))?;
        self.ready_repository(new)
    }

    fn repository_rooms(&self, id: &RepoId) -> Result<Vec<RoomRecord>, Error> {
        Ok(self
            .rooms()?
            .into_iter()
            .filter(|room| room.members.iter().any(|m| &m.repo_id == id))
            .collect())
    }

    fn check_moves(&self, old: &RepoId, new: &RepoId, rooms: &[RoomRecord]) -> Result<(), Error> {
        let path = self.repository_path(old);
        let mut trees = self.git().worktrees(&path)?;
        trees.retain(|t| t.path != path);
        for room in rooms {
            directory(&self.room_dir(room.id))?;
            vacant(&self.worktree_path(room.id, new))?;
            let from = self.worktree_path(room.id, old);
            if !has_worktree(room, old) {
                vacant(&from)?;
                continue;
            }
            directory(&from)?;
            let Some(index) = trees.iter().position(|tree| tree.path == from) else {
                return Err(Error::Unexpected(format!(
                    "Unregistered worktree {}",
                    from.display()
                )));
            };
            let tree = trees.swap_remove(index);
            if tree.locked || tree.prunable {
                return Err(Error::InvalidInput(format!(
                    "Unlock or repair {} first",
                    from.display()
                )));
            }
            self.check_link(&path, &from)?;
        }
        if !trees.is_empty() {
            return Err(Error::InvalidInput(
                "Resolve unmanaged worktrees before renaming this repository".into(),
            ));
        }
        Ok(())
    }

    fn check_link(&self, path: &Path, tree: &Path) -> Result<(), Error> {
        let marker = tree.join(".git");
        regular_file(&marker)?;
        let admin = self.git().git_dir(tree)?;
        let parent = path.join(".git/worktrees");
        directory(&parent)?;
        if admin.parent() != Some(&parent) {
            return Err(Error::Unexpected(format!(
                "Unmanaged Git directory for {}",
                tree.display()
            )));
        }
        directory(&admin)?;
        regular_file(&admin.join("gitdir"))?;
        regular_file(&admin.join("commondir"))?;
        if self.git().text(
            Some(tree),
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )? != path.join(".git").to_string_lossy()
        {
            return Err(Error::Unexpected(format!(
                "Unexpected Git registration in {}",
                tree.display()
            )));
        }
        Ok(())
    }

    fn edit_references(&self, old: &RepoId, new: &RepoId, apply: bool) -> Result<(), Error> {
        // A proposal can suggest any catalog repository, including one
        // that has no worktree in the pre-room that wrote it.
        let current = if apply { new } else { old };
        for room in self.rooms()? {
            if !room.pre_room && !room.members.iter().any(|m| &m.repo_id == current) {
                continue;
            }
            let private = self.private_dir(room.id);
            if !fsops::exists(&private)? {
                continue;
            }
            directory(&self.room_dir(room.id))?;
            directory(&private)?;
            let files = self.room_files(room.id);
            if room.pre_room && !fsops::exists(&files.proposal_path())? {
                continue;
            }
            if !room.pre_room && fsops::exists(&files.findings_dir())? {
                directory(&files.findings_dir())?;
            }
            let mut members: Vec<_> = room.members.iter().map(|m| m.repo_id.clone()).collect();
            members.push(old.clone());
            files.rename_repository(old, new, &members, room.pre_room, apply)?;
        }
        Ok(())
    }

    fn set_origin(&self, path: &Path, url: &str) -> Result<(), Error> {
        self.git()
            .output(Some(path), &["remote", "set-url", "origin", url])?;
        Ok(())
    }

    fn move_worktree(
        &self,
        repo: &Path,
        room: RoomId,
        old: &RepoId,
        new: &RepoId,
    ) -> Result<(), Error> {
        let from = self.worktree_path(room, old);
        let to = self.worktree_path(room, new);
        directory(&self.room_dir(room))?;
        directory(&from)?;
        vacant(&to)?;
        self.check_link(repo, &from)?;
        self.git().output(
            Some(repo),
            &[
                OsStr::new("worktree"),
                OsStr::new("move"),
                from.as_os_str(),
                to.as_os_str(),
            ],
        )?;
        Ok(())
    }

    fn move_checkout(&self, from: &Path, to: &Path) -> Result<(), Error> {
        directory(from)?;
        vacant(to)?;
        renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)
            .map_err(|e| Error::io(to, e.into()))?;
        self.git().output(Some(to), &["worktree", "repair"])?;
        Ok(())
    }

    fn verify_paths(
        &self,
        id: &RepoId,
        rooms: &[RoomRecord],
        member: &RepoId,
    ) -> Result<(), Error> {
        let repo = self.repository_path(id);
        self.verify_clone(&repo)?;
        let paths: HashSet<PathBuf> = self
            .git()
            .worktrees(&repo)?
            .into_iter()
            .map(|t| t.path)
            .collect();
        for room in rooms.iter().filter(|r| has_worktree(r, member)) {
            let path = self.worktree_path(room.id, id);
            if !paths.contains(&path) {
                return Err(Error::Unexpected(format!(
                    "Git lost registration of {}",
                    path.display()
                )));
            }
            self.check_link(&repo, &path)?;
        }
        Ok(())
    }

    fn finish_edit(&self, old: &RepoId, new: &RepoId) -> Result<(), Error> {
        if old != new {
            self.edit_references(old, new, true)?;
            // Never blocks the edit or startup.
            if let Err(e) = self.script_sheets().rename(old, new) {
                eprintln!("scripts of {old}: {e}");
            }
        }
        self.store().cancel_repository_edit()?;
        Ok(())
    }

    pub(crate) fn recover_repository_edit(
        &self,
        old: &RepoId,
        new: &RepoId,
        origin: bool,
    ) -> Result<(), Error> {
        if old != new && self.store().repository(new)?.is_some() {
            return self.finish_edit(old, new);
        }
        let path = self.repository_path(old);
        directory(&self.root().repositories_dir())?;
        directory(&self.root().rooms_dir())?;
        if old != new {
            let moved = self.repository_path(new);
            if !fsops::exists(&path)? {
                self.move_checkout(&moved, &path)?;
            }
            directory(&path)?;
            self.verify_clone(&path)?;
            // A previous restart may have moved the base back and stopped
            // before repairing the links to its old location.
            self.git().output(Some(&path), &["worktree", "repair"])?;
            let rooms = self.repository_rooms(old)?;
            for room in rooms.iter().filter(|r| has_worktree(r, old)) {
                let from = self.worktree_path(room.id, new);
                let to = self.worktree_path(room.id, old);
                if !fsops::exists(&to)? {
                    // Git can be interrupted between renaming a directory
                    // and updating its worktree registration.
                    directory(&self.room_dir(room.id))?;
                    directory(&from)?;
                    self.check_link(&path, &from)?;
                    self.git().output(
                        Some(&path),
                        &[
                            OsStr::new("worktree"),
                            OsStr::new("repair"),
                            from.as_os_str(),
                        ],
                    )?;
                    self.move_worktree(&path, room.id, new, old)?;
                }
            }
            self.verify_paths(old, &rooms, old)?;
        }
        if origin {
            directory(&path)?;
            directory(&path.join(".git"))?;
            self.verify_clone(&path)?;
            let previous = self.ready_repository(old)?.remote_url;
            if self
                .git()
                .text(Some(&path), &["config", "--get-all", "remote.origin.url"])?
                != previous
            {
                self.set_origin(&path, &previous)?;
            }
        }
        self.store().cancel_repository_edit()?;
        Ok(())
    }
}

fn has_worktree(room: &RoomRecord, id: &RepoId) -> bool {
    room.members
        .iter()
        .any(|m| &m.repo_id == id && m.state == WorktreeState::Created)
}
