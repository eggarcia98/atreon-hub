//! Instance settings changed from the UI, kept in `<root>/data/settings.json`
//! (mode 0600). The instance config file stays read-only for the server, so
//! a value here overrides one from the config only where the UI shows it.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};

use crate::routes::blocking;
use crate::state::StateInner;
use crate::{ApiError, AppState};

const FILE: &str = "settings.json";
const MAX_FILE_BYTES: u64 = 16 * 1024;
const MAX_URL_BYTES: usize = 2048;

/// What `settings.json` holds. Missing fields take their defaults, so older
/// files keep loading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    /// Where the *Room docs* link points instead of the `[docs]` address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub docs_url: Option<String>,
    /// Show each room's running session under it in the sidebar.
    pub show_sessions: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            docs_url: None,
            show_sessions: true,
        }
    }
}

impl Settings {
    fn path(data_dir: &Path) -> PathBuf {
        data_dir.join(FILE)
    }

    /// The saved settings, or the defaults when none were saved.
    pub(crate) fn load(data_dir: &Path) -> Result<Self, ApiError> {
        let path = Self::path(data_dir);
        let Some(bytes) = read_small(&path)? else {
            return Ok(Self::default());
        };
        let mut settings: Self = serde_json::from_slice(&bytes)
            .map_err(|e| ApiError::internal(format!("{}: {e}", path.display())))?;
        // A hand-edited file with a bad URL falls back to the config.
        settings.docs_url = settings
            .docs_url
            .and_then(|u| normalize_docs_url(&u).ok().flatten());
        Ok(settings)
    }

    fn save(&self, data_dir: &Path) -> Result<(), ApiError> {
        let json =
            serde_json::to_vec_pretty(self).map_err(|e| ApiError::internal(e.to_string()))?;
        write_atomic(&Self::path(data_dir), &json)
    }
}

/// Trims a Room docs URL and checks it is an absolute `http`/`https`
/// address; empty means "use the config's address" (`None`).
pub(crate) fn normalize_docs_url(input: &str) -> Result<Option<String>, ApiError> {
    let url = input.trim().trim_end_matches('/');
    if url.is_empty() {
        return Ok(None);
    }
    let invalid = || ApiError::invalid(format!("\"{url}\" is not an http:// or https:// address"));
    if url.len() > MAX_URL_BYTES {
        return Err(ApiError::invalid(format!(
            "the address is longer than {MAX_URL_BYTES} bytes"
        )));
    }
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or_else(invalid)?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty()
        || host.contains('@')
        || url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '"' || c == '<' || c == '>')
    {
        return Err(invalid());
    }
    Ok(Some(url.to_owned()))
}

fn data_dir(inner: &StateInner) -> PathBuf {
    inner.workspace().root().data_dir()
}

/// The Room docs address the UI links to: the saved one, else the config's.
pub(crate) fn effective_docs_url(inner: &StateInner) -> Option<String> {
    match Settings::load(&data_dir(inner)) {
        Ok(Settings {
            docs_url: Some(url),
            ..
        }) => Some(url),
        _ => inner.instance.docs_url.clone(),
    }
}

#[derive(Serialize)]
pub(crate) struct SettingsDto {
    #[serde(flatten)]
    settings: Settings,
    /// The address from the `[docs]` config section, if the site is on.
    docs_default_url: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct SettingsBody {
    /// Empty or `null` goes back to the config's address.
    #[serde(default)]
    docs_url: Option<String>,
    show_sessions: bool,
}

fn dto(inner: &StateInner, settings: Settings) -> SettingsDto {
    SettingsDto {
        settings,
        docs_default_url: inner.instance.docs_url.clone(),
    }
}

pub(crate) async fn get(State(state): State<AppState>) -> Result<Json<SettingsDto>, ApiError> {
    blocking(&state, |inner| {
        let settings = Settings::load(&data_dir(inner))?;
        Ok(Json(dto(inner, settings)))
    })
    .await
}

pub(crate) async fn put(
    State(state): State<AppState>,
    Json(body): Json<SettingsBody>,
) -> Result<Json<SettingsDto>, ApiError> {
    blocking(&state, move |inner| {
        let settings = Settings {
            docs_url: match body.docs_url.as_deref() {
                Some(url) => normalize_docs_url(url)?,
                None => None,
            },
            show_sessions: body.show_sessions,
        };
        settings.save(&data_dir(inner))?;
        Ok(Json(dto(inner, settings)))
    })
    .await
}

fn io_error(path: &Path, e: io::Error) -> ApiError {
    ApiError::internal(format!("{}: {e}", path.display()))
}

/// Reads a regular file of at most [`MAX_FILE_BYTES`] without following a
/// symlink; `None` if it does not exist.
fn read_small(path: &Path) -> Result<Option<Vec<u8>>, ApiError> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error(path, e)),
    };
    let meta = file.metadata().map_err(|e| io_error(path, e))?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return Err(io_error(
            path,
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("not a regular file of at most {MAX_FILE_BYTES} bytes"),
            ),
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io_error(path, e))?;
    Ok(Some(bytes))
}

/// Replaces `path` with `contents` (mode 0600): a temporary file next to it,
/// flushed, then renamed over the target.
fn write_atomic(path: &Path, contents: &[u8]) -> Result<(), ApiError> {
    let dir = path
        .parent()
        .ok_or_else(|| ApiError::internal(format!("{}: no parent", path.display())))?;
    if fs::symlink_metadata(dir)
        .map_err(|e| io_error(dir, e))?
        .is_symlink()
    {
        return Err(ApiError::internal(format!(
            "{}: is a symlink",
            dir.display()
        )));
    }
    let mut suffix = [0u8; 8];
    getrandom::fill(&mut suffix).map_err(|e| io_error(path, io::Error::other(e)))?;
    let suffix: String = suffix.iter().map(|b| format!("{b:02x}")).collect();
    let tmp = dir.join(format!(".{FILE}.tmp-{suffix}"));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(contents)?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        File::open(dir)?.sync_all()
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(io_error(path, e));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docs_url_accepts_http_and_https() {
        assert_eq!(
            normalize_docs_url(" https://rooms.example.com/ ").unwrap(),
            Some("https://rooms.example.com".into())
        );
        assert_eq!(
            normalize_docs_url("http://127.0.0.1:7402").unwrap(),
            Some("http://127.0.0.1:7402".into())
        );
        assert_eq!(normalize_docs_url("  ").unwrap(), None);
    }

    #[test]
    fn docs_url_rejects_other_schemes_and_junk() {
        for bad in [
            "javascript:alert(1)",
            "ftp://example.com",
            "rooms.example.com",
            "https://",
            "https://user@example.com",
            "https://exa mple.com",
            "https://example.com/\"x",
        ] {
            assert!(normalize_docs_url(bad).is_err(), "{bad} was accepted");
        }
    }

    #[test]
    fn missing_file_gives_defaults_and_save_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Settings::load(dir.path()).unwrap(), Settings::default());
        let saved = Settings {
            docs_url: Some("https://rooms.example.com".into()),
            show_sessions: false,
        };
        saved.save(dir.path()).unwrap();
        assert_eq!(Settings::load(dir.path()).unwrap(), saved);
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &fs::metadata(dir.path().join(FILE)).unwrap().permissions(),
        );
        assert_eq!(mode & 0o777, 0o600);
    }
}
