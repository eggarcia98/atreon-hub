//! Repository catalog, rooms, room worktrees and the operation journal.

use std::str::FromStr;

use atreon_core::{
    OperationKind, OperationState, RepoId, RepoState, RoomEvent, RoomId, RoomKind, RoomState,
    WorktreeState,
};
use rusqlite::{OptionalExtension, Row, Transaction, params};

use crate::{Store, StoreError};

/// SQL expression for the current UTC time with millisecond precision.
pub(crate) const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";

/// Identifier of a journaled operation.
pub type OperationId = i64;

/// A repository in the managed catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryRecord {
    pub id: RepoId,
    pub remote_url: String,
    pub is_frontend: bool,
    pub state: RepoState,
    pub last_error: Option<String>,
    pub created_at: String,
}

/// A room and its repositories, ordered by position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomRecord {
    pub id: RoomId,
    pub title: String,
    /// The room's folder under `<root>/rooms`: named after the title for
    /// new rooms, `room-<id>` for older ones. Never changes.
    pub dir: String,
    pub kind: RoomKind,
    /// A pre-room: worktrees on a detached HEAD, no branch, no plan.
    pub pre_room: bool,
    pub state: RoomState,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub members: Vec<MemberRecord>,
}

/// One repository of a room and the progress of its worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberRecord {
    pub repo_id: RepoId,
    pub position: u32,
    pub base_ref: String,
    pub base_commit: String,
    /// The room branch; `None` in a pre-room, whose worktree is on a
    /// detached HEAD at `base_commit`.
    pub branch: Option<String>,
    pub state: WorktreeState,
}

/// Input for creating a room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewRoom<'a> {
    /// An explicit ID; the next free one in the sequence when `None`.
    pub id: Option<RoomId>,
    pub title: &'a str,
    pub kind: RoomKind,
    /// The branch every worktree gets; `kind.default_branch(title, id)`
    /// when `None`.
    pub branch: Option<&'a str>,
    /// The room's folder name; `room-<id>` when `None`.
    pub dir: Option<&'a str>,
    /// A pre-room: members get no branch and `branch` is ignored.
    pub pre_room: bool,
}

impl<'a> NewRoom<'a> {
    /// A feature room with the next free ID and the default branch.
    pub fn titled(title: &'a str) -> Self {
        Self {
            id: None,
            title,
            kind: RoomKind::Feature,
            branch: None,
            dir: None,
            pre_room: false,
        }
    }
}

/// A repository of a room being created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMember {
    pub repo_id: RepoId,
    pub base_ref: String,
    pub base_commit: String,
}

/// A journaled operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationRecord {
    pub id: OperationId,
    pub kind: OperationKind,
    pub room_id: Option<RoomId>,
    pub repo_id: Option<RepoId>,
    pub state: OperationState,
    pub error: Option<String>,
    pub started_at: String,
}

pub(crate) fn invalid(e: impl std::fmt::Display) -> StoreError {
    StoreError::InvalidRecord(e.to_string())
}

pub(crate) fn parse<T: FromStr>(value: String) -> Result<T, StoreError>
where
    T::Err: std::fmt::Display,
{
    value.parse().map_err(invalid)
}

pub(crate) fn room_id(value: i64) -> Result<RoomId, StoreError> {
    u64::try_from(value)
        .map_err(invalid)
        .and_then(|v| RoomId::new(v).map_err(invalid))
}

pub(crate) fn room_param(id: RoomId) -> i64 {
    // Room IDs come from SQLite INTEGER values, so they always fit.
    i64::try_from(id.get()).unwrap_or(i64::MAX)
}

fn insert_operation(
    tx: &Transaction<'_>,
    kind: OperationKind,
    room: Option<RoomId>,
    repo: Option<&RepoId>,
) -> Result<OperationId, StoreError> {
    tx.execute(
        &format!(
            "INSERT INTO operations (kind, room_id, repo_id, state, started_at) \
             VALUES (?1, ?2, ?3, 'running', {NOW})"
        ),
        params![
            kind.as_str(),
            room.map(room_param),
            repo.map(RepoId::as_str)
        ],
    )?;
    Ok(tx.last_insert_rowid())
}

fn repository_from_row(
    row: &Row<'_>,
) -> rusqlite::Result<(String, String, bool, String, Option<String>, String)> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
    ))
}

const REPOSITORY_COLUMNS: &str = "id, remote_url, is_frontend, state, last_error, created_at";

impl Store {
    // ----- repositories -------------------------------------------------

    /// Records a new repository in state `cloning` and journals the clone.
    pub fn begin_clone(
        &mut self,
        id: &RepoId,
        remote_url: &str,
        is_frontend: bool,
    ) -> Result<OperationId, StoreError> {
        let tx = self.conn.transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM repositories WHERE id = ?1)",
            [id.as_str()],
            |r| r.get(0),
        )?;
        if exists {
            return Err(StoreError::RepositoryExists(id.to_string()));
        }
        tx.execute(
            &format!(
                "INSERT INTO repositories (id, remote_url, is_frontend, state, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, 'cloning', {NOW}, {NOW})"
            ),
            params![id.as_str(), remote_url, is_frontend],
        )?;
        let op = insert_operation(&tx, OperationKind::Clone, None, Some(id))?;
        tx.commit()?;
        Ok(op)
    }

    /// Records the outcome of a clone.
    pub fn finish_clone(
        &mut self,
        op: OperationId,
        id: &RepoId,
        outcome: Result<(), &str>,
    ) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        let (state, error) = match outcome {
            Ok(()) => (RepoState::Ready, None),
            Err(e) => (RepoState::CloneFailed, Some(e)),
        };
        tx.execute(
            &format!(
                "UPDATE repositories SET state = ?2, last_error = ?3, updated_at = {NOW} \
                 WHERE id = ?1"
            ),
            params![id.as_str(), state.as_str(), error],
        )?;
        finish_operation_tx(&tx, op, outcome)?;
        tx.commit()?;
        Ok(())
    }

    /// Starts another clone attempt of a repository whose clone failed,
    /// optionally with a different remote URL.
    pub fn begin_retry_clone(
        &mut self,
        id: &RepoId,
        remote_url: Option<&str>,
    ) -> Result<OperationId, StoreError> {
        let tx = self.conn.transaction()?;
        let state: Option<String> = tx
            .query_row(
                "SELECT state FROM repositories WHERE id = ?1",
                [id.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        let state: RepoState = state
            .ok_or_else(|| StoreError::RepositoryNotFound(id.to_string()))?
            .parse()
            .map_err(|e: atreon_core::UnknownState| StoreError::InvalidRecord(e.to_string()))?;
        if state != RepoState::CloneFailed {
            return Err(StoreError::RepositoryState {
                id: id.to_string(),
                state,
                action: "only a failed clone can be retried",
            });
        }
        tx.execute(
            &format!(
                "UPDATE repositories SET state = 'cloning', last_error = NULL, \
                 remote_url = COALESCE(?2, remote_url), updated_at = {NOW} WHERE id = ?1"
            ),
            params![id.as_str(), remote_url],
        )?;
        let op = insert_operation(&tx, OperationKind::Clone, None, Some(id))?;
        tx.commit()?;
        Ok(op)
    }

    /// Removes a repository from the catalog. Refused while it is cloning or
    /// while any room (in any state) or session refers to it. Journal
    /// entries keep their history without the reference.
    pub fn remove_repository(&mut self, id: &RepoId) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        let state: Option<String> = tx
            .query_row(
                "SELECT state FROM repositories WHERE id = ?1",
                [id.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        let state: RepoState = state
            .ok_or_else(|| StoreError::RepositoryNotFound(id.to_string()))?
            .parse()
            .map_err(|e: atreon_core::UnknownState| StoreError::InvalidRecord(e.to_string()))?;
        if state == RepoState::Cloning {
            return Err(StoreError::RepositoryState {
                id: id.to_string(),
                state,
                action: "wait for the clone to finish",
            });
        }
        let room: Option<i64> = tx
            .query_row(
                "SELECT room_id FROM room_repositories WHERE repo_id = ?1 \
                 UNION SELECT room_id FROM sessions WHERE anchor_repo = ?1 LIMIT 1",
                [id.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(room) = room {
            let room = room_id(room)?;
            return Err(StoreError::RepositoryInUse {
                id: id.to_string(),
                room,
            });
        }
        tx.execute(
            "UPDATE operations SET repo_id = NULL WHERE repo_id = ?1",
            [id.as_str()],
        )?;
        tx.execute("DELETE FROM repositories WHERE id = ?1", [id.as_str()])?;
        tx.commit()?;
        Ok(())
    }

    /// Returns one repository.
    pub fn repository(&self, id: &RepoId) -> Result<Option<RepositoryRecord>, StoreError> {
        let raw = self
            .conn
            .query_row(
                &format!("SELECT {REPOSITORY_COLUMNS} FROM repositories WHERE id = ?1"),
                [id.as_str()],
                repository_from_row,
            )
            .optional()?;
        raw.map(Self::repository_record).transpose()
    }

    /// Returns all repositories ordered by ID.
    pub fn repositories(&self) -> Result<Vec<RepositoryRecord>, StoreError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {REPOSITORY_COLUMNS} FROM repositories ORDER BY id"
        ))?;
        let rows = stmt.query_map([], repository_from_row)?;
        rows.map(|r| Self::repository_record(r?)).collect()
    }

    fn repository_record(
        (id, remote_url, is_frontend, state, last_error, created_at): (
            String,
            String,
            bool,
            String,
            Option<String>,
            String,
        ),
    ) -> Result<RepositoryRecord, StoreError> {
        Ok(RepositoryRecord {
            id: parse(id)?,
            remote_url,
            is_frontend,
            state: parse(state)?,
            last_error,
            created_at,
        })
    }

    /// Preferred origin branch for new rooms. None follows origin/HEAD.
    pub fn preferred_base(&self, id: &RepoId) -> Result<Option<String>, StoreError> {
        Ok(self.conn.query_row(
            "SELECT preferred_base FROM repositories WHERE id = ?1",
            [id.as_str()],
            |row| row.get(0),
        )?)
    }

    pub fn begin_repository_edit(
        &self,
        old: &RepoId,
        new: &RepoId,
        change_origin: bool,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO repository_edit VALUES (1, ?1, ?2, ?3)",
            params![old.as_str(), new.as_str(), change_origin],
        )?;
        Ok(())
    }

    pub fn pending_repository_edit(&self) -> Result<Option<(RepoId, RepoId, bool)>, StoreError> {
        let row = self
            .conn
            .query_row(
                "SELECT old_id, new_id, change_origin FROM repository_edit",
                [],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, bool>(2)?,
                    ))
                },
            )
            .optional()?;
        row.map(|(old, new, origin)| Ok((parse(old)?, parse(new)?, origin)))
            .transpose()
    }

    pub fn cancel_repository_edit(&self) -> Result<(), StoreError> {
        self.conn.execute("DELETE FROM repository_edit", [])?;
        Ok(())
    }

    /// Publish the catalog and every dependent key in one transaction.
    pub fn commit_repository_edit(
        &mut self,
        old: &RepoId,
        new: &RepoId,
        url: &str,
        base: Option<&str>,
    ) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        tx.execute_batch("PRAGMA defer_foreign_keys = ON")?;
        if old != new {
            for sql in [
                "UPDATE room_repositories SET repo_id = ?2 WHERE repo_id = ?1",
                "UPDATE sessions SET anchor_repo = ?2 WHERE anchor_repo = ?1",
                "UPDATE operations SET repo_id = ?2 WHERE repo_id = ?1",
            ] {
                tx.execute(sql, params![old.as_str(), new.as_str()])?;
            }
        }
        if tx.execute(&format!("UPDATE repositories SET id = ?2, remote_url = ?3, preferred_base = ?4, updated_at = {NOW} WHERE id = ?1"),
            params![old.as_str(), new.as_str(), url, base])? != 1 {
            return Err(StoreError::RepositoryNotFound(old.to_string()));
        }
        tx.commit()?;
        Ok(())
    }

    // ----- rooms ----------------------------------------------------------

    /// Creates a room in state `provisioning` with its members in state
    /// `pending`, and journals the provisioning, in one transaction.
    pub fn create_room(
        &mut self,
        room: &NewRoom<'_>,
        members: &[NewMember],
    ) -> Result<(RoomId, OperationId), StoreError> {
        let tx = self.conn.transaction()?;
        if let Some(id) = room.id {
            let exists: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM rooms WHERE id = ?1)",
                [room_param(id)],
                |r| r.get(0),
            )?;
            if exists {
                return Err(StoreError::RoomExists(id));
            }
        }
        tx.execute(
            &format!(
                "INSERT INTO rooms (id, title, kind, state, pre_room, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, {NOW}, {NOW})"
            ),
            params![
                room.id.map(room_param),
                room.title,
                room.kind.as_str(),
                RoomState::INITIAL.as_str(),
                room.pre_room
            ],
        )?;
        let id = room_id(tx.last_insert_rowid())?;
        let dir = room.dir.map_or_else(|| id.dir_name(), str::to_owned);
        tx.execute(
            "UPDATE rooms SET dir = ?2 WHERE id = ?1",
            params![room_param(id), dir],
        )?;
        let branch = match room.branch {
            _ if room.pre_room => None,
            Some(branch) => Some(branch.to_owned()),
            // The ID is part of the name only when it was chosen, or when
            // the title gives no name at all.
            None => room
                .kind
                .default_branch(room.title, room.id)
                .or_else(|| room.kind.default_branch(room.title, Some(id)))
                .map(Some)
                .expect("a known ID always yields a branch"),
        };
        for (position, member) in members.iter().enumerate() {
            tx.execute(
                "INSERT INTO room_repositories \
                 (room_id, repo_id, position, base_ref, base_commit, branch, worktree_state) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending')",
                params![
                    room_param(id),
                    member.repo_id.as_str(),
                    position as i64,
                    member.base_ref,
                    member.base_commit,
                    branch,
                ],
            )?;
        }
        let op = insert_operation(&tx, OperationKind::Provision, Some(id), None)?;
        tx.commit()?;
        Ok((id, op))
    }

    /// Deletes a room and its history: sessions, runs and worktree records.
    /// Refused while a run is unfinished or an operation on the room is
    /// running. Journal entries keep their history without the reference.
    /// The room's ID becomes free to use again.
    pub fn delete_room(&mut self, id: RoomId) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        let busy: Option<String> = tx
            .query_row(
                "SELECT id FROM runs WHERE room_id = ?1 AND state IN ('starting', 'running')",
                [room_param(id)],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(run) = busy {
            return Err(StoreError::ActiveRun {
                room: id,
                run: parse(run)?,
            });
        }
        let running_op: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM operations WHERE room_id = ?1 AND state = 'running')",
            [room_param(id)],
            |r| r.get(0),
        )?;
        if running_op {
            return Err(StoreError::ConcurrentChange(id));
        }
        tx.execute("DELETE FROM runs WHERE room_id = ?1", [room_param(id)])?;
        tx.execute("DELETE FROM sessions WHERE room_id = ?1", [room_param(id)])?;
        tx.execute(
            "DELETE FROM room_repositories WHERE room_id = ?1",
            [room_param(id)],
        )?;
        tx.execute(
            "UPDATE operations SET room_id = NULL WHERE room_id = ?1",
            [room_param(id)],
        )?;
        let deleted = tx.execute("DELETE FROM rooms WHERE id = ?1", [room_param(id)])?;
        if deleted == 0 {
            return Err(StoreError::RoomNotFound(id));
        }
        tx.commit()?;
        Ok(())
    }

    /// Returns one room with its members.
    pub fn room(&self, id: RoomId) -> Result<Option<RoomRecord>, StoreError> {
        let raw = self
            .conn
            .query_row(
                "SELECT id, title, state, last_error, created_at, updated_at, kind, dir, pre_room \
                 FROM rooms WHERE id = ?1",
                [room_param(id)],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, bool>(8)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, title, state, last_error, created_at, updated_at, kind, dir, pre_room)) = raw
        else {
            return Ok(None);
        };
        let id = room_id(id)?;
        Ok(Some(RoomRecord {
            id,
            title,
            dir: dir.unwrap_or_else(|| id.dir_name()),
            kind: parse(kind)?,
            pre_room,
            state: parse(state)?,
            last_error,
            created_at,
            updated_at,
            members: self.members(id)?,
        }))
    }

    /// The room whose folder is `dir`, if any.
    pub fn room_by_dir(&self, dir: &str) -> Result<Option<RoomId>, StoreError> {
        let id: Option<i64> = self
            .conn
            .query_row("SELECT id FROM rooms WHERE dir = ?1", [dir], |r| r.get(0))
            .optional()?;
        id.map(room_id).transpose()
    }

    /// The folder name of a room; `room-<id>` when the room is unknown.
    pub fn room_dir_name(&self, id: RoomId) -> Result<String, StoreError> {
        let dir: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT dir FROM rooms WHERE id = ?1",
                [room_param(id)],
                |r| r.get(0),
            )
            .optional()?;
        Ok(dir.flatten().unwrap_or_else(|| id.dir_name()))
    }

    /// Returns all rooms, newest first.
    pub fn rooms(&self) -> Result<Vec<RoomRecord>, StoreError> {
        let mut stmt = self.conn.prepare("SELECT id FROM rooms ORDER BY id DESC")?;
        let ids: Vec<i64> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(room) = self.room(room_id(id)?)? {
                out.push(room);
            }
        }
        Ok(out)
    }

    fn members(&self, id: RoomId) -> Result<Vec<MemberRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT repo_id, position, base_ref, base_commit, branch, worktree_state \
             FROM room_repositories WHERE room_id = ?1 ORDER BY position",
        )?;
        let rows = stmt.query_map([room_param(id)], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, u32>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;
        rows.map(|row| {
            let (repo_id, position, base_ref, base_commit, branch, state) = row?;
            Ok(MemberRecord {
                repo_id: parse(repo_id)?,
                position,
                base_ref,
                base_commit,
                branch,
                state: parse(state)?,
            })
        })
        .collect()
    }

    /// Applies a room state-machine event. The update only succeeds if the
    /// stored state still equals the state the event was validated against.
    /// `error` replaces the room's last error (use `None` to clear it).
    pub fn apply_room_event(
        &mut self,
        id: RoomId,
        event: RoomEvent,
        error: Option<&str>,
    ) -> Result<RoomState, StoreError> {
        let tx = self.conn.transaction()?;
        let current: String = tx
            .query_row(
                "SELECT state FROM rooms WHERE id = ?1",
                [room_param(id)],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(StoreError::RoomNotFound(id))?;
        let current: RoomState = parse(current)?;
        let next = current.apply(event)?;
        let changed = tx.execute(
            &format!(
                "UPDATE rooms SET state = ?2, last_error = ?4, updated_at = {NOW} \
                 WHERE id = ?1 AND state = ?3"
            ),
            params![room_param(id), next.as_str(), current.as_str(), error],
        )?;
        if changed != 1 {
            return Err(StoreError::ConcurrentChange(id));
        }
        tx.commit()?;
        Ok(next)
    }

    /// Records a diagnostic on a room without changing its state, for
    /// example why a release was blocked.
    pub fn set_room_error(&mut self, id: RoomId, error: Option<&str>) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            &format!("UPDATE rooms SET last_error = ?2, updated_at = {NOW} WHERE id = ?1"),
            params![room_param(id), error],
        )?;
        if changed == 1 {
            Ok(())
        } else {
            Err(StoreError::RoomNotFound(id))
        }
    }

    /// Updates the progress of one room worktree.
    pub fn set_worktree_state(
        &mut self,
        room: RoomId,
        repo: &RepoId,
        state: WorktreeState,
    ) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE room_repositories SET worktree_state = ?3 WHERE room_id = ?1 AND repo_id = ?2",
            params![room_param(room), repo.as_str(), state.as_str()],
        )?;
        if changed == 1 {
            Ok(())
        } else {
            Err(StoreError::RoomNotFound(room))
        }
    }

    // ----- operations -----------------------------------------------------

    /// Journals the start of an operation.
    pub fn begin_operation(
        &mut self,
        kind: OperationKind,
        room: Option<RoomId>,
        repo: Option<&RepoId>,
    ) -> Result<OperationId, StoreError> {
        let tx = self.conn.transaction()?;
        let op = insert_operation(&tx, kind, room, repo)?;
        tx.commit()?;
        Ok(op)
    }

    /// Journals the outcome of an operation.
    pub fn finish_operation(
        &mut self,
        op: OperationId,
        outcome: Result<(), &str>,
    ) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        finish_operation_tx(&tx, op, outcome)?;
        tx.commit()?;
        Ok(())
    }

    /// Operations that were started and never finished, oldest first.
    pub fn running_operations(&self) -> Result<Vec<OperationRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, room_id, repo_id, state, error, started_at \
             FROM operations WHERE state = 'running' ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?;
        rows.map(|row| {
            let (id, kind, room, repo, state, error, started_at) = row?;
            Ok(OperationRecord {
                id,
                kind: parse(kind)?,
                room_id: room.map(room_id).transpose()?,
                repo_id: repo.map(parse).transpose()?,
                state: parse(state)?,
                error,
                started_at,
            })
        })
        .collect()
    }
}

fn finish_operation_tx(
    tx: &Transaction<'_>,
    op: OperationId,
    outcome: Result<(), &str>,
) -> Result<(), StoreError> {
    let (state, error) = match outcome {
        Ok(()) => (OperationState::Succeeded, None),
        Err(e) => (OperationState::Failed, Some(e)),
    };
    tx.execute(
        &format!(
            "UPDATE operations SET state = ?2, error = ?3, finished_at = {NOW} \
             WHERE id = ?1 AND state = 'running'"
        ),
        params![op, state.as_str(), error],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(s: &str) -> RepoId {
        RepoId::new(s).unwrap()
    }

    fn store_with_repos(ids: &[&str]) -> Store {
        let mut store = Store::open_in_memory().unwrap();
        for id in ids {
            let op = store
                .begin_clone(&repo(id), "https://example.invalid/x.git", false)
                .unwrap();
            store.finish_clone(op, &repo(id), Ok(())).unwrap();
        }
        store
    }

    #[test]
    fn clone_lifecycle_and_duplicates() {
        let mut store = Store::open_in_memory().unwrap();
        let op = store.begin_clone(&repo("frontend"), "u", true).unwrap();
        assert_eq!(store.running_operations().unwrap().len(), 1);
        assert_eq!(
            store.repository(&repo("frontend")).unwrap().unwrap().state,
            RepoState::Cloning
        );
        store
            .finish_clone(op, &repo("frontend"), Err("boom"))
            .unwrap();
        let rec = store.repository(&repo("frontend")).unwrap().unwrap();
        assert_eq!(rec.state, RepoState::CloneFailed);
        assert_eq!(rec.last_error.as_deref(), Some("boom"));
        assert!(rec.is_frontend);
        assert!(store.running_operations().unwrap().is_empty());
        assert!(matches!(
            store.begin_clone(&repo("frontend"), "u", false),
            Err(StoreError::RepositoryExists(_))
        ));
    }

    #[test]
    fn room_creation_orders_members_and_names_branches() {
        let mut store = store_with_repos(&["backend", "frontend"]);
        let members = [
            NewMember {
                repo_id: repo("frontend"),
                base_ref: "origin/main".into(),
                base_commit: "a".repeat(40),
            },
            NewMember {
                repo_id: repo("backend"),
                base_ref: "main".into(),
                base_commit: "b".repeat(40),
            },
        ];
        let (id, _op) = store
            .create_room(&NewRoom::titled("Fix login"), &members)
            .unwrap();
        let room = store.room(id).unwrap().unwrap();
        assert_eq!(room.state, RoomState::Provisioning);
        assert_eq!(room.members[0].repo_id, repo("frontend"));
        assert_eq!(room.members[1].repo_id, repo("backend"));
        assert!(
            room.members
                .iter()
                .all(|m| m.branch.as_deref() == Some("feat/fix-login"))
        );
        assert!(
            room.members
                .iter()
                .all(|m| m.state == WorktreeState::Pending)
        );
        assert!(!room.pre_room);
        assert_eq!(store.rooms().unwrap().len(), 1);
    }

    #[test]
    fn pre_room_members_have_no_branch() {
        let mut store = store_with_repos(&["frontend"]);
        let new = NewRoom {
            branch: Some("feat/ignored"),
            pre_room: true,
            ..NewRoom::titled("Try an idea")
        };
        let (id, _op) = store
            .create_room(
                &new,
                &[NewMember {
                    repo_id: repo("frontend"),
                    base_ref: "origin/main".into(),
                    base_commit: "a".repeat(40),
                }],
            )
            .unwrap();
        let room = store.room(id).unwrap().unwrap();
        assert!(room.pre_room);
        assert_eq!(room.members[0].branch, None);
    }

    #[test]
    fn room_events_follow_state_machine() {
        let mut store = store_with_repos(&["frontend"]);
        let (id, op) = store
            .create_room(
                &NewRoom::titled("t"),
                &[NewMember {
                    repo_id: repo("frontend"),
                    base_ref: "main".into(),
                    base_commit: "c".repeat(40),
                }],
            )
            .unwrap();
        assert!(matches!(
            store.apply_room_event(id, RoomEvent::Close, None),
            Err(StoreError::Transition(_))
        ));
        assert_eq!(
            store
                .apply_room_event(id, RoomEvent::ProvisionSucceeded, None)
                .unwrap(),
            RoomState::Ready
        );
        store.finish_operation(op, Ok(())).unwrap();
        store.set_room_error(id, Some("note")).unwrap();
        assert_eq!(
            store.room(id).unwrap().unwrap().last_error.as_deref(),
            Some("note")
        );
        let missing = RoomId::new(999).unwrap();
        assert!(matches!(
            store.apply_room_event(missing, RoomEvent::Close, None),
            Err(StoreError::RoomNotFound(_))
        ));
    }

    #[test]
    fn room_ids_are_never_reused() {
        let mut store = store_with_repos(&["frontend"]);
        let member = [NewMember {
            repo_id: repo("frontend"),
            base_ref: "main".into(),
            base_commit: "c".repeat(40),
        }];
        let (a, _) = store.create_room(&NewRoom::titled("a"), &member).unwrap();
        store
            .conn
            .execute("DELETE FROM operations WHERE room_id = ?1", [room_param(a)])
            .unwrap();
        store
            .conn
            .execute(
                "DELETE FROM room_repositories WHERE room_id = ?1",
                [room_param(a)],
            )
            .unwrap();
        store
            .conn
            .execute("DELETE FROM rooms WHERE id = ?1", [room_param(a)])
            .unwrap();
        let (b, _) = store.create_room(&NewRoom::titled("b"), &member).unwrap();
        assert!(b.get() > a.get());
    }
}
