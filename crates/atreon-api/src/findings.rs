//! Findings and handoff routes.

use atreon_core::{FindingId, RepoId, RoomId, SessionId, SessionScope};
use atreon_findings::{
    FilesError, Finding, FindingEntry, FindingStatus, FindingType, HandoffEdit, NewFinding, Origin,
    PromptContext, PromptRepo, RepoAccess, Severity, render_prompt,
};
use atreon_store::RoomRecord;
use atreon_workspace::Workspace;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;

use crate::dto::{
    CreateFinding, FindingDto, FindingsDto, HandoffDto, HandoffPreview, HandoffPreviewRequest,
    InvalidFindingDto, SetFindingStatus,
};
use crate::routes::{blocking, parse_scope, repo_id, room_id};
use crate::{ApiError, AppState};

fn members(record: &RoomRecord) -> Vec<RepoId> {
    record.members.iter().map(|m| m.repo_id.clone()).collect()
}

fn finding_dto(finding: Finding) -> FindingDto {
    FindingDto {
        file: finding.file_name(),
        finding,
    }
}

fn parse<T: std::str::FromStr<Err = String>>(raw: &str) -> Result<T, ApiError> {
    raw.parse().map_err(ApiError::invalid)
}

pub(crate) async fn list_findings(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<FindingsDto>, ApiError> {
    blocking(&state, move |inner| {
        let room = room_id(id)?;
        let ws = inner.workspace();
        let record = ws.room(room)?;
        let mut out = FindingsDto {
            findings: Vec::new(),
            invalid: Vec::new(),
        };
        for entry in ws.room_files(room).findings(&members(&record))? {
            match entry {
                FindingEntry::Valid(f) => out.findings.push(finding_dto(f)),
                FindingEntry::Invalid { file, error } => {
                    out.invalid.push(InvalidFindingDto { file, error });
                }
            }
        }
        Ok(Json(out))
    })
    .await
}

pub(crate) async fn create_finding(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(body): Json<CreateFinding>,
) -> Result<(StatusCode, Json<FindingDto>), ApiError> {
    blocking(&state, move |inner| {
        let room = room_id(id)?;
        let new = NewFinding {
            repository: repo_id(&body.repository)?,
            kind: parse::<FindingType>(&body.kind)?,
            severity: parse::<Severity>(&body.severity)?,
            origin: Origin::Operator,
            title: body.title,
            description: body.description,
            location: body.location,
            action: body.action,
        };
        let ws = inner.workspace();
        let record = ws.room(room)?;
        let finding = ws.room_files(room).add_finding(new, &members(&record))?;
        Ok((StatusCode::CREATED, Json(finding_dto(finding))))
    })
    .await
}

pub(crate) async fn set_finding_status(
    State(state): State<AppState>,
    Path((id, finding)): Path<(u64, String)>,
    Json(body): Json<SetFindingStatus>,
) -> Result<Json<FindingDto>, ApiError> {
    blocking(&state, move |inner| {
        let room = room_id(id)?;
        let finding: FindingId = finding
            .parse()
            .map_err(|e: atreon_core::IdError| ApiError::invalid(e.to_string()))?;
        let status = parse::<FindingStatus>(&body.status)?;
        let ws = inner.workspace();
        let record = ws.room(room)?;
        let updated = ws
            .room_files(room)
            .set_status(finding, status, &members(&record))?;
        Ok(Json(finding_dto(updated)))
    })
    .await
}

pub(crate) async fn get_handoff(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<HandoffDto>, ApiError> {
    blocking(&state, move |inner| {
        let room = room_id(id)?;
        let ws = inner.workspace();
        ws.room(room)?;
        let dto = match ws.room_files(room).handoff() {
            Ok(h) => HandoffDto {
                handoff: Some(h),
                error: None,
            },
            Err(e @ (FilesError::InvalidHandoff(_) | FilesError::MissingHandoff)) => HandoffDto {
                handoff: None,
                error: Some(e.to_string()),
            },
            Err(e) => return Err(e.into()),
        };
        Ok(Json(dto))
    })
    .await
}

pub(crate) async fn save_handoff(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(body): Json<HandoffEdit>,
) -> Result<Json<HandoffDto>, ApiError> {
    blocking(&state, move |inner| {
        let room = room_id(id)?;
        let ws = inner.workspace();
        let record = ws.room(room)?;
        if let Some(session) = body.source_session_id {
            ws.store()
                .session(session)?
                .filter(|s| s.room_id == room)
                .ok_or_else(|| {
                    ApiError::invalid(format!("session {session} is not in this room"))
                })?;
        }
        if let Some(run) = body.source_run_id {
            ws.store()
                .run(run)?
                .filter(|r| r.room_id == room)
                .ok_or_else(|| ApiError::invalid(format!("run {run} is not in this room")))?;
        }
        let saved = ws
            .room_files(room)
            .save_handoff(body, &members(&record), "operator")?;
        Ok(Json(HandoffDto {
            handoff: Some(saved),
            error: None,
        }))
    })
    .await
}

/// Only tools that accept an initial prompt can start from a handoff.
fn require_prompt_tool(tool: &str) -> Result<(), ApiError> {
    match tool {
        atreon_adapters::CLAUDE_CODE | atreon_adapters::CODEX | atreon_adapters::OPENCODE => Ok(()),
        atreon_adapters::SHELL => Err(ApiError::invalid(
            "the shell does not accept a handoff; choose an agent",
        )),
        other => Err(ApiError::invalid(format!("unsupported tool {other:?}"))),
    }
}

/// The exact initial prompt a new session of `room` would receive from the
/// current handoff, for this tool, anchor and scope. `describe_repositories`
/// adds each worktree's path and branch and says they work together.
pub(crate) fn handoff_text(
    ws: &Workspace,
    room: RoomId,
    tool: &str,
    anchor: &RepoId,
    scope: SessionScope,
    describe_repositories: bool,
) -> Result<String, ApiError> {
    require_prompt_tool(tool)?;
    let record = ws.room(room)?;
    let members = members(&record);
    if !members.contains(anchor) {
        return Err(ApiError::invalid(format!(
            "repository {anchor} is not part of room {room}"
        )));
    }
    let grants_others = scope == SessionScope::Room && members.len() > 1;
    if grants_others && tool == atreon_adapters::OPENCODE {
        return Err(ApiError::invalid(
            "OpenCode cannot be granted other worktrees; choose anchor-only access \
             (the handoff can still describe the other repositories)",
        ));
    }
    let files = ws.room_files(room);
    let handoff = files.handoff()?;
    if handoff.is_empty() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "handoff_empty",
            "the handoff is empty; fill it in before starting a session from it",
        ));
    }
    // The anchor first, then the other repositories in room order.
    let mut ordered: Vec<_> = record
        .members
        .iter()
        .filter(|m| &m.repo_id == anchor)
        .collect();
    ordered.extend(record.members.iter().filter(|m| &m.repo_id != anchor));
    let repositories: Vec<PromptRepo> = ordered
        .into_iter()
        .map(|m| PromptRepo {
            id: m.repo_id.clone(),
            path: ws.worktree_path(room, &m.repo_id).display().to_string(),
            branch: m.branch.clone(),
            access: if &m.repo_id == anchor {
                RepoAccess::Current
            } else if grants_others {
                RepoAccess::Added
            } else {
                RepoAccess::NotGranted
            },
        })
        .collect();
    let findings: Vec<Finding> = files
        .findings(&members)?
        .into_iter()
        .filter_map(|e| match e {
            FindingEntry::Valid(f) => Some(f),
            FindingEntry::Invalid { .. } => None,
        })
        .collect();
    Ok(render_prompt(
        &handoff,
        &PromptContext {
            room,
            room_title: &record.title,
            repositories: &repositories,
            describe_repositories,
            findings: &findings,
        },
    ))
}

/// Validates a launch from the handoff: new session, supporting tool, and
/// exactly the text the operator confirmed.
pub(crate) fn confirmed_handoff(
    ws: &Workspace,
    room: RoomId,
    tool: &str,
    anchor: &RepoId,
    scope: SessionScope,
    describe_repositories: bool,
    confirmed: &str,
) -> Result<String, ApiError> {
    let current = handoff_text(ws, room, tool, anchor, scope, describe_repositories)?;
    if current != confirmed {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "handoff_changed",
            "the handoff, its findings or the room changed since the preview; review it again",
        ));
    }
    Ok(current)
}

pub(crate) async fn preview_handoff(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(body): Json<HandoffPreviewRequest>,
) -> Result<Json<HandoffPreview>, ApiError> {
    blocking(&state, move |inner| {
        let room = room_id(id)?;
        let ws = inner.workspace();
        // A resumed session keeps its anchor and scope.
        let (anchor, scope, resume_session) = match body.resume_session.as_deref() {
            Some(raw) => {
                let sid: SessionId = raw
                    .parse()
                    .map_err(|e: atreon_core::IdError| ApiError::invalid(e.to_string()))?;
                let session = ws
                    .store()
                    .session(sid)?
                    .filter(|s| s.room_id == room)
                    .ok_or_else(|| {
                        ApiError::new(
                            StatusCode::NOT_FOUND,
                            "not_found",
                            "no such session in this room",
                        )
                    })?;
                if session.tool != body.tool || session.native_session_id.is_none() {
                    return Err(ApiError::invalid(format!(
                        "session {sid} cannot be continued with {}",
                        body.tool
                    )));
                }
                (session.anchor_repo, session.scope, Some(sid.to_string()))
            }
            None => {
                let anchor = body
                    .anchor
                    .as_deref()
                    .ok_or_else(|| ApiError::invalid("anchor is required"))?;
                (repo_id(anchor)?, parse_scope(body.scope.as_deref())?, None)
            }
        };
        let text = handoff_text(
            &ws,
            room,
            &body.tool,
            &anchor,
            scope,
            body.describe_repositories,
        )?;
        Ok(Json(HandoffPreview {
            tool: body.tool,
            anchor: anchor.to_string(),
            scope: scope.to_string(),
            resume_session,
            describe_repositories: body.describe_repositories,
            text,
        }))
    })
    .await
}
