//! Mapping of domain errors to HTTP responses.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use atreon_findings::FilesError;
use atreon_runtime::RuntimeError;
use atreon_store::StoreError;
use atreon_workspace::WorkspaceError;

/// An error response: `{"error": {"code": "...", "message": "..."}}`.
#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

#[derive(Serialize)]
struct Body<'a> {
    error: Detail<'a>,
}

#[derive(Serialize)]
struct Detail<'a> {
    code: &'a str,
    message: &'a str,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    pub(crate) fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing or invalid token",
        )
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_input", message)
    }

    pub(crate) fn not_found(message: String) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    pub(crate) fn conflict(message: String) -> Self {
        Self::new(StatusCode::CONFLICT, "conflict", message)
    }

    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = Body {
            error: Detail {
                code: self.code,
                message: &self.message,
            },
        };
        (self.status, Json(body)).into_response()
    }
}

impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> Self {
        let message = e.to_string();
        match e {
            StoreError::RoomNotFound(_)
            | StoreError::RunNotFound(_)
            | StoreError::RepositoryNotFound(_) => Self::not_found(message),
            StoreError::RepositoryState { .. } | StoreError::RepositoryInUse { .. } => {
                Self::conflict(message)
            }
            StoreError::RepositoryExists(_)
            | StoreError::RoomExists(_)
            | StoreError::ActiveRun { .. }
            | StoreError::RoomNotReady { .. }
            | StoreError::ConcurrentChange(_)
            | StoreError::Transition(_) => Self::conflict(message),
            _ => Self::internal(message),
        }
    }
}

impl From<WorkspaceError> for ApiError {
    fn from(e: WorkspaceError) -> Self {
        let message = e.to_string();
        match e {
            WorkspaceError::Store(inner) => inner.into(),
            WorkspaceError::Files(inner) => inner.into(),
            WorkspaceError::RoomNotFound(_) | WorkspaceError::RepositoryNotFound(_) => {
                Self::not_found(message)
            }
            WorkspaceError::InvalidInput(_) | WorkspaceError::BaseRefNotFound { .. } => {
                Self::invalid(message)
            }
            WorkspaceError::ReleaseBlocked(_) => {
                Self::new(StatusCode::CONFLICT, "release_blocked", message)
            }
            WorkspaceError::DeleteBlocked { .. } => {
                Self::new(StatusCode::CONFLICT, "delete_blocked", message)
            }
            WorkspaceError::DiscardBlocked { .. } => {
                Self::new(StatusCode::CONFLICT, "discard_blocked", message)
            }
            WorkspaceError::PreRoom { .. } | WorkspaceError::NotPreRoom(_) => {
                Self::conflict(message)
            }
            WorkspaceError::Git(_) => {
                Self::new(StatusCode::UNPROCESSABLE_ENTITY, "git_error", message)
            }
            WorkspaceError::InvalidRoomState { .. }
            | WorkspaceError::RepositoryNotReady { .. }
            | WorkspaceError::PathExists(_)
            | WorkspaceError::BranchExists { .. }
            | WorkspaceError::BranchNotFound { .. }
            | WorkspaceError::BranchInUse { .. }
            | WorkspaceError::ActiveRun { .. }
            | WorkspaceError::ProvisionFailed { .. }
            | WorkspaceError::ReleaseFailed { .. }
            | WorkspaceError::Unexpected(_) => Self::conflict(message),
            WorkspaceError::Io { .. } => Self::internal(message),
        }
    }
}

impl From<FilesError> for ApiError {
    fn from(e: FilesError) -> Self {
        let message = e.to_string();
        match e {
            FilesError::Invalid(_) => Self::invalid(message),
            FilesError::FindingNotFound(_) => Self::not_found(message),
            FilesError::InvalidFinding { .. } => {
                Self::new(StatusCode::CONFLICT, "invalid_finding", message)
            }
            FilesError::InvalidPlan(_) => Self::new(StatusCode::CONFLICT, "invalid_plan", message),
            FilesError::InvalidProposal(_) => {
                Self::new(StatusCode::CONFLICT, "invalid_proposal", message)
            }
            FilesError::InvalidScripts { .. } => {
                Self::new(StatusCode::CONFLICT, "invalid_scripts", message)
            }
            FilesError::ScriptsSavedToday(_) => Self::conflict(message),
            FilesError::Exists(_) => Self::conflict(message),
            FilesError::Io { .. } => Self::internal(message),
        }
    }
}

impl From<RuntimeError> for ApiError {
    fn from(e: RuntimeError) -> Self {
        let message = e.to_string();
        match e {
            RuntimeError::Store(inner) => inner.into(),
            RuntimeError::RunNotFound(_) => Self::not_found(message),
            RuntimeError::InvalidRequest(_) | RuntimeError::InvalidSize { .. } => {
                Self::invalid(message)
            }
            RuntimeError::RunNotLive(_)
            | RuntimeError::RunFinished(_)
            | RuntimeError::NotController(_) => Self::conflict(message),
            _ => Self::internal(message),
        }
    }
}
