//! JSON request and response bodies.

use std::path::Path;

use aim_store::{MemberRecord, RepositoryRecord, RunRecord, TaskRecord};
use aim_workspace::{ReleasePlan, Workspace};
use serde::{Deserialize, Serialize};

use crate::InstanceInfo;

#[derive(Serialize)]
pub(crate) struct InstanceDto {
    pub name: String,
    pub id: String,
    pub version: String,
}

impl From<&InstanceInfo> for InstanceDto {
    fn from(i: &InstanceInfo) -> Self {
        Self {
            name: i.name.to_string(),
            id: i.id.to_string(),
            version: i.version.clone(),
        }
    }
}

#[derive(Serialize)]
pub(crate) struct RepositoryDto {
    pub id: String,
    pub remote_url: String,
    pub is_frontend: bool,
    pub state: String,
    pub last_error: Option<String>,
    pub created_at: String,
}

impl From<RepositoryRecord> for RepositoryDto {
    fn from(r: RepositoryRecord) -> Self {
        Self {
            id: r.id.to_string(),
            remote_url: r.remote_url,
            is_frontend: r.is_frontend,
            state: r.state.to_string(),
            last_error: r.last_error,
            created_at: r.created_at,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct MemberDto {
    pub repo_id: String,
    pub base_ref: String,
    pub base_commit: String,
    pub branch: String,
    pub state: String,
    pub path: String,
}

#[derive(Serialize)]
pub(crate) struct TaskDto {
    pub id: u64,
    pub title: String,
    pub state: String,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub members: Vec<MemberDto>,
    pub active_run: Option<String>,
}

impl TaskDto {
    pub fn new(ws: &Workspace, t: TaskRecord, active_run: Option<String>) -> Self {
        let members = t
            .members
            .into_iter()
            .map(|m: MemberRecord| MemberDto {
                path: ws.worktree_path(t.id, &m.repo_id).display().to_string(),
                repo_id: m.repo_id.to_string(),
                base_ref: m.base_ref,
                base_commit: m.base_commit,
                branch: m.branch,
                state: m.state.to_string(),
            })
            .collect();
        Self {
            id: t.id.get(),
            title: t.title,
            state: t.state.to_string(),
            last_error: t.last_error,
            created_at: t.created_at,
            updated_at: t.updated_at,
            members,
            active_run,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct RunDto {
    pub id: String,
    pub session_id: String,
    pub task_id: u64,
    pub state: String,
    pub program: String,
    pub cwd: String,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<i32>,
    pub error: Option<String>,
    pub log_truncated: bool,
    pub started_at: String,
    pub ended_at: Option<String>,
}

impl From<RunRecord> for RunDto {
    fn from(r: RunRecord) -> Self {
        Self {
            id: r.id.to_string(),
            session_id: r.session_id.to_string(),
            task_id: r.task_id.get(),
            state: r.state.to_string(),
            program: r.program,
            cwd: r.cwd,
            exit_code: r.exit_code,
            exit_signal: r.exit_signal,
            error: r.error,
            log_truncated: r.log_truncated,
            started_at: r.started_at,
            ended_at: r.ended_at,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct WorktreeCheckDto {
    pub repo_id: String,
    pub path: String,
    pub blockers: Vec<String>,
    pub ignored: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct ReleasePlanDto {
    pub task_id: u64,
    pub blocked: bool,
    pub worktrees: Vec<WorktreeCheckDto>,
}

impl From<ReleasePlan> for ReleasePlanDto {
    fn from(p: ReleasePlan) -> Self {
        let display = |p: &Path| p.display().to_string();
        Self {
            task_id: p.task.get(),
            blocked: p.is_blocked(),
            worktrees: p
                .worktrees
                .into_iter()
                .map(|w| WorktreeCheckDto {
                    repo_id: w.repo_id.to_string(),
                    path: display(&w.path),
                    blockers: w.blockers.iter().map(ToString::to_string).collect(),
                    ignored: w.ignored.iter().map(|p| display(p)).collect(),
                })
                .collect(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateRepository {
    /// Optional; derived from the URL when absent or blank.
    #[serde(default)]
    pub id: Option<String>,
    pub url: String,
    #[serde(default)]
    pub frontend: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TaskMember {
    pub repo_id: String,
    pub base_ref: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateTask {
    pub title: String,
    pub repositories: Vec<TaskMember>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Launch {
    pub tool: String,
    pub anchor: String,
    pub idempotency_key: String,
    pub rows: u16,
    pub cols: u16,
}
