//! The script sheets of a room's repositories. Read only: agents write them
//! with `atreon scripts save`.

use axum::Json;
use axum::extract::{Path, State};

use crate::ApiError;
use crate::dto::RepoScriptsDto;
use crate::routes::{blocking, room_id};
use crate::state::AppState;

pub(crate) async fn list(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<Vec<RepoScriptsDto>>, ApiError> {
    blocking(&state, move |inner| {
        let id = room_id(id)?;
        let (members, sheets) = {
            let ws = inner.workspace();
            (ws.room(id)?.members, ws.script_sheets())
        };
        // Reading the sheets happens without the workspace lock.
        let rows = members
            .into_iter()
            .map(|member| {
                let mut row = RepoScriptsDto {
                    repository: member.repo_id,
                    updated_at: None,
                    updated_by: None,
                    scripts: Vec::new(),
                    error: None,
                };
                match sheets.read(&row.repository) {
                    Ok(None) => {}
                    Ok(Some(sheet)) => {
                        row.updated_at = Some(sheet.updated_at);
                        row.updated_by = Some(sheet.updated_by);
                        row.scripts = sheet.scripts;
                    }
                    Err(e) => row.error = Some(e.to_string()),
                }
                row
            })
            .collect();
        Ok(Json(rows))
    })
    .await
}
