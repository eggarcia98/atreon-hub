//! Instance settings changed from the UI, kept in `<root>/data/settings.json`
//! (mode 0600). The instance config file stays read-only for the server.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};

use crate::routes::blocking;
use crate::state::StateInner;
use crate::{ApiError, AppState, Tools};

const FILE: &str = "settings.json";
// JSON can encode each input byte as a six-byte Unicode escape.
const MAX_FILE_BYTES: u64 = 6 * (2 * MAX_INSTRUCTION_BYTES + MAX_URL_BYTES) as u64 + 1024;
const MAX_URL_BYTES: usize = 2048;
const MAX_INSTRUCTION_BYTES: usize = 12 * 1024;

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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_instructions: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_skill: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            docs_url: None,
            show_sessions: true,
            agent_instructions: None,
            plan_skill: None,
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
        for text in settings
            .agent_instructions
            .iter()
            .chain(&settings.plan_skill)
        {
            validate_instructions(text)?;
        }
        Ok(settings)
    }

    fn save(&self, data_dir: &Path) -> Result<(), ApiError> {
        self.replace(data_dir)?;
        sync_directory(data_dir)
    }

    /// A successful rename commits the new settings, even when the subsequent
    /// directory sync cannot guarantee durability across a crash.
    fn replace(&self, data_dir: &Path) -> Result<(), ApiError> {
        let json =
            serde_json::to_vec_pretty(self).map_err(|e| ApiError::internal(e.to_string()))?;
        if json.len() as u64 > MAX_FILE_BYTES {
            return Err(ApiError::invalid(
                "Encoded settings exceed the file size limit.",
            ));
        }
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
    default_instructions: String,
    default_plan_skill: String,
    max_instruction_bytes: usize,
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
        default_instructions: atreon_findings::default_instructions(),
        default_plan_skill: default_plan_skill(),
        max_instruction_bytes: MAX_INSTRUCTION_BYTES,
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
        // Serialize read-modify-write with instruction edits from other clients.
        let ws = inner.workspace();
        let dir = ws.root().data_dir();
        let mut settings = Settings::load(&dir)?;
        settings.docs_url = match body.docs_url.as_deref() {
            Some(url) => normalize_docs_url(url)?,
            None => None,
        };
        settings.show_sessions = body.show_sessions;
        settings.save(&dir)?;
        Ok(Json(dto(inner, settings)))
    })
    .await
}

fn validate_instructions(text: &str) -> Result<(), ApiError> {
    if text.trim().is_empty() || text.contains('\0') {
        return Err(ApiError::invalid(
            "Instructions must contain text and cannot include NUL characters.",
        ));
    }
    if text.len() > MAX_INSTRUCTION_BYTES {
        return Err(ApiError::invalid(format!(
            "Instructions exceed {MAX_INSTRUCTION_BYTES} bytes."
        )));
    }
    Ok(())
}

fn default_plan_skill() -> String {
    atreon_findings::plan_skill_body(Path::new("{atreon}"))
}

/// Reapply the saved skill at startup using the current binary's path.
pub fn sync_plan_skill(tools: &Tools, data_dir: &Path) -> Result<Vec<String>, ApiError> {
    Settings::load(data_dir)?.install_plan_skill(tools)
}

impl Settings {
    fn install_plan_skill(&self, tools: &Tools) -> Result<Vec<String>, ApiError> {
        let cli = tools.agent_cli.as_ref().ok_or_else(|| {
            ApiError::invalid("The Atreon CLI is unavailable for the plan skill.")
        })?;
        let body = match &self.plan_skill {
            Some(template) => template.replace("{atreon}", &cli.program.to_string_lossy()),
            None => atreon_findings::plan_skill_body(&cli.program),
        };
        atreon_adapters::install_managed_skill(
            &tools.home,
            tools.config_home.as_deref(),
            &atreon_adapters::ManagedSkill {
                name: atreon_findings::PLAN_SKILL_NAME,
                description: atreon_findings::PLAN_SKILL_DESCRIPTION,
                body: &body,
            },
        )
        .map_err(crate::routes::skill_error)
    }

    fn save_plan_skill(
        &mut self,
        tools: &Tools,
        dir: &Path,
        text: String,
        sync: fn(&Path) -> Result<(), ApiError>,
    ) -> Result<(), ApiError> {
        let previous = self.plan_skill.take();
        self.plan_skill = (text != default_plan_skill()).then_some(text);
        // An ownership conflict is detected before the first write. I/O
        // failures can happen after either copy has already been replaced.
        let result = match self.install_plan_skill(tools) {
            Ok(_) => self.replace(dir),
            Err(error) if !error.status.is_server_error() => return Err(error),
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            self.plan_skill = previous;
            if let Err(rollback) = self.install_plan_skill(tools) {
                return Err(ApiError::internal(format!(
                    "{}. Could not restore the previous plan skill: {}",
                    error.message, rollback.message
                )));
            }
            return Err(error);
        }
        // The new file is visible. Keep both skills in step with it even
        // when flushing the directory fails.
        sync(dir)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum InstructionsBody {
    AgentInstructions(String),
    PlanSkill(String),
}

pub(crate) async fn put_instructions(
    State(state): State<AppState>,
    Json(body): Json<InstructionsBody>,
) -> Result<Json<SettingsDto>, ApiError> {
    blocking(&state, move |inner| {
        let ws = inner.workspace();
        let dir = ws.root().data_dir();
        let mut settings = Settings::load(&dir)?;
        match body {
            InstructionsBody::AgentInstructions(text) => {
                validate_instructions(&text)?;
                settings.agent_instructions =
                    (text != atreon_findings::default_instructions()).then_some(text);
                settings.save(&dir)?;
            }
            InstructionsBody::PlanSkill(text) => {
                validate_instructions(&text)?;
                settings.save_plan_skill(&inner.tools, &dir, text, sync_directory)?;
            }
        }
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
        fs::rename(&tmp, path)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(io_error(path, e));
    }
    Ok(())
}

fn sync_directory(dir: &Path) -> Result<(), ApiError> {
    File::open(dir)
        .and_then(|file| file.sync_all())
        .map_err(|e| {
            ApiError::internal(format!(
                "Settings were saved, but Atreon could not confirm they will survive a crash: {e}"
            ))
        })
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
    fn installed_skills_follow_the_rename_even_when_directory_sync_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let tools = Tools {
            shell: atreon_adapters::Shell {
                program: "/bin/sh".into(),
                args: vec![],
                env: vec![],
            },
            claude: Err("test".into()),
            codex: Err("test".into()),
            opencode: Err("test".into()),
            agent_cli: Some(crate::AgentCli {
                program: "/test/atreon".into(),
                config: tmp.path().join("config"),
            }),
            home: tmp.path().join("home"),
            config_home: None,
            browser: std::sync::Arc::new(atreon_devices::fake::Fake::default()),
        };
        let dir = tmp.path();
        let mut settings = Settings {
            plan_skill: Some("Original skill".into()),
            ..Settings::default()
        };
        settings.save(dir).unwrap();
        settings.install_plan_skill(&tools).unwrap();

        // A missing destination prevents the temporary file from being created.
        settings
            .save_plan_skill(
                &tools,
                &dir.join("missing"),
                "Rejected skill".into(),
                sync_directory,
            )
            .unwrap_err();
        let check = |expected: &str| {
            assert_eq!(
                Settings::load(dir).unwrap().plan_skill.as_deref(),
                Some(expected)
            );
            for folder in [".claude", ".agents"] {
                let file = tools.home.join(folder).join("skills/atreon-plan/SKILL.md");
                assert!(
                    fs::read_to_string(file)
                        .unwrap()
                        .trim_end()
                        .ends_with(expected)
                );
            }
        };
        check("Original skill");

        // Simulate failure of the directory flush after the rename.
        let error = settings
            .save_plan_skill(&tools, dir, "Committed skill".into(), |dir| {
                sync_directory(&dir.join("missing"))
            })
            .unwrap_err();
        assert!(error.message.contains("Settings were saved"));
        check("Committed skill");
    }

    #[test]
    fn both_templates_fit_even_with_json_escaping() {
        let dir = tempfile::tempdir().unwrap();
        let escaped = "\u{1}".repeat(MAX_INSTRUCTION_BYTES);
        let settings = Settings {
            agent_instructions: Some(escaped.clone()),
            plan_skill: Some(escaped),
            ..Settings::default()
        };
        settings.save(dir.path()).unwrap();
        assert_eq!(Settings::load(dir.path()).unwrap(), settings);
    }

    #[test]
    fn missing_file_gives_defaults_and_save_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Settings::load(dir.path()).unwrap(), Settings::default());
        let saved = Settings {
            docs_url: Some("https://rooms.example.com".into()),
            show_sessions: false,
            agent_instructions: Some("Custom {room}".into()),
            plan_skill: Some("Run {atreon} plan show".into()),
        };
        saved.save(dir.path()).unwrap();
        assert_eq!(Settings::load(dir.path()).unwrap(), saved);
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &fs::metadata(dir.path().join(FILE)).unwrap().permissions(),
        );
        assert_eq!(mode & 0o777, 0o600);
    }
}
