//! JSON request and response bodies.

use std::path::Path;

use atreon_store::{MemberRecord, RepositoryRecord, RoomRecord, RunRecord};
use atreon_workspace::{ReleasePlan, Workspace};
use serde::{Deserialize, Serialize};

use crate::InstanceInfo;

#[derive(Serialize)]
pub(crate) struct InstanceDto {
    pub name: String,
    pub id: String,
    pub version: String,
    pub docs_url: Option<String>,
}

impl From<&InstanceInfo> for InstanceDto {
    fn from(i: &InstanceInfo) -> Self {
        Self {
            name: i.name.to_string(),
            id: i.id.to_string(),
            version: i.version.clone(),
            docs_url: i.docs_url.clone(),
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
    /// Preferred branch or the clone's origin/HEAD for new rooms.
    pub preferred_base: Option<String>,
    pub default_base: Option<String>,
}

impl RepositoryDto {
    pub fn new(r: RepositoryRecord, ws: &Workspace) -> Self {
        let default_base = if r.state == atreon_core::RepoState::Ready {
            ws.default_base(&r.id).unwrap_or(None)
        } else {
            None
        };
        Self {
            preferred_base: ws.store().preferred_base(&r.id).unwrap_or(None),
            default_base,
            ..r.into()
        }
    }
}

/// A branch a room could continue, from `GET /repositories/{id}/branches`.
#[derive(Serialize)]
pub(crate) struct RepoBranchDto {
    pub name: String,
    pub local: bool,
    pub remote: bool,
    pub in_use: bool,
}

impl From<atreon_workspace::BranchInfo> for RepoBranchDto {
    fn from(b: atreon_workspace::BranchInfo) -> Self {
        Self {
            name: b.name,
            local: b.local,
            remote: b.remote,
            in_use: b.in_use,
        }
    }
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
            default_base: None,
            preferred_base: None,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct MemberDto {
    pub repo_id: String,
    pub base_ref: String,
    pub base_commit: String,
    /// `null` in a pre-room: its worktree is detached at `base_commit`.
    pub branch: Option<String>,
    pub state: String,
    pub path: String,
}

#[derive(Serialize)]
pub(crate) struct RoomDto {
    pub id: u64,
    pub title: String,
    /// The room's folder name; its docs page is `<docs_url>/rooms/<dir>`.
    pub dir: String,
    pub kind: String,
    /// A pre-room: short-lived, no branch, no plan, not on the docs site.
    pub pre_room: bool,
    pub state: String,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub members: Vec<MemberDto>,
    /// The unfinished agent run, if any.
    pub active_run: Option<String>,
    /// The unfinished console (manual shell beside the agent), if any.
    pub active_console: Option<String>,
    /// State of the newest agent run; `null` before the first session.
    pub last_run_state: Option<String>,
    /// A pre-room's proposal (verdict, feedback, rooms to open), once its
    /// agent has written one. The web UI polls the room list, so a new
    /// proposal reaches open tabs within one refresh. Text in it is the
    /// agent's: show it as text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal: Option<atreon_findings::Proposal>,
    /// Why `proposal.json` could not be read, if it is invalid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal_error: Option<String>,
}

impl RoomDto {
    pub fn new(ws: &Workspace, t: RoomRecord) -> Result<Self, atreon_store::StoreError> {
        let active_run = ws.store().active_run(t.id)?.map(|r| r.to_string());
        let active_console = ws.store().active_console(t.id)?.map(|r| r.to_string());
        let last_run_state = ws.store().last_run_state(t.id)?.map(|s| s.to_string());
        let (proposal, proposal_error) = if t.pre_room {
            match ws.room_files(t.id).proposal() {
                Ok(p) => (p.filter(|p| !p.is_blank()), None),
                Err(e) => (None, Some(e.to_string())),
            }
        } else {
            (None, None)
        };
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
        Ok(Self {
            id: t.id.get(),
            title: t.title,
            dir: t.dir,
            kind: t.kind.to_string(),
            pre_room: t.pre_room,
            state: t.state.to_string(),
            last_error: t.last_error,
            created_at: t.created_at,
            updated_at: t.updated_at,
            members,
            active_run,
            active_console,
            last_run_state,
            proposal,
            proposal_error,
        })
    }
}

#[derive(Serialize)]
pub(crate) struct RunDto {
    pub id: String,
    pub session_id: String,
    pub room_id: u64,
    pub state: String,
    pub program: String,
    pub cwd: String,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<i32>,
    pub error: Option<String>,
    pub log_truncated: bool,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub tool_version: Option<String>,
    /// The session's tool; set where a single run is shown.
    pub tool: Option<String>,
    /// 1 when this run started its session, 2 or more when it continued it.
    pub session_run: Option<u32>,
    /// A console: the manual shell beside the agent.
    pub console: bool,
}

impl RunDto {
    /// A run with its tool and position in its session.
    pub fn detailed(run: RunRecord, store: &atreon_store::Store) -> Self {
        let position = store.run_in_session(run.id).ok().flatten();
        let mut dto = Self::from(run);
        if let Some((tool, number)) = position {
            dto.tool = Some(tool);
            dto.session_run = Some(number);
        }
        dto
    }
}

impl From<RunRecord> for RunDto {
    fn from(r: RunRecord) -> Self {
        Self {
            id: r.id.to_string(),
            session_id: r.session_id.to_string(),
            room_id: r.room_id.get(),
            state: r.state.to_string(),
            program: r.program,
            cwd: r.cwd,
            exit_code: r.exit_code,
            exit_signal: r.exit_signal,
            error: r.error,
            log_truncated: r.log_truncated,
            started_at: r.started_at,
            ended_at: r.ended_at,
            tool_version: r.tool_version,
            tool: None,
            session_run: None,
            console: r.console,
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
    pub room_id: u64,
    pub blocked: bool,
    pub worktrees: Vec<WorktreeCheckDto>,
}

impl From<ReleasePlan> for ReleasePlanDto {
    fn from(p: ReleasePlan) -> Self {
        let display = |p: &Path| p.display().to_string();
        Self {
            room_id: p.room.get(),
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

/// What deleting a room would remove and keep, and what blocks it.
#[derive(Serialize)]
pub(crate) struct DeletePlanDto {
    pub room_id: u64,
    pub title: String,
    pub state: String,
    /// Blocked for a reason other than running sessions.
    pub blocked: bool,
    /// One line per reason, when blocked.
    pub blockers: Vec<String>,
    /// The room's agent run or console is running; deleting stops it
    /// first (`stop_runs`).
    pub active_runs: bool,
    /// Worktrees removed first (with ignored files that go with them).
    pub worktrees: Vec<WorktreeCheckDto>,
    pub findings: usize,
    pub sessions: usize,
    pub runs: usize,
    /// Branches that are kept, one per repository.
    pub branches: Vec<BranchDto>,
}

#[derive(Serialize)]
pub(crate) struct BranchDto {
    pub repo_id: String,
    pub branch: String,
}

/// What discarding a pre-room deletes, and what blocks it.
#[derive(Serialize)]
pub(crate) struct DiscardPlanDto {
    pub room_id: u64,
    pub title: String,
    /// Blocked for a reason other than running sessions.
    pub blocked: bool,
    /// One line per reason, when blocked.
    pub blockers: Vec<String>,
    /// The agent run or console is running; discarding stops it first
    /// (`stop_runs`).
    pub active_runs: bool,
    pub worktrees: Vec<DiscardWorktreeDto>,
}

#[derive(Serialize)]
pub(crate) struct DiscardWorktreeDto {
    pub repo_id: String,
    pub path: String,
    /// Changes and commits the discard deletes, one line each.
    pub losses: Vec<String>,
    /// Ignored files deleted with the worktree.
    pub ignored: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DiscardRoom {
    /// Stop the pre-room's agent run and console first, if they are running.
    #[serde(default)]
    pub stop_runs: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeleteRoom {
    /// Must be the room ID, as typed by the operator.
    pub confirm: String,
    /// Stop the room's agent run and console first, if they are running.
    #[serde(default)]
    pub stop_runs: bool,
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
pub(crate) struct RetryClone {
    /// A different remote URL to clone from; the recorded one when absent.
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RoomMember {
    pub repo_id: String,
    /// Ignored, and may be left out, when the room starts from an
    /// existing branch.
    #[serde(default)]
    pub base_ref: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateRoom {
    pub title: String,
    pub repositories: Vec<RoomMember>,
    /// An explicit room ID; the next free one when absent.
    #[serde(default)]
    pub id: Option<u64>,
    /// `feature` (default), `bug`, `room` or `hotfix`.
    #[serde(default)]
    pub kind: Option<String>,
    /// The branch of every worktree; `<kind prefix>/<title slug>` when
    /// absent or blank.
    #[serde(default)]
    pub branch: Option<String>,
    /// Work on `branch` as it already is: each worktree checks out the
    /// local branch, or creates it from `origin/<branch>`.
    #[serde(default)]
    pub existing_branch: bool,
    /// Create a pre-room: worktrees detached at each base commit, no
    /// branch. `branch` and `existing_branch` must be unset.
    #[serde(default)]
    pub pre_room: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Launch {
    pub tool: String,
    /// Required for a new session; must match the session when resuming.
    #[serde(default)]
    pub anchor: Option<String>,
    /// `room` (default: every room worktree) or `anchor` (only the anchor).
    #[serde(default)]
    pub scope: Option<String>,
    /// Continue this session (native resume) instead of starting a new one.
    #[serde(default)]
    pub resume_session: Option<String>,
    pub idempotency_key: String,
    pub rows: u16,
    pub cols: u16,
    /// Tell the agent how to record findings (default true).
    #[serde(default = "default_true")]
    pub agent_instructions: bool,
    /// Start from the handoff generated from the room plan: the exact text
    /// the operator confirmed, as returned by the preview. Refused if it
    /// changed since.
    #[serde(default)]
    pub handoff_prompt: Option<String>,
    /// The `describe_repositories` choice the handoff preview was made with.
    #[serde(default)]
    pub handoff_describe_repositories: bool,
}

/// Opens the room's console: a shell in one of its worktrees, beside the
/// agent.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OpenConsole {
    pub anchor: String,
    pub idempotency_key: String,
    pub rows: u16,
    pub cols: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StartSignIn {
    pub rows: u16,
    pub cols: u16,
}

/// A tool's sign-in terminal. Attach to `run` with the terminal WebSocket.
#[derive(Serialize)]
pub(crate) struct SignInDto {
    pub tool: String,
    pub run: String,
    pub running: bool,
    /// Exit code once it ended; 0 usually means signed in.
    pub exit_code: Option<i32>,
}

#[derive(Serialize)]
pub(crate) struct SkillRootDto {
    pub path: String,
    pub tools: Vec<&'static str>,
    pub exists: bool,
}

#[derive(Serialize)]
pub(crate) struct SkillDto {
    pub name: String,
    pub description: Option<String>,
    pub locations: Vec<String>,
    pub tools: Vec<&'static str>,
    pub problems: Vec<String>,
}

/// A new global skill: the hub writes `SKILL.md` with this front matter
/// and body to the folders of the chosen agents.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateSkill {
    pub name: String,
    pub description: String,
    pub body: String,
    pub tools: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct SkillCopyDto {
    pub location: String,
    pub tools: Vec<&'static str>,
    pub read_only: bool,
    pub has_other_files: bool,
}

/// A skill opened for editing.
#[derive(Serialize)]
pub(crate) struct SkillDetailDto {
    pub name: String,
    pub description: String,
    pub body: String,
    pub copies: Vec<SkillCopyDto>,
    pub copies_differ: bool,
    /// Sent back on save; the save is refused if a copy changed since.
    pub version: String,
}

impl From<atreon_adapters::SkillDetail> for SkillDetailDto {
    fn from(d: atreon_adapters::SkillDetail) -> Self {
        Self {
            name: d.name,
            description: d.description,
            body: d.body,
            copies: d
                .copies
                .into_iter()
                .map(|c| SkillCopyDto {
                    location: c.location,
                    tools: c.tools,
                    read_only: c.read_only,
                    has_other_files: c.has_other_files,
                })
                .collect(),
            copies_differ: d.copies_differ,
            version: d.version,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateSkill {
    pub description: String,
    pub body: String,
    pub tools: Vec<String>,
    pub version: String,
}

#[derive(Deserialize)]
pub(crate) struct DeleteSkill {
    /// `SkillDetail::version` the operator confirmed.
    pub version: String,
}

/// What saving or deleting a skill changed.
#[derive(Serialize)]
pub(crate) struct SkillChangeDto {
    /// Skill directories written, as shown to the operator.
    pub written: Vec<String>,
    /// Skill directories removed.
    pub removed: Vec<String>,
}

impl From<atreon_adapters::SkillChange> for SkillChangeDto {
    fn from(c: atreon_adapters::SkillChange) -> Self {
        Self {
            written: c.written,
            removed: c.removed,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct CreatedSkillDto {
    /// Skill directories written, as shown to the operator.
    pub locations: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct SkillsDto {
    /// Where each agent looks for global skills.
    pub roots: Vec<SkillRootDto>,
    pub skills: Vec<SkillDto>,
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HandoffPreviewRequest {
    pub tool: String,
    /// Required for a new session; a resumed session keeps its own.
    #[serde(default)]
    pub anchor: Option<String>,
    /// Preview the handoff sent into this existing session instead.
    #[serde(default)]
    pub resume_session: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    /// List every room worktree with its path and say they work together.
    #[serde(default)]
    pub describe_repositories: bool,
}

#[derive(Serialize)]
pub(crate) struct HandoffPreview {
    pub tool: String,
    pub anchor: String,
    pub scope: String,
    pub resume_session: Option<String>,
    pub describe_repositories: bool,
    pub text: String,
}

/// The script sheet of one repository of a room.
#[derive(Serialize)]
pub(crate) struct RepoScriptsDto {
    pub repository: atreon_core::RepoId,
    /// `None` while no agent has reviewed the repository.
    pub updated_at: Option<String>,
    pub updated_by: Option<String>,
    pub scripts: Vec<atreon_findings::Script>,
    /// Why the stored sheet can't be read.
    pub error: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct FindingDto {
    #[serde(flatten)]
    pub finding: atreon_findings::Finding,
    pub file: String,
}

#[derive(Serialize)]
pub(crate) struct InvalidFindingDto {
    pub file: String,
    pub error: String,
}

#[derive(Serialize)]
pub(crate) struct FindingsDto {
    pub findings: Vec<FindingDto>,
    pub invalid: Vec<InvalidFindingDto>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateFinding {
    pub repository: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub severity: String,
    pub title: String,
    pub description: String,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetFindingStatus {
    pub status: String,
}

#[derive(Serialize)]
pub(crate) struct ToolDto {
    pub name: String,
    pub available: bool,
    pub program: Option<String>,
    pub version: Option<String>,
    pub tested: bool,
    pub credentials_found: Option<bool>,
    pub supports_resume: bool,
    pub supports_extra_dirs: bool,
    pub supports_initial_prompt: bool,
    pub supports_system_prompt: bool,
    pub problem: Option<String>,
}

impl From<atreon_adapters::ToolStatus> for ToolDto {
    fn from(t: atreon_adapters::ToolStatus) -> Self {
        Self {
            name: t.name.to_owned(),
            available: t.available,
            program: t.program.map(|p| p.display().to_string()),
            version: t.version,
            tested: t.tested,
            credentials_found: t.credentials_found,
            supports_resume: t.supports_resume,
            supports_extra_dirs: t.supports_extra_dirs,
            supports_initial_prompt: t.supports_initial_prompt,
            supports_system_prompt: t.supports_system_prompt,
            problem: t.problem,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct SessionDto {
    pub id: String,
    pub tool: String,
    pub anchor_repo: String,
    pub scope: String,
    pub native_session_id: Option<String>,
    pub created_at: String,
    pub runs: usize,
    pub last_run: Option<RunDto>,
}
