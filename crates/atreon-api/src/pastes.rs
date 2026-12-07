//! Images pasted into a terminal.
//!
//! An agent reads the clipboard of the machine it runs on, the server, which
//! has none. So the client sends a pasted image here; it is saved in the
//! room's `.atreon/pastes/`, and the client pastes the saved file's path into
//! the terminal, which Claude Code, Codex and OpenCode take as an image.
//!
//! Only PNG, JPEG, GIF and WebP images (checked by their first bytes) up to
//! [`MAX_PASTE_BYTES`] are kept. Each paste gets a new file (never
//! replacing one), owner-only. Nothing deletes them; they stay with the
//! room.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Serialize;

use crate::routes::{blocking, run_id};
use crate::{ApiError, AppState};

/// The largest image a paste may send.
pub(crate) const MAX_PASTE_BYTES: usize = 20 * 1024 * 1024;

/// The file extension for an image, from its first bytes.
fn image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct PastedDto {
    /// The saved image, as an absolute path on the server.
    pub(crate) path: String,
}

/// Saves an image pasted into a run's terminal in its room.
pub(crate) async fn paste_image(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<(StatusCode, Json<PastedDto>), ApiError> {
    blocking(&state, move |inner| {
        let id = run_id(&id)?;
        let Some(ext) = image_extension(&body) else {
            return Err(ApiError::invalid(
                "only PNG, JPEG, GIF and WebP images can be pasted",
            ));
        };
        let ws = inner.workspace();
        let run = ws
            .store()
            .run(id)?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "not_found", "no such run"))?;
        let private = ws.private_dir(run.room_id);
        drop(ws);
        // `.atreon` must be the room's own folder, not a link.
        if !fs::symlink_metadata(&private).is_ok_and(|m| m.is_dir()) {
            return Err(ApiError::internal(format!(
                "{} is missing or not a folder",
                private.display()
            )));
        }
        let dir = private.join("pastes");
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(ApiError::internal(format!("{}: {e}", dir.display()))),
        }
        if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
            return Err(ApiError::internal(format!(
                "{} is not a folder",
                dir.display()
            )));
        }
        let path = new_file(&dir, ext, &body)?;
        Ok((
            StatusCode::CREATED,
            Json(PastedDto {
                path: path.display().to_string(),
            }),
        ))
    })
    .await
}

/// Writes `bytes` to a new file in `dir`, named by the time and a random
/// suffix, without ever replacing one.
fn new_file(dir: &std::path::Path, ext: &str, bytes: &[u8]) -> Result<PathBuf, ApiError> {
    let now = time::OffsetDateTime::now_utc();
    let stamp = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    );
    for _ in 0..8 {
        let mut suffix = [0u8; 3];
        getrandom::fill(&mut suffix).map_err(|e| ApiError::internal(e.to_string()))?;
        let suffix: String = suffix.iter().map(|b| format!("{b:02x}")).collect();
        let path = dir.join(format!("paste-{stamp}-{suffix}.{ext}"));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path);
        let mut file = match file {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(ApiError::internal(format!("{}: {e}", path.display()))),
        };
        let written = file.write_all(bytes).and_then(|()| file.sync_all());
        if let Err(e) = written {
            let _ = fs::remove_file(&path);
            return Err(ApiError::internal(format!("{}: {e}", path.display())));
        }
        return Ok(path);
    }
    Err(ApiError::internal("could not pick a name for the image"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_images_by_their_first_bytes() {
        assert_eq!(image_extension(b"\x89PNG\r\n\x1a\n...."), Some("png"));
        assert_eq!(image_extension(b"\xff\xd8\xff\xe0"), Some("jpg"));
        assert_eq!(image_extension(b"GIF89a.."), Some("gif"));
        assert_eq!(image_extension(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(image_extension(b"<svg"), None);
        assert_eq!(image_extension(b""), None);
    }
}
