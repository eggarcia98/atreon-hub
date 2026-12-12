//! The file explorer: browse, read and edit files in the instance's own
//! areas, addressed by absolute path.
//!
//! The explorer starts at the managed root ("Home"). Paths are mapped to
//! areas; anything outside them is refused:
//!
//! - `<root>`: shows only `rooms/` and links to the agents' configuration.
//!   `data/` (database, settings, tokens) and `repositories/` (base
//!   checkouts) are never shown or reached.
//! - `<root>/rooms`: the rooms of this instance.
//! - `<root>/rooms/room-<id>`: the room's worktrees and its `.atreon/`.
//! - `<root>/rooms/room-<id>/<repo>/…`: a worktree, read and write.
//! - `<root>/rooms/room-<id>/.atreon/…`: the room's private files, read-only.
//! - The agents' global configuration (`~/.claude`, `~/.codex`,
//!   `~/.config/opencode`), limited to a few entries and with credentials
//!   hidden.
//!
//! The first three are listings the server builds; nothing there can be
//! read or written. Inside a worktree, `.atreon` or agent folder:
//!
//! - Paths are absolute, `/`-separated, without `.`, `..`, empty segments or
//!   NUL; `~` stands for the service user's home.
//! - A symlink is followed only when its target stays inside its folder; the
//!   resolved path is checked again against every rule.
//! - `.git` is hidden in worktrees; credential-like names are hidden in agent
//!   folders.
//! - Text files up to [`MAX_FILE_BYTES`] are read and written; larger or
//!   binary files are reported, not returned.
//! - A write replaces the file atomically (temporary file, then rename),
//!   keeps its mode, and only succeeds when the file still has the version
//!   the client loaded.
//! - Any file that can be read can be downloaded, whatever its size or
//!   kind, and a folder (or a whole room) as a ZIP archive with the same
//!   rules (see [`crate::archive`]). A download is asked for with the token
//!   and then fetched once, within a minute, through a random link, so the
//!   browser saves it as it arrives.
//! - Uploads go to folders that can be edited, up to [`MAX_UPLOAD_BYTES`]
//!   per file; a file may name subfolders, which are created. The body is
//!   written to a temporary file in the target folder and then linked in,
//!   so an existing file is replaced only when the client asks for it.
//!   Files are never deleted or renamed.
//! - Search looks for names under a folder, with the same rules.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use atreon_core::RoomId;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use crate::archive;
use crate::routes::{blocking, repo_id};
use crate::state::StateInner;
use crate::{ApiError, AppState};

/// The largest file the explorer reads or writes.
pub(crate) const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// The largest file uploaded through the explorer.
pub(crate) const MAX_UPLOAD_BYTES: u64 = 512 * 1024 * 1024;
/// The most entries one directory listing returns.
pub(crate) const MAX_ENTRIES: usize = 5000;
/// The longest relative path accepted.
const MAX_PATH_BYTES: usize = 4096;
/// Bytes of a file checked for NUL to tell binary files apart.
const SNIFF_BYTES: usize = 8192;

const CLAUDE_ENTRIES: &[&str] = &["CLAUDE.md", "settings.json", "agents", "commands"];
const CODEX_ENTRIES: &[&str] = &["AGENTS.md", "config.toml"];

/// Serializes writes, so that the version check and the replace of one
/// write are not interleaved with another.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

// ---------------------------------------------------------------------------
// Roots and paths

/// A directory the explorer may show.
#[derive(Debug, Clone)]
pub(crate) struct Root {
    pub(crate) base: PathBuf,
    pub(crate) writable: bool,
    /// When set, only these names are visible at the top of the root.
    pub(crate) top: Option<&'static [&'static str]>,
    /// Hide credential-like names.
    pub(crate) denylist: bool,
    /// Hide `.git`.
    pub(crate) hide_git: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FileError {
    Invalid(String),
    NotFound(String),
    Forbidden(String),
    ReadOnly(String),
    TooLarge(u64),
    NotText,
    Changed {
        current: String,
    },
    /// An upload would replace a file and the client did not ask for it.
    Exists(String),
    Io(String),
}

impl From<FileError> for ApiError {
    fn from(e: FileError) -> Self {
        match e {
            FileError::Invalid(m) => ApiError::invalid(m),
            FileError::NotFound(m) => ApiError::new(StatusCode::NOT_FOUND, "not_found", m),
            FileError::Forbidden(m) => ApiError::new(StatusCode::FORBIDDEN, "forbidden", m),
            FileError::ReadOnly(m) => ApiError::new(StatusCode::FORBIDDEN, "read_only", m),
            FileError::TooLarge(limit) => ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                format!(
                    "the file is over the {} MiB limit of the file explorer",
                    limit / 1024 / 1024
                ),
            ),
            FileError::NotText => ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "not_text",
                "the file is not UTF-8 text",
            ),
            FileError::Changed { .. } => ApiError::new(
                StatusCode::CONFLICT,
                "file_changed",
                "the file changed since it was opened: reload it before saving",
            ),
            FileError::Exists(m) => ApiError::new(StatusCode::CONFLICT, "file_exists", m),
            FileError::Io(m) => ApiError::internal(m),
        }
    }
}

fn io_error(path: &Path, e: &io::Error) -> FileError {
    if e.kind() == io::ErrorKind::NotFound {
        FileError::NotFound(format!("{} does not exist", path.display()))
    } else {
        FileError::Io(format!("{}: {e}", path.display()))
    }
}

/// Whether a name looks like it holds credentials.
pub(crate) fn is_secret_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower == ".credentials.json"
        || lower == "auth.json"
        || lower.starts_with(".env")
        || lower.contains("token")
        || lower.contains("credential")
        || lower.contains("secret")
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
}

impl Root {
    /// Whether `name`, `depth` levels below the root, may be shown.
    pub(crate) fn shows(&self, name: &str, depth: usize) -> bool {
        if self.hide_git && name == ".git" {
            return false;
        }
        if self.denylist && is_secret_name(name) {
            return false;
        }
        if depth == 0
            && let Some(top) = self.top
        {
            return top.contains(&name);
        }
        true
    }

    pub(crate) fn canonical_base(&self) -> Result<PathBuf, FileError> {
        let base = fs::canonicalize(&self.base).map_err(|e| io_error(&self.base, &e))?;
        if !base.is_dir() {
            return Err(FileError::NotFound(format!(
                "{} is not a directory",
                self.base.display()
            )));
        }
        Ok(base)
    }

    /// Checks that `canonical`, a resolved path, is inside the root and that
    /// every name on the way may be shown.
    pub(crate) fn check_resolved(&self, base: &Path, canonical: &Path) -> Result<(), FileError> {
        let rel = canonical
            .strip_prefix(base)
            .map_err(|_| FileError::Forbidden("the path leaves its root through a link".into()))?;
        for (depth, part) in rel.components().enumerate() {
            let name = part.as_os_str().to_str().unwrap_or_default();
            if !self.shows(name, depth) {
                return Err(FileError::Forbidden(
                    "the path leads to a hidden file".into(),
                ));
            }
        }
        Ok(())
    }

    /// Resolves `rel` to an existing path inside the root.
    pub(crate) fn resolve(&self, rel: &str) -> Result<PathBuf, FileError> {
        let parts = split(rel)?;
        for (depth, name) in parts.iter().enumerate() {
            if !self.shows(name, depth) {
                return Err(FileError::Forbidden(format!("{rel} is hidden")));
            }
        }
        let base = self.canonical_base()?;
        let joined = parts.iter().fold(base.clone(), |p, n| p.join(n));
        let canonical = fs::canonicalize(&joined).map_err(|e| io_error(Path::new(rel), &e))?;
        self.check_resolved(&base, &canonical)?;
        Ok(canonical)
    }
}

/// Splits a relative path into names. The empty path is the root.
pub(crate) fn split(rel: &str) -> Result<Vec<&str>, FileError> {
    if rel.len() > MAX_PATH_BYTES {
        return Err(FileError::Invalid("the path is too long".into()));
    }
    if rel.contains('\0') {
        return Err(FileError::Invalid("the path contains NUL".into()));
    }
    if rel.starts_with('/') {
        return Err(FileError::Invalid(
            "the path must be relative to its root".into(),
        ));
    }
    if rel.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<&str> = rel.split('/').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || *p == "." || *p == "..")
    {
        return Err(FileError::Invalid(
            "the path has an empty, \".\" or \"..\" segment".into(),
        ));
    }
    Ok(parts)
}

// ---------------------------------------------------------------------------
// Operations

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EntryKind {
    Dir,
    File,
}

#[derive(Debug, Serialize)]
pub(crate) struct EntryDto {
    pub(crate) name: String,
    pub(crate) kind: EntryKind,
    /// Size in bytes, for files.
    pub(crate) size: Option<u64>,
    /// Whether the entry is a symlink (to a target inside the root), or a
    /// shortcut to another folder.
    pub(crate) link: bool,
    /// Where a shortcut leads, as an absolute path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) target: Option<String>,
    /// Shown instead of the name, such as a room's title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct ListingDto {
    pub(crate) entries: Vec<EntryDto>,
    /// More than [`MAX_ENTRIES`] entries were found; the rest are left out.
    pub(crate) truncated: bool,
}

/// Lists a directory: folders first, then files, by name.
pub(crate) fn list(root: &Root, rel: &str) -> Result<ListingDto, FileError> {
    let dir = root.resolve(rel)?;
    if !dir.is_dir() {
        return Err(FileError::Invalid(format!("{rel} is not a folder")));
    }
    let base = root.canonical_base()?;
    let depth = dir
        .strip_prefix(&base)
        .map_or(0, |r| r.components().count());
    let mut entries = Vec::new();
    let mut truncated = false;
    for entry in fs::read_dir(&dir).map_err(|e| io_error(&dir, &e))? {
        let entry = entry.map_err(|e| io_error(&dir, &e))?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !root.shows(&name, depth) {
            continue;
        }
        let Ok(meta) = entry.path().symlink_metadata() else {
            continue;
        };
        let link = meta.file_type().is_symlink();
        let meta = if link {
            // Only links whose target stays inside the root are shown.
            let Ok(target) = fs::canonicalize(entry.path()) else {
                continue;
            };
            if root.check_resolved(&base, &target).is_err() {
                continue;
            }
            match fs::metadata(&target) {
                Ok(m) => m,
                Err(_) => continue,
            }
        } else {
            meta
        };
        let kind = if meta.is_dir() {
            EntryKind::Dir
        } else if meta.is_file() {
            EntryKind::File
        } else {
            continue;
        };
        if entries.len() == MAX_ENTRIES {
            truncated = true;
            break;
        }
        entries.push(EntryDto {
            size: (kind == EntryKind::File).then_some(meta.len()),
            name,
            kind,
            link,
            target: None,
            label: None,
        });
    }
    entries.sort_by(|a, b| {
        (a.kind != EntryKind::Dir)
            .cmp(&(b.kind != EntryKind::Dir))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(ListingDto { entries, truncated })
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FileContent {
    Text,
    Binary,
    TooLarge,
}

#[derive(Debug, Serialize)]
pub(crate) struct FileDto {
    pub(crate) kind: FileContent,
    pub(crate) size: u64,
    /// The file's content, for text files.
    pub(crate) content: Option<String>,
    /// Identifies the content; sent back when saving.
    pub(crate) version: Option<String>,
    pub(crate) writable: bool,
}

/// FNV-1a over the content, with its length: enough to notice a change
/// between opening and saving a file.
pub(crate) fn version_of(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:x}-{hash:016x}", bytes.len())
}

/// Opens `path`, a resolved regular file, and checks that the opened file
/// is the one that was resolved.
fn open_checked(path: &Path) -> Result<(File, fs::Metadata), FileError> {
    let file = File::open(path).map_err(|e| io_error(path, &e))?;
    let meta = file.metadata().map_err(|e| io_error(path, &e))?;
    let now = fs::symlink_metadata(path).map_err(|e| io_error(path, &e))?;
    if !meta.is_file() || meta.dev() != now.dev() || meta.ino() != now.ino() {
        return Err(FileError::Forbidden(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    Ok((file, meta))
}

/// Reads at most [`MAX_FILE_BYTES`]; `None` when the file is larger.
fn read_limited(path: &Path) -> Result<(Option<Vec<u8>>, fs::Metadata), FileError> {
    let (file, meta) = open_checked(path)?;
    if meta.len() > MAX_FILE_BYTES {
        return Ok((None, meta));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io_error(path, &e))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Ok((None, meta));
    }
    Ok((Some(bytes), meta))
}

fn is_text(bytes: &[u8]) -> bool {
    !bytes[..bytes.len().min(SNIFF_BYTES)].contains(&0) && std::str::from_utf8(bytes).is_ok()
}

pub(crate) fn read(root: &Root, rel: &str) -> Result<FileDto, FileError> {
    let path = root.resolve(rel)?;
    if path.is_dir() {
        return Err(FileError::Invalid(format!("{rel} is a folder")));
    }
    let (bytes, meta) = read_limited(&path)?;
    let writable = root.writable && meta.permissions().mode() & 0o200 != 0;
    let Some(bytes) = bytes else {
        return Ok(FileDto {
            kind: FileContent::TooLarge,
            size: meta.len(),
            content: None,
            version: None,
            writable: false,
        });
    };
    if !is_text(&bytes) {
        return Ok(FileDto {
            kind: FileContent::Binary,
            size: bytes.len() as u64,
            content: None,
            version: None,
            writable: false,
        });
    }
    let version = version_of(&bytes);
    Ok(FileDto {
        kind: FileContent::Text,
        size: bytes.len() as u64,
        content: String::from_utf8(bytes).ok(),
        version: Some(version),
        writable,
    })
}

#[derive(Debug, Serialize)]
pub(crate) struct SavedDto {
    pub(crate) version: String,
    pub(crate) size: u64,
}

/// Replaces an existing text file if it still has `version`.
pub(crate) fn write(
    root: &Root,
    rel: &str,
    version: &str,
    content: &str,
) -> Result<SavedDto, FileError> {
    if !root.writable {
        return Err(FileError::ReadOnly(
            "this folder is read-only in the file explorer".into(),
        ));
    }
    if content.len() as u64 > MAX_FILE_BYTES {
        return Err(FileError::TooLarge(MAX_FILE_BYTES));
    }
    let path = root.resolve(rel)?;
    if path.is_dir() {
        return Err(FileError::Invalid(format!("{rel} is a folder")));
    }
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (bytes, meta) = read_limited(&path)?;
    let Some(bytes) = bytes else {
        return Err(FileError::TooLarge(MAX_FILE_BYTES));
    };
    if !is_text(&bytes) {
        return Err(FileError::NotText);
    }
    let current = version_of(&bytes);
    if current != version {
        return Err(FileError::Changed { current });
    }
    if meta.permissions().mode() & 0o200 == 0 {
        return Err(FileError::ReadOnly(format!("{rel} is not writable")));
    }
    replace_atomically(
        &path,
        content.as_bytes(),
        meta.permissions().mode() & 0o7777,
    )?;
    Ok(SavedDto {
        version: version_of(content.as_bytes()),
        size: content.len() as u64,
    })
}

/// Writes a temporary file next to `path` with `mode`, flushes it, renames
/// it over `path` and flushes the directory.
fn replace_atomically(path: &Path, contents: &[u8], mode: u32) -> Result<(), FileError> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = path
        .parent()
        .ok_or_else(|| FileError::Invalid("the file has no folder".into()))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let tmp = dir.join(format!(
        ".{name}.atreon-{}-{nanos:x}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(contents)?;
        // The umask does not apply to an explicit chmod.
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        File::open(dir)?.sync_all()
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(io_error(path, &e));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// HTTP

fn worktree_root(base: PathBuf) -> Root {
    Root {
        base,
        writable: true,
        top: None,
        denylist: false,
        hide_git: true,
    }
}

fn private_root(base: PathBuf) -> Root {
    Root {
        base,
        writable: false,
        top: None,
        denylist: false,
        hide_git: true,
    }
}

fn agent_root(base: PathBuf, top: Option<&'static [&'static str]>) -> Root {
    Root {
        base,
        writable: true,
        top,
        denylist: true,
        hide_git: true,
    }
}

/// The agent configuration folders: (label, root).
fn agent_roots(inner: &StateInner) -> Vec<(&'static str, Root)> {
    let home = &inner.tools.home;
    let config_home = inner
        .tools
        .config_home
        .clone()
        .unwrap_or_else(|| home.join(".config"));
    vec![
        (
            "Claude Code config",
            agent_root(home.join(".claude"), Some(CLAUDE_ENTRIES)),
        ),
        (
            "Codex config",
            agent_root(home.join(".codex"), Some(CODEX_ENTRIES)),
        ),
        (
            "OpenCode config",
            agent_root(config_home.join("opencode"), None),
        ),
    ]
}

/// Paths no folder may reach, whatever links say: the instance data
/// (database, lock, settings), the base checkouts and the instance config.
fn forbidden(inner: &StateInner) -> Vec<PathBuf> {
    let ws = inner.workspace();
    let mut paths = vec![ws.root().data_dir(), ws.root().repositories_dir()];
    if let Some(cli) = &inner.tools.agent_cli {
        paths.push(cli.config.clone());
    }
    paths
        .into_iter()
        .filter_map(|p| fs::canonicalize(p).ok())
        .collect()
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Checks an absolute path from the client and returns it without a
/// trailing `/`, with `~` expanded to `home`.
pub(crate) fn normalize(path: &str, home: &Path) -> Result<PathBuf, FileError> {
    let path = path.trim();
    if path.len() > MAX_PATH_BYTES {
        return Err(FileError::Invalid("the path is too long".into()));
    }
    if path.contains('\0') {
        return Err(FileError::Invalid("the path contains NUL".into()));
    }
    let (base, rest) = if path == "~" {
        (home.to_path_buf(), "")
    } else if let Some(rest) = path.strip_prefix("~/") {
        (home.to_path_buf(), rest)
    } else if let Some(rest) = path.strip_prefix('/') {
        (PathBuf::from("/"), rest)
    } else {
        return Err(FileError::Invalid(
            "enter an absolute path, such as /srv/atreon/rooms".into(),
        ));
    };
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.is_empty() {
        return Ok(base);
    }
    let parts: Vec<&str> = rest.split('/').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || *p == "." || *p == "..")
    {
        return Err(FileError::Invalid(
            "the path has an empty, \".\" or \"..\" segment".into(),
        ));
    }
    Ok(parts.iter().fold(base, |p, n| p.join(n)))
}

/// `path` relative to `base` or to `base`'s real location (a pasted path
/// may name either), as `/`-joined names; `None` when it is not inside.
fn relative_to(path: &Path, base: &Path) -> Option<String> {
    let rel = match path.strip_prefix(base) {
        Ok(rel) => rel.to_path_buf(),
        Err(_) => path
            .strip_prefix(fs::canonicalize(base).ok()?)
            .ok()?
            .to_path_buf(),
    };
    let names: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
    Some(names?.join("/"))
}

/// What an absolute path is in the explorer.
enum Place {
    /// The managed root: `rooms/` and the agents' folders.
    Home,
    /// `<root>/rooms`.
    Rooms,
    /// `<root>/rooms/room-<id>`.
    Room(RoomId),
    /// Inside a worktree, `.atreon` or agent folder: the folder, the path
    /// relative to it, and the path of the folder itself as shown.
    In(Root, String, PathBuf),
}

/// Maps an absolute path to its place, or refuses it.
fn locate(inner: &StateInner, path: &Path) -> Result<Place, ApiError> {
    let ws = inner.workspace();
    let home = ws.root().path().to_path_buf();
    let rooms = ws.root().rooms_dir();
    let outside = || {
        ApiError::from(FileError::Forbidden(format!(
            "{} is outside the file explorer; it shows the rooms of this instance and the agents' configuration",
            path.display()
        )))
    };
    if let Some(rel) = relative_to(path, &rooms) {
        let mut parts = rel.split('/').filter(|p| !p.is_empty());
        let Some(dir) = parts.next() else {
            return Ok(Place::Rooms);
        };
        let room = ws
            .room_by_dir(dir)?
            .ok_or_else(|| FileError::NotFound(format!("{} is not a room", path.display())))?;
        let record = ws.room(room)?;
        let Some(what) = parts.next() else {
            return Ok(Place::Room(room));
        };
        let rest = parts.collect::<Vec<_>>().join("/");
        let (root, shown) = if what == ".atreon" {
            (
                private_root(ws.private_dir(room)),
                rooms.join(dir).join(what),
            )
        } else {
            let repo = repo_id(what)
                .map_err(|_| FileError::NotFound(format!("{} does not exist", path.display())))?;
            if !record.members.iter().any(|m| m.repo_id == repo) {
                return Err(
                    FileError::NotFound(format!("{} does not exist", path.display())).into(),
                );
            }
            (
                worktree_root(ws.worktree_path(room, &repo)),
                rooms.join(dir).join(what),
            )
        };
        return Ok(Place::In(root, rest, shown));
    }
    if relative_to(path, &home).is_some_and(|r| r.is_empty()) {
        return Ok(Place::Home);
    }
    drop(ws);
    for (_, root) in agent_roots(inner) {
        if let Some(rel) = relative_to(path, &root.base) {
            let shown = root.base.clone();
            return Ok(Place::In(root, rel, shown));
        }
    }
    Err(outside())
}

/// Refuses paths that reach the instance's own files.
fn guard(inner: &StateInner, root: &Root, rel: &str) -> Result<(), ApiError> {
    let path = root.resolve(rel)?;
    if forbidden(inner).iter().any(|f| path.starts_with(f)) {
        return Err(FileError::Forbidden("the path is part of the instance".into()).into());
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub(crate) struct PlaceDto {
    pub(crate) label: String,
    pub(crate) path: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct PlacesDto {
    /// The managed root, where the explorer starts.
    pub(crate) home: String,
    pub(crate) rooms: String,
    /// The agents' configuration folders that exist.
    pub(crate) agents: Vec<PlaceDto>,
}

pub(crate) async fn places(State(state): State<AppState>) -> Result<Json<PlacesDto>, ApiError> {
    blocking(&state, move |inner| {
        let (home, rooms) = {
            let ws = inner.workspace();
            (ws.root().path().to_path_buf(), ws.root().rooms_dir())
        };
        Ok(Json(PlacesDto {
            home: home.display().to_string(),
            rooms: rooms.display().to_string(),
            agents: agent_roots(inner)
                .into_iter()
                .filter(|(_, r)| r.base.is_dir())
                .map(|(label, r)| PlaceDto {
                    label: label.into(),
                    path: r.base.display().to_string(),
                })
                .collect(),
        }))
    })
    .await
}

#[derive(Debug, Serialize)]
pub(crate) struct FolderDto {
    /// The folder, as an absolute path.
    pub(crate) path: String,
    /// The folder above, while it is still in the explorer.
    pub(crate) parent: Option<String>,
    /// Files here can be edited.
    pub(crate) writable: bool,
    pub(crate) entries: Vec<EntryDto>,
    pub(crate) truncated: bool,
}

fn dir_entry(name: impl Into<String>, target: Option<String>) -> EntryDto {
    EntryDto {
        name: name.into(),
        kind: EntryKind::Dir,
        size: None,
        link: target.is_some(),
        target,
        label: None,
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct Location {
    path: String,
}

pub(crate) async fn list_dir(
    State(state): State<AppState>,
    Query(q): Query<Location>,
) -> Result<Json<FolderDto>, ApiError> {
    blocking(&state, move |inner| {
        let path = normalize(&q.path, &inner.tools.home)?;
        let home = inner.workspace().root().path().to_path_buf();
        let folder = match locate(inner, &path)? {
            Place::Home => {
                let mut entries = vec![dir_entry("rooms", None)];
                for (label, root) in agent_roots(inner) {
                    if root.base.is_dir() {
                        let mut e = dir_entry(
                            root.base
                                .file_name()
                                .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                            Some(root.base.display().to_string()),
                        );
                        e.label = Some(label.into());
                        entries.push(e);
                    }
                }
                FolderDto {
                    path: home.display().to_string(),
                    parent: None,
                    writable: false,
                    entries,
                    truncated: false,
                }
            }
            Place::Rooms => {
                let ws = inner.workspace();
                // `rooms()` lists the newest first.
                let entries: Vec<EntryDto> = ws
                    .rooms()?
                    .iter()
                    .filter(|r| is_real_dir(&ws.root().rooms_dir().join(&r.dir)))
                    .map(|r| {
                        let mut e = dir_entry(r.dir.clone(), None);
                        e.label = Some(format!("#{} {}", r.id.get(), r.title));
                        e
                    })
                    .collect();
                FolderDto {
                    path: ws.root().rooms_dir().display().to_string(),
                    parent: Some(home.display().to_string()),
                    writable: false,
                    entries,
                    truncated: false,
                }
            }
            Place::Room(room) => {
                let ws = inner.workspace();
                let record = ws.room(room)?;
                let mut entries: Vec<EntryDto> = record
                    .members
                    .iter()
                    .filter(|m| is_real_dir(&ws.worktree_path(room, &m.repo_id)))
                    .map(|m| dir_entry(m.repo_id.as_str(), None))
                    .collect();
                entries.sort_by(|a, b| a.name.cmp(&b.name));
                if is_real_dir(&ws.private_dir(room)) {
                    entries.push(dir_entry(".atreon", None));
                }
                FolderDto {
                    path: ws.room_dir(room).display().to_string(),
                    parent: Some(ws.root().rooms_dir().display().to_string()),
                    writable: false,
                    entries,
                    truncated: false,
                }
            }
            Place::In(root, rel, base) => {
                guard(inner, &root, &rel)?;
                let listing = list(&root, &rel)?;
                let here = if rel.is_empty() {
                    base.clone()
                } else {
                    base.join(&rel)
                };
                // Above a worktree or `.atreon` is the room; above an agent
                // folder is Home.
                let parent = if rel.is_empty() {
                    base.parent()
                        .filter(|p| p.starts_with(inner.workspace().root().rooms_dir()))
                        .map(|p| p.display().to_string())
                        .or_else(|| Some(home.display().to_string()))
                } else {
                    here.parent().map(|p| p.display().to_string())
                };
                FolderDto {
                    path: here.display().to_string(),
                    parent,
                    writable: root.writable,
                    entries: listing.entries,
                    truncated: listing.truncated,
                }
            }
        };
        Ok(Json(folder))
    })
    .await
}

/// The file at `path`, which must be inside a worktree, `.atreon` or agent
/// folder.
fn file_place(inner: &StateInner, path: &str) -> Result<(Root, String), ApiError> {
    let path = normalize(path, &inner.tools.home)?;
    match locate(inner, &path)? {
        Place::In(root, rel, _) if !rel.is_empty() => {
            guard(inner, &root, &rel)?;
            Ok((root, rel))
        }
        _ => Err(FileError::Invalid(format!("{} is a folder", path.display())).into()),
    }
}

pub(crate) async fn read_file(
    State(state): State<AppState>,
    Query(q): Query<Location>,
) -> Result<Json<FileDto>, ApiError> {
    blocking(&state, move |inner| {
        let (root, rel) = file_place(inner, &q.path)?;
        Ok(Json(read(&root, &rel)?))
    })
    .await
}

#[derive(Debug, Deserialize)]
pub(crate) struct WriteFile {
    path: String,
    /// The version the client loaded.
    version: String,
    content: String,
}

pub(crate) async fn write_file(
    State(state): State<AppState>,
    Json(body): Json<WriteFile>,
) -> Result<Json<SavedDto>, ApiError> {
    blocking(&state, move |inner| {
        let (root, rel) = file_place(inner, &body.path)?;
        Ok(Json(write(&root, &rel, &body.version, &body.content)?))
    })
    .await
}

// ---------------------------------------------------------------------------
// Download and upload

/// What a download link serves.
enum Plan {
    File {
        path: PathBuf,
        name: String,
    },
    Zip {
        name: String,
        items: Vec<archive::Item>,
    },
}

/// Download links not yet used, by random ID; each lives a minute and
/// serves once. They name what was checked when the link was made.
static TICKETS: Mutex<Vec<(String, Instant, Plan)>> = Mutex::new(Vec::new());
const TICKET_TTL: Duration = Duration::from_secs(60);

/// The folders under `path` and the names they get, for a folder download
/// or a search: a folder inside a worktree, `.atreon` or agent folder, or
/// a whole room. `prefix` turns each folder's shown path into the names.
fn folder_sources(
    inner: &StateInner,
    path: &Path,
) -> Result<Vec<(Root, String, PathBuf)>, ApiError> {
    match locate(inner, path)? {
        Place::In(root, rel, base) => {
            guard(inner, &root, &rel)?;
            let shown = if rel.is_empty() {
                base
            } else {
                base.join(&rel)
            };
            Ok(vec![(root, rel, shown)])
        }
        Place::Room(room) => {
            let ws = inner.workspace();
            let record = ws.room(room)?;
            let dir = ws.room_dir(room);
            let mut out: Vec<_> = record
                .members
                .iter()
                .map(|m| {
                    (
                        worktree_root(ws.worktree_path(room, &m.repo_id)),
                        String::new(),
                        dir.join(m.repo_id.as_str()),
                    )
                })
                .filter(|(r, _, _)| is_real_dir(&r.base))
                .collect();
            if is_real_dir(&ws.private_dir(room)) {
                out.push((
                    private_root(ws.private_dir(room)),
                    String::new(),
                    dir.join(".atreon"),
                ));
            }
            Ok(out)
        }
        Place::Home | Place::Rooms => Err(FileError::Invalid(
            "open a room or a folder inside one; this listing cannot be downloaded or searched"
                .into(),
        )
        .into()),
    }
}

fn plan_download(inner: &StateInner, raw: &str) -> Result<Plan, ApiError> {
    let path = normalize(raw, &inner.tools.home)?;
    let top = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "download".into());
    if let Place::In(root, rel, _) = locate(inner, &path)?
        && !rel.is_empty()
    {
        guard(inner, &root, &rel)?;
        let resolved = root.resolve(&rel)?;
        if !resolved.is_dir() {
            open_checked(&resolved)?;
            return Ok(Plan::File {
                path: resolved,
                name: top,
            });
        }
    }
    let forbidden = forbidden(inner);
    let mut items = Vec::new();
    let mut visit = archive::collect_into(&mut items, &archive::ARCHIVE_LIMITS);
    for (root, rel, shown) in folder_sources(inner, &path)? {
        let sub = shown.strip_prefix(&path).unwrap_or(Path::new(""));
        let mut prefix = format!("{top}/");
        if !sub.as_os_str().is_empty() {
            prefix.push_str(&format!("{}/", sub.display()));
            visit(archive::Item {
                name: prefix.clone(),
                path: None,
                size: 0,
                mode: 0o755,
                modified: std::time::SystemTime::now(),
            })?;
        }
        archive::walk(&root, &rel, &prefix, &forbidden, &mut visit)?;
    }
    drop(visit);
    items.insert(
        0,
        archive::Item {
            name: format!("{top}/"),
            path: None,
            size: 0,
            mode: 0o755,
            modified: std::time::SystemTime::now(),
        },
    );
    Ok(Plan::Zip {
        name: format!("{top}.zip"),
        items,
    })
}

#[derive(Debug, Serialize)]
pub(crate) struct DownloadLinkDto {
    /// Fetch it once, within a minute, without the token.
    pub(crate) url: String,
}

/// Checks a file or folder and returns a one-time link that serves it.
pub(crate) async fn download_link(
    State(state): State<AppState>,
    Json(q): Json<Location>,
) -> Result<Json<DownloadLinkDto>, ApiError> {
    let plan = blocking(&state, move |inner| plan_download(inner, &q.path)).await?;
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| ApiError::internal(e.to_string()))?;
    let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let mut tickets = TICKETS.lock().unwrap_or_else(|p| p.into_inner());
    tickets.retain(|(_, made, _)| made.elapsed() < TICKET_TTL);
    if tickets.len() >= 64 {
        tickets.remove(0);
    }
    tickets.push((id.clone(), Instant::now(), plan));
    Ok(Json(DownloadLinkDto {
        url: format!("/api/v1/files/download/{id}"),
    }))
}

/// Serves a download link once. It needs no token: the link is the proof.
pub(crate) async fn download(
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<axum::response::Response, ApiError> {
    let plan = {
        let mut tickets = TICKETS.lock().unwrap_or_else(|p| p.into_inner());
        tickets.retain(|(_, made, _)| made.elapsed() < TICKET_TTL);
        let at = tickets
            .iter()
            .position(|(t, _, _)| *t == id)
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::NOT_FOUND,
                    "not_found",
                    "this download link was used or has expired; download again",
                )
            })?;
        tickets.remove(at).2
    };
    let name = match &plan {
        Plan::File { name, .. } | Plan::Zip { name, .. } => name.clone(),
    };
    let (tx, rx) = tokio::sync::mpsc::channel::<io::Result<Vec<u8>>>(8);
    let len = match plan {
        Plan::File { path, .. } => {
            let (file, meta) = tokio::task::spawn_blocking(move || open_checked(&path))
                .await
                .map_err(|e| ApiError::internal(e.to_string()))??;
            let size = meta.len();
            tokio::task::spawn_blocking(move || {
                let mut sink = ChunkSink::new(tx);
                let r = io::copy(&mut file.take(size), &mut sink).and_then(|_| sink.flush());
                if let Err(e) = r {
                    sink.fail(e);
                }
            });
            Some(size)
        }
        Plan::Zip { items, .. } => {
            tokio::task::spawn_blocking(move || {
                let mut sink = ChunkSink::new(tx);
                if let Err(e) = archive::write_zip(&items, &mut sink) {
                    sink.fail(e);
                }
            });
            None
        }
    };
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|chunk| (chunk, rx))
    });
    let disposition = format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{}",
        name.replace(
            |c: char| !c.is_ascii_graphic() || c == '"' || c == '\\',
            "_"
        ),
        percent_encode(&name)
    );
    let mut response = axum::response::Response::builder()
        .header(
            axum::http::header::CONTENT_TYPE,
            if len.is_none() {
                "application/zip"
            } else {
                "application/octet-stream"
            },
        )
        .header(axum::http::header::CONTENT_DISPOSITION, disposition)
        .header("X-Content-Type-Options", "nosniff")
        .header(axum::http::header::CACHE_CONTROL, "no-store");
    if let Some(len) = len {
        response = response.header(axum::http::header::CONTENT_LENGTH, len);
    }
    response
        .body(axum::body::Body::from_stream(stream))
        .map_err(|e| ApiError::internal(e.to_string()))
}

/// Sends what is written, in 64 KiB chunks, to a response body.
struct ChunkSink {
    tx: tokio::sync::mpsc::Sender<io::Result<Vec<u8>>>,
    buf: Vec<u8>,
}

impl ChunkSink {
    const CHUNK: usize = 64 * 1024;

    fn new(tx: tokio::sync::mpsc::Sender<io::Result<Vec<u8>>>) -> Self {
        Self {
            tx,
            buf: Vec::with_capacity(Self::CHUNK),
        }
    }

    /// Ends the body with an error, so the browser reports a failed download
    /// instead of saving a cut file.
    fn fail(&self, e: io::Error) {
        let _ = self.tx.blocking_send(Err(e));
    }

    fn send(&mut self) -> io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let chunk = std::mem::replace(&mut self.buf, Vec::with_capacity(Self::CHUNK));
        self.tx
            .blocking_send(Ok(chunk))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "the download was cancelled"))
    }
}

impl Write for ChunkSink {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        if self.buf.len() >= Self::CHUNK {
            self.send()?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.send()
    }
}

// ---------------------------------------------------------------------------
// Search

/// The most results one search returns.
const MAX_SEARCH_RESULTS: usize = 200;
/// The most files and folders one search looks at.
const MAX_SEARCH_VISITS: usize = 50_000;

#[derive(Debug, Deserialize)]
pub(crate) struct SearchQuery {
    path: String,
    q: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct SearchHitDto {
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) kind: EntryKind,
    pub(crate) size: Option<u64>,
}

#[derive(Debug, Serialize)]
pub(crate) struct SearchDto {
    pub(crate) hits: Vec<SearchHitDto>,
    /// The search stopped before looking everywhere.
    pub(crate) truncated: bool,
}

/// Finds files and folders under `path` whose name contains `q`, ignoring
/// case.
pub(crate) async fn search(
    State(state): State<AppState>,
    Query(q): Query<SearchQuery>,
) -> Result<Json<SearchDto>, ApiError> {
    blocking(&state, move |inner| {
        let needle = q.q.trim().to_lowercase();
        if needle.is_empty() || needle.len() > 255 {
            return Err(FileError::Invalid("enter a name to look for".into()).into());
        }
        let path = normalize(&q.path, &inner.tools.home)?;
        let forbidden = forbidden(inner);
        let mut hits = Vec::new();
        let mut visits = 0usize;
        let truncated = std::cell::Cell::new(false);
        let mut visit = |item: archive::Item| -> Result<bool, FileError> {
            visits += 1;
            let full = item.name.trim_end_matches('/');
            let name = full.rsplit('/').next().unwrap_or(full);
            if name.to_lowercase().contains(&needle) {
                hits.push(SearchHitDto {
                    path: full.to_owned(),
                    name: name.to_owned(),
                    kind: if item.path.is_some() {
                        EntryKind::File
                    } else {
                        EntryKind::Dir
                    },
                    size: item.path.is_some().then_some(item.size),
                });
            }
            if hits.len() >= MAX_SEARCH_RESULTS || visits >= MAX_SEARCH_VISITS {
                truncated.set(true);
                return Ok(false);
            }
            Ok(true)
        };
        for (root, rel, shown) in folder_sources(inner, &path)? {
            let prefix = format!("{}/", shown.display());
            archive::walk(&root, &rel, &prefix, &forbidden, &mut visit)?;
            if truncated.get() {
                break;
            }
        }
        drop(visit);
        Ok(Json(SearchDto {
            hits,
            truncated: truncated.get(),
        }))
    })
    .await
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[derive(Debug, Deserialize)]
pub(crate) struct UploadQuery {
    /// The folder, as an absolute path.
    dir: String,
    /// The new file's name, or a `/`-separated path below `dir` whose
    /// missing folders are created.
    name: String,
    /// Replace a file of the same name.
    #[serde(default)]
    replace: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct UploadedDto {
    pub(crate) path: String,
    pub(crate) size: u64,
}

/// Where an upload goes: the resolved destination, the path as shown, and
/// the mode of the file it replaces.
fn upload_target(
    inner: &StateInner,
    q: &UploadQuery,
) -> Result<(PathBuf, PathBuf, Option<u32>), ApiError> {
    let dir = normalize(&q.dir, &inner.tools.home)?;
    let Place::In(root, rel, base) = locate(inner, &dir)? else {
        return Err(FileError::ReadOnly(format!(
            "{} is not a folder files can be added to; open a worktree",
            dir.display()
        ))
        .into());
    };
    if !root.writable {
        return Err(
            FileError::ReadOnly("this folder is read-only in the file explorer".into()).into(),
        );
    }
    let parts = split(&q.name)?;
    let Some((name, folders)) = parts.split_last() else {
        return Err(FileError::Invalid("the file has no name".into()).into());
    };
    let name = *name;
    guard(inner, &root, &rel)?;
    let mut resolved = root.resolve(&rel)?;
    if !resolved.is_dir() {
        return Err(FileError::Invalid(format!("{} is not a folder", dir.display())).into());
    }
    for (depth, part) in (split(&rel)?.len()..).zip(parts.iter()) {
        if part.len() > 255 || !root.shows(part, depth) {
            return Err(FileError::Forbidden(format!("{part} cannot be added here")).into());
        }
    }
    // Missing folders are created; an existing one must be a real folder.
    let mut folder_rel = rel.clone();
    for part in folders {
        let next = resolved.join(part);
        match fs::symlink_metadata(&next) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => {
                return Err(
                    FileError::Forbidden(format!("{part} exists and is not a folder")).into(),
                );
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::create_dir(&next) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(io_error(&next, &e).into()),
            },
            Err(e) => return Err(io_error(&next, &e).into()),
        }
        folder_rel = if folder_rel.is_empty() {
            (*part).to_owned()
        } else {
            format!("{folder_rel}/{part}")
        };
        resolved = root.resolve(&folder_rel)?;
    }
    guard(inner, &root, &folder_rel)?;
    let dest = resolved.join(name);
    let mode = match fs::symlink_metadata(&dest) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(io_error(&dest, &e).into()),
        Ok(_) if !q.replace => {
            return Err(FileError::Exists(format!("{name} already exists in this folder")).into());
        }
        Ok(meta) if meta.is_file() => Some(meta.permissions().mode() & 0o7777),
        Ok(_) => {
            return Err(FileError::Forbidden(format!(
                "{name} exists and is not a regular file; it is not replaced"
            ))
            .into());
        }
    };
    let shown = if rel.is_empty() {
        base
    } else {
        base.join(&rel)
    }
    .join(&q.name);
    Ok((dest, shown, mode))
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateEntry {
    dir: String,
    name: String,
    kind: EntryKind,
}

pub(crate) async fn create_entry(
    State(state): State<AppState>,
    Json(entry): Json<CreateEntry>,
) -> Result<(StatusCode, Json<UploadedDto>), ApiError> {
    blocking(&state, move |inner| {
        if split(&entry.name)?.len() != 1 {
            return Err(ApiError::invalid("enter a single file or folder name"));
        }
        let query = UploadQuery {
            dir: entry.dir,
            name: entry.name,
            replace: false,
        };
        let (dest, shown, _) = upload_target(inner, &query)?;
        let result = match entry.kind {
            EntryKind::Dir => fs::DirBuilder::new().mode(0o700).create(&dest),
            EntryKind::File => OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&dest)
                .map(drop),
        };
        result.map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                FileError::Exists(format!("{} already exists in this folder", query.name))
            } else {
                io_error(&dest, &e)
            }
        })?;
        Ok((
            StatusCode::CREATED,
            Json(UploadedDto {
                path: shown.to_string_lossy().into_owned(),
                size: 0,
            }),
        ))
    })
    .await
}

pub(crate) async fn upload(
    State(state): State<AppState>,
    Query(q): Query<UploadQuery>,
    body: axum::body::Body,
) -> Result<(StatusCode, Json<UploadedDto>), ApiError> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;

    let replace = q.replace;
    let (dest, shown, mode) = blocking(&state, move |inner| upload_target(inner, &q)).await?;
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let tmp = dest.with_file_name(format!(
        ".{}.atreon-upload-{}-{}",
        dest.file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default(),
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let written: Result<u64, ApiError> = async {
        let io = |e: io::Error| ApiError::from(io_error(&dest, &e));
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
            .await
            .map_err(io)?;
        let mut size = 0u64;
        let mut stream = body.into_data_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| ApiError::invalid(format!("the upload was cut: {e}")))?;
            size += chunk.len() as u64;
            if size > MAX_UPLOAD_BYTES {
                return Err(FileError::TooLarge(MAX_UPLOAD_BYTES).into());
            }
            file.write_all(&chunk).await.map_err(io)?;
        }
        file.set_permissions(fs::Permissions::from_mode(mode.unwrap_or(0o644)))
            .await
            .map_err(io)?;
        file.sync_all().await.map_err(io)?;
        Ok(size)
    }
    .await;
    let size = match written {
        Ok(size) => size,
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
    };
    let finish = {
        let (tmp, dest) = (tmp.clone(), dest.clone());
        tokio::task::spawn_blocking(move || -> Result<(), FileError> {
            let _guard = WRITE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
            if replace {
                fs::rename(&tmp, &dest).map_err(|e| io_error(&dest, &e))?;
            } else {
                // A hard link fails when the name exists, so a file that
                // appeared meanwhile is never replaced.
                fs::hard_link(&tmp, &dest).map_err(|e| {
                    if e.kind() == io::ErrorKind::AlreadyExists {
                        FileError::Exists(format!(
                            "{} already exists in this folder",
                            dest.file_name()
                                .map(|n| n.to_string_lossy())
                                .unwrap_or_default()
                        ))
                    } else {
                        io_error(&dest, &e)
                    }
                })?;
                let _ = fs::remove_file(&tmp);
            }
            if let Some(dir) = dest.parent() {
                let _ = File::open(dir).and_then(|d| d.sync_all());
            }
            Ok(())
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
    };
    if let Err(e) = finish {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e.into());
    }
    Ok((
        StatusCode::CREATED,
        Json(UploadedDto {
            path: shown.display().to_string(),
            size,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn root(base: &Path) -> Root {
        worktree_root(base.to_path_buf())
    }

    #[test]
    fn rejects_paths_that_are_not_plain_relative_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let r = root(tmp.path());
        for bad in [
            "/etc/passwd",
            "../x",
            "a/../../x",
            "a//b",
            "./a",
            "a\0b",
            "a/",
        ] {
            assert!(
                matches!(r.resolve(bad), Err(FileError::Invalid(_))),
                "{bad:?} was accepted"
            );
        }
        assert!(matches!(r.resolve("missing"), Err(FileError::NotFound(_))));
        assert_eq!(
            r.resolve("").unwrap(),
            fs::canonicalize(tmp.path()).unwrap()
        );
    }

    #[test]
    fn links_may_not_leave_the_root() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("wt");
        fs::create_dir(&base).unwrap();
        fs::write(tmp.path().join("outside.txt"), "secret").unwrap();
        fs::write(base.join("inside.txt"), "ok").unwrap();
        symlink(tmp.path().join("outside.txt"), base.join("out")).unwrap();
        symlink(tmp.path(), base.join("up")).unwrap();
        symlink("inside.txt", base.join("in")).unwrap();
        let r = root(&base);

        assert!(matches!(r.resolve("out"), Err(FileError::Forbidden(_))));
        assert!(matches!(
            r.resolve("up/outside.txt"),
            Err(FileError::Forbidden(_))
        ));
        assert_eq!(read(&r, "in").unwrap().content.as_deref(), Some("ok"));

        let names: Vec<String> = list(&r, "")
            .unwrap()
            .entries
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["in", "inside.txt"]);
    }

    #[test]
    fn agent_roots_hide_credentials_and_other_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        for name in [
            "CLAUDE.md",
            "settings.json",
            ".credentials.json",
            "history.jsonl",
        ] {
            fs::write(base.join(name), "{}").unwrap();
        }
        fs::create_dir(base.join("agents")).unwrap();
        fs::write(base.join("agents/review.md"), "x").unwrap();
        fs::write(base.join("agents/api-token.md"), "x").unwrap();
        fs::write(base.join("agents/.env.local"), "x").unwrap();
        let r = agent_root(base.to_path_buf(), Some(CLAUDE_ENTRIES));

        let top: Vec<String> = list(&r, "")
            .unwrap()
            .entries
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(top, ["agents", "CLAUDE.md", "settings.json"]);
        let inner: Vec<String> = list(&r, "agents")
            .unwrap()
            .entries
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(inner, ["review.md"]);
        for hidden in [".credentials.json", "history.jsonl", "agents/api-token.md"] {
            assert!(
                matches!(r.resolve(hidden), Err(FileError::Forbidden(_))),
                "{hidden} was reachable"
            );
        }

        // A visible name that links to a hidden one is refused too.
        symlink("../.credentials.json", base.join("agents/creds")).unwrap();
        assert!(matches!(
            r.resolve("agents/creds"),
            Err(FileError::Forbidden(_))
        ));
        assert!(is_secret_name("auth.json"));
        assert!(is_secret_name("GITHUB_TOKEN"));
        assert!(!is_secret_name("config.toml"));
    }

    #[test]
    fn git_is_hidden_in_worktrees() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join(".git"), "gitdir: x").unwrap();
        fs::write(tmp.path().join("a.rs"), "fn main() {}").unwrap();
        let r = root(tmp.path());
        let names: Vec<String> = list(&r, "")
            .unwrap()
            .entries
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["a.rs"]);
        assert!(matches!(r.resolve(".git"), Err(FileError::Forbidden(_))));
    }

    #[test]
    fn reports_binary_and_large_files() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("bin"), [0u8, 1, 2]).unwrap();
        fs::write(tmp.path().join("latin1"), [0xe9u8]).unwrap();
        let big = vec![b'a'; MAX_FILE_BYTES as usize + 1];
        fs::write(tmp.path().join("big"), &big).unwrap();
        let r = root(tmp.path());
        assert_eq!(read(&r, "bin").unwrap().kind, FileContent::Binary);
        assert_eq!(read(&r, "latin1").unwrap().kind, FileContent::Binary);
        let file = read(&r, "big").unwrap();
        assert_eq!(file.kind, FileContent::TooLarge);
        assert!(file.content.is_none());
        assert!(matches!(
            write(&r, "big", "x", "y"),
            Err(FileError::TooLarge(_))
        ));
    }

    #[test]
    fn read_only_roots_refuse_writes() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("handoff.md"), "x").unwrap();
        let r = private_root(tmp.path().to_path_buf());
        let file = read(&r, "handoff.md").unwrap();
        assert!(!file.writable);
        assert!(matches!(
            write(&r, "handoff.md", file.version.as_deref().unwrap(), "y"),
            Err(FileError::ReadOnly(_))
        ));
        assert_eq!(
            fs::read_to_string(tmp.path().join("handoff.md")).unwrap(),
            "x"
        );
    }

    #[test]
    fn writes_replace_atomically_and_keep_the_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("run.sh");
        fs::write(&path, "echo a\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
        let ino = fs::metadata(&path).unwrap().ino();
        let r = root(tmp.path());

        let loaded = read(&r, "run.sh").unwrap();
        assert!(loaded.writable);
        let saved = write(&r, "run.sh", loaded.version.as_deref().unwrap(), "echo b\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "echo b\n");
        assert_eq!(saved.version, version_of(b"echo b\n"));
        let meta = fs::metadata(&path).unwrap();
        assert_eq!(meta.permissions().mode() & 0o7777, 0o750);
        assert_ne!(meta.ino(), ino, "the file was replaced, not rewritten");
        // No temporary file is left behind.
        let names: Vec<_> = fs::read_dir(tmp.path()).unwrap().collect();
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn stale_versions_conflict() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("a.md");
        fs::write(&path, "one").unwrap();
        let r = root(tmp.path());
        let loaded = read(&r, "a.md").unwrap();
        fs::write(&path, "two").unwrap();
        let err = write(&r, "a.md", loaded.version.as_deref().unwrap(), "mine").unwrap_err();
        assert_eq!(
            err,
            FileError::Changed {
                current: version_of(b"two")
            }
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
    }

    #[test]
    fn writes_through_an_inner_link_replace_the_target() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("real.md"), "a").unwrap();
        symlink("real.md", tmp.path().join("alias.md")).unwrap();
        let r = root(tmp.path());
        let loaded = read(&r, "alias.md").unwrap();
        write(&r, "alias.md", loaded.version.as_deref().unwrap(), "b").unwrap();
        assert_eq!(fs::read_to_string(tmp.path().join("real.md")).unwrap(), "b");
        assert!(
            fs::symlink_metadata(tmp.path().join("alias.md"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }
}
