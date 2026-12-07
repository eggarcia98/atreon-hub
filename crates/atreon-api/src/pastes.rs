//! Images pasted into a terminal, and files dropped on it.
//!
//! An agent reads the clipboard and the files of the machine it runs on, the
//! server. So the client sends a pasted image, or a file dropped from the
//! operator's computer, here; it is saved in the room's `.atreon/uploads/`
//! (`screenshots/` for pasted images, `files/` for files),
//! and the client pastes the saved file's path into the terminal. Claude
//! Code, Codex and OpenCode attach an image given as a path, and can open
//! any other file at that path.
//!
//! A pasted image (no name) must be PNG, JPEG, GIF or WebP, checked by its
//! first bytes. A dropped file keeps its name, reduced to safe characters,
//! and may be of any kind. Both are limited to [`MAX_PASTE_BYTES`]. Each
//! gets a new file (never replacing one), owner-only. Nothing deletes
//! them; they stay with the room.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use crate::routes::{blocking, run_id};
use crate::{ApiError, AppState};

/// The largest image or file a paste or drop may send.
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

/// A name safe to paste unquoted into a shell or prompt: letters, digits,
/// `.`, `_` and `-`, at most 100 characters, never hidden.
fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut out: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    out = out.trim_start_matches('.').to_owned();
    if out.len() > 100 {
        // Keep the extension.
        let ext = out
            .rsplit_once('.')
            .map(|(_, e)| e.to_owned())
            .filter(|e| e.len() <= 10);
        out.truncate(100 - ext.as_ref().map_or(0, |e| e.len() + 1));
        if let Some(ext) = ext {
            out = format!("{out}.{ext}");
        }
    }
    if out.is_empty() { "file".into() } else { out }
}

#[derive(Debug, Deserialize)]
pub(crate) struct PasteQuery {
    /// The dropped file's name; absent for a pasted image.
    name: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct PastedDto {
    /// The saved image, as an absolute path on the server.
    pub(crate) path: String,
}

/// Saves an image pasted into a run's terminal, or a file dropped on it, in
/// its room.
pub(crate) async fn paste_image(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<PasteQuery>,
    body: Bytes,
) -> Result<(StatusCode, Json<PastedDto>), ApiError> {
    blocking(&state, move |inner| {
        let id = run_id(&id)?;
        // Screenshots and files are kept apart.
        let (kind, name) = match &q.name {
            Some(name) => ("files", safe_name(name)),
            None => match image_extension(&body) {
                Some(ext) => ("screenshots", format!("screenshot.{ext}")),
                None => {
                    return Err(ApiError::invalid(
                        "only PNG, JPEG, GIF and WebP images can be pasted",
                    ));
                }
            },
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
        let uploads = private.join("uploads");
        let dir = uploads.join(kind);
        for d in [&uploads, &dir] {
            match fs::DirBuilder::new().mode(0o700).create(d) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(ApiError::internal(format!("{}: {e}", d.display()))),
            }
            if !fs::symlink_metadata(d).is_ok_and(|m| m.is_dir()) {
                return Err(ApiError::internal(format!(
                    "{} is not a folder",
                    d.display()
                )));
            }
        }
        let path = new_file(&dir, &name, &body)?;
        Ok((
            StatusCode::CREATED,
            Json(PastedDto {
                path: path.display().to_string(),
            }),
        ))
    })
    .await
}

/// Writes `bytes` to a new file in `dir`, named by the time, a random
/// suffix and `name`, without ever replacing one.
fn new_file(dir: &std::path::Path, name: &str, bytes: &[u8]) -> Result<PathBuf, ApiError> {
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
        let path = dir.join(format!("{stamp}-{suffix}-{name}"));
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

    #[test]
    fn dropped_names_are_safe_to_paste() {
        assert_eq!(safe_name("data.json"), "data.json");
        assert_eq!(safe_name("my file (1).json"), "my_file__1_.json");
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\x\\a b.txt"), "a_b.txt");
        assert_eq!(safe_name(".env"), "env");
        assert_eq!(safe_name("$(rm -rf).sh"), "__rm_-rf_.sh");
        assert_eq!(safe_name(""), "file");
        let long = safe_name(&format!("{}.json", "a".repeat(300)));
        assert!(long.len() <= 100 && long.ends_with(".json"), "{long}");
    }
}
