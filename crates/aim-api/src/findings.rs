//! Findings and handoff routes.

use aim_core::{FindingId, RepoId, SessionScope, TaskId};
use aim_findings::{
    FilesError, Finding, FindingEntry, FindingStatus, FindingType, HandoffEdit, NewFinding, Origin,
    PromptContext, Severity, render_prompt,
};
use aim_store::TaskRecord;
use aim_workspace::Workspace;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;

use crate::dto::{
    CreateFinding, FindingDto, FindingsDto, HandoffDto, HandoffPreview, HandoffPreviewRequest,
    InvalidFindingDto, SetFindingStatus,
};
use crate::routes::{blocking, parse_scope, repo_id, task_id};
use crate::{ApiError, AppState};

fn members(record: &TaskRecord) -> Vec<RepoId> {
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
        let task = task_id(id)?;
        let ws = inner.workspace();
        let record = ws.task(task)?;
        let mut out = FindingsDto {
            findings: Vec::new(),
            invalid: Vec::new(),
        };
        for entry in ws.task_files(task).findings(&members(&record))? {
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
        let task = task_id(id)?;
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
        let record = ws.task(task)?;
        let finding = ws.task_files(task).add_finding(new, &members(&record))?;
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
        let task = task_id(id)?;
        let finding: FindingId = finding
            .parse()
            .map_err(|e: aim_core::IdError| ApiError::invalid(e.to_string()))?;
        let status = parse::<FindingStatus>(&body.status)?;
        let ws = inner.workspace();
        let record = ws.task(task)?;
        let updated = ws
            .task_files(task)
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
        let task = task_id(id)?;
        let ws = inner.workspace();
        ws.task(task)?;
        let dto = match ws.task_files(task).handoff() {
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
        let task = task_id(id)?;
        let ws = inner.workspace();
        let record = ws.task(task)?;
        if let Some(session) = body.source_session_id {
            ws.store()
                .session(session)?
                .filter(|s| s.task_id == task)
                .ok_or_else(|| {
                    ApiError::invalid(format!("session {session} is not in this task"))
                })?;
        }
        if let Some(run) = body.source_run_id {
            ws.store()
                .run(run)?
                .filter(|r| r.task_id == task)
                .ok_or_else(|| ApiError::invalid(format!("run {run} is not in this task")))?;
        }
        let saved = ws.task_files(task).save_handoff(body, &members(&record))?;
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
        aim_adapters::CLAUDE_CODE | aim_adapters::CODEX => Ok(()),
        aim_adapters::SHELL => Err(ApiError::invalid(
            "the shell does not accept a handoff; choose an agent",
        )),
        other => Err(ApiError::invalid(format!("unsupported tool {other:?}"))),
    }
}

/// The exact initial prompt a new session of `task` would receive from the
/// current handoff, for this anchor and scope.
pub(crate) fn handoff_text(
    ws: &Workspace,
    task: TaskId,
    anchor: &RepoId,
    scope: SessionScope,
) -> Result<String, ApiError> {
    let record = ws.task(task)?;
    let members = members(&record);
    if !members.contains(anchor) {
        return Err(ApiError::invalid(format!(
            "repository {anchor} is not part of task {task}"
        )));
    }
    let files = ws.task_files(task);
    let handoff = files.handoff()?;
    if handoff.is_empty() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "handoff_empty",
            "the handoff is empty; fill it in before starting a session from it",
        ));
    }
    let others: Vec<RepoId> = members.iter().filter(|r| *r != anchor).cloned().collect();
    let (extra, inaccessible) = match scope {
        SessionScope::Task => (others, Vec::new()),
        SessionScope::Anchor => (Vec::new(), others),
    };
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
            task,
            task_title: &record.title,
            anchor,
            extra: &extra,
            inaccessible: &inaccessible,
            findings: &findings,
        },
    ))
}

/// Validates a launch from the handoff: new session, supporting tool, and
/// exactly the text the operator confirmed.
pub(crate) fn confirmed_handoff(
    ws: &Workspace,
    task: TaskId,
    tool: &str,
    anchor: &RepoId,
    scope: SessionScope,
    confirmed: &str,
) -> Result<String, ApiError> {
    require_prompt_tool(tool)?;
    let current = handoff_text(ws, task, anchor, scope)?;
    if current != confirmed {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "handoff_changed",
            "the handoff, its findings or the task changed since the preview; review it again",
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
        let task = task_id(id)?;
        require_prompt_tool(&body.tool)?;
        let anchor = repo_id(&body.anchor)?;
        let scope = parse_scope(body.scope.as_deref())?;
        let text = handoff_text(&inner.workspace(), task, &anchor, scope)?;
        Ok(Json(HandoffPreview {
            tool: body.tool,
            anchor: anchor.to_string(),
            scope: scope.to_string(),
            text,
        }))
    })
    .await
}
