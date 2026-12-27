//! Script sheets: the main commands of a repository, recorded by agents.
//!
//! One file per repository, `data/scripts/<repo-id>.json`, shared by every
//! room. A sheet is replaced whole, at most once a day, and one that cannot
//! be read is never replaced. The commands are only shown to the operator;
//! nothing runs them.

use std::collections::HashSet;
use std::fs::{self, DirBuilder, File};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use atreon_core::RepoId;
use serde::{Deserialize, Serialize};
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

use crate::{FilesError, fsx};

/// Most scripts a sheet lists.
pub const MAX_SCRIPTS: usize = 8;
const MAX_SHEET_BYTES: u64 = 16 * 1024;
const SHEET_VERSION: u32 = 1;
const MAX_COMMAND_CHARS: usize = 120;
const MAX_ENGINE_CHARS: usize = 24;
const MAX_DESCRIPTION_CHARS: usize = 40;
const MAX_DESCRIPTION_WORDS: usize = 4;
const MAX_BY_CHARS: usize = 64;
/// Shell syntax that shows a definition was pasted instead of the command
/// that runs it. `&` also covers `&&`, and `|` covers `||`.
const REFUSED_IN_COMMAND: [&str; 7] = ["&", ";", "|", "<", ">", "`", "$("];

/// One command of a repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    /// What the operator types from the repository root.
    pub command: String,
    /// The framework or runtime it works on, lowercase.
    pub engine: String,
    /// At most four words.
    pub description: String,
}

/// The stored sheet of one repository. The repository ID is the file name
/// only, so renaming a repository renames the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptSheet {
    pub version: u32,
    /// RFC 3339.
    pub updated_at: String,
    pub updated_by: String,
    /// Of the files that define scripts, when the sheet was saved.
    pub fingerprint: String,
    pub scripts: Vec<Script>,
}

/// The script sheets of an instance.
#[derive(Debug, Clone)]
pub struct ScriptSheets {
    dir: PathBuf,
}

/// Hidden characters that could disguise text: bidirectional controls,
/// zero-width characters, line separators, blank Hangul fillers and tags.
fn is_invisible(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}'
                | '\u{61c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{2069}'
                | '\u{3164}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{e0000}'..='\u{e007f}'
        )
}

/// The stored form of a script: trimmed, with a lowercase engine.
fn normalize(script: Script) -> Script {
    Script {
        command: script.command.trim().to_owned(),
        engine: script.engine.trim().to_lowercase(),
        description: script.description.trim().to_owned(),
    }
}

fn check_script(script: &Script) -> Result<(), String> {
    let Script {
        command,
        engine,
        description,
    } = script;
    if command.is_empty()
        || command.len() > MAX_COMMAND_CHARS
        || command.trim() != command
        || !command.bytes().all(|b| (b' '..=b'~').contains(&b))
    {
        return Err(format!(
            "a command is 1-{MAX_COMMAND_CHARS} printable ASCII characters: {command:?}"
        ));
    }
    if let Some(found) = REFUSED_IN_COMMAND.iter().find(|s| command.contains(**s)) {
        return Err(format!(
            "a command may not contain {found}: give the command that runs the script, not its \
             definition"
        ));
    }
    let engine_start = engine
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    if !engine_start
        || engine.len() > MAX_ENGINE_CHARS
        || engine.trim() != engine
        || !engine
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b" .+#/-".contains(&b))
    {
        return Err(format!(
            "an engine is 1-{MAX_ENGINE_CHARS} characters of a-z, 0-9, space and .+#/-, starting \
             with a letter or digit: {engine:?}"
        ));
    }
    let words = description.split_whitespace().count();
    if words == 0
        || words > MAX_DESCRIPTION_WORDS
        || description.chars().count() > MAX_DESCRIPTION_CHARS
        || description.trim() != description
        || description.chars().any(is_invisible)
        || !description.chars().any(char::is_alphanumeric)
    {
        return Err(format!(
            "a description is 1-{MAX_DESCRIPTION_WORDS} visible words, with a letter or digit, \
             and at most {MAX_DESCRIPTION_CHARS} characters: {description:?}"
        ));
    }
    Ok(())
}

fn check_scripts(scripts: &[Script]) -> Result<(), String> {
    if scripts.len() > MAX_SCRIPTS {
        return Err(format!("at most {MAX_SCRIPTS} scripts"));
    }
    let mut commands = HashSet::new();
    for script in scripts {
        check_script(script)?;
        if !commands.insert(script.command.as_str()) {
            return Err(format!("the command {:?} is repeated", script.command));
        }
    }
    Ok(())
}

impl ScriptSheet {
    fn updated(&self) -> Option<OffsetDateTime> {
        OffsetDateTime::parse(&self.updated_at, &Rfc3339).ok()
    }

    /// Whether it was saved today or later (a clock moved back), by the
    /// dates of `now`'s offset.
    fn saved_today(&self, now: OffsetDateTime) -> bool {
        self.updated()
            .and_then(|t| t.checked_to_offset(now.offset()))
            // An unrepresentable date is treated as today: never replaced.
            .is_none_or(|t| t.date() >= now.date())
    }

    fn parse(text: &str) -> Result<Self, String> {
        let sheet: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if sheet.version != SHEET_VERSION {
            return Err(format!("unsupported version {}", sheet.version));
        }
        if sheet.updated().is_none() {
            return Err("updated_at is not an RFC 3339 time".into());
        }
        if sheet.updated_by.chars().count() > MAX_BY_CHARS
            || sheet.updated_by.chars().any(is_invisible)
        {
            return Err("invalid updated_by".into());
        }
        if sheet.fingerprint.len() != 16
            || !sheet.fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("invalid fingerprint".into());
        }
        check_scripts(&sheet.scripts)?;
        Ok(sheet)
    }
}

/// The current time in the server's time zone, or UTC when it can't be read.
/// Days are counted in that zone.
fn local_now() -> OffsetDateTime {
    let now = OffsetDateTime::now_utc();
    let offset = UtcOffset::local_offset_at(now).unwrap_or(UtcOffset::UTC);
    now.to_offset(offset)
}

impl ScriptSheets {
    /// `data_dir` is the instance's `data/` directory.
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            dir: data_dir.join("scripts"),
        }
    }

    fn path(&self, repo: &RepoId) -> PathBuf {
        self.dir.join(format!("{repo}.json"))
    }

    fn invalid(path: &Path, error: impl Into<String>) -> FilesError {
        FilesError::InvalidScripts {
            file: path.display().to_string(),
            error: error.into(),
        }
    }

    /// Whether the folder exists. A link or anything else there is refused.
    fn has_dir(&self) -> Result<bool, FilesError> {
        match fs::symlink_metadata(&self.dir) {
            Ok(meta) if meta.is_dir() => Ok(true),
            Ok(_) => Err(Self::invalid(&self.dir, "not a directory")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(FilesError::io(&self.dir, e)),
        }
    }

    fn lock(&self) -> Result<File, FilesError> {
        fsx::lock(&self.dir.join(".lock"))
    }

    /// The repository's sheet, `None` while no agent has saved one. Creates
    /// nothing.
    pub fn read(&self, repo: &RepoId) -> Result<Option<ScriptSheet>, FilesError> {
        if !self.has_dir()? {
            return Ok(None);
        }
        let path = self.path(repo);
        let text = match fsx::read_bounded(&path, MAX_SHEET_BYTES)? {
            None => return Ok(None),
            Some(fsx::ReadOutcome::Text(text)) => text,
            Some(fsx::ReadOutcome::NotRegular) => {
                return Err(Self::invalid(&path, "not a regular file"));
            }
            Some(fsx::ReadOutcome::TooLarge) => {
                return Err(Self::invalid(
                    &path,
                    format!("larger than {MAX_SHEET_BYTES} bytes"),
                ));
            }
            Some(fsx::ReadOutcome::NotUtf8) => {
                return Err(Self::invalid(&path, "not UTF-8 text"));
            }
        };
        ScriptSheet::parse(&text)
            .map(Some)
            .map_err(|e| Self::invalid(&path, e))
    }

    /// Replaces the repository's sheet, unless it was already saved today or
    /// cannot be read.
    pub fn save(
        &self,
        repo: &RepoId,
        scripts: Vec<Script>,
        fingerprint: String,
        by: &str,
    ) -> Result<ScriptSheet, FilesError> {
        self.save_at(repo, scripts, fingerprint, by, local_now())
    }

    fn save_at(
        &self,
        repo: &RepoId,
        scripts: Vec<Script>,
        fingerprint: String,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<ScriptSheet, FilesError> {
        let scripts: Vec<Script> = scripts.into_iter().map(normalize).collect();
        check_scripts(&scripts).map_err(FilesError::Invalid)?;
        let updated_at = now
            .to_offset(UtcOffset::UTC)
            .replace_nanosecond(0)
            .ok()
            .and_then(|t| t.format(&Rfc3339).ok())
            .ok_or_else(|| FilesError::Invalid("the server clock is out of range".into()))?;
        let sheet = ScriptSheet {
            version: SHEET_VERSION,
            updated_at,
            updated_by: by.to_owned(),
            fingerprint,
            scripts,
        };
        let mut json =
            serde_json::to_vec_pretty(&sheet).map_err(|e| FilesError::Invalid(e.to_string()))?;
        json.push(b'\n');

        if let Err(e) = DirBuilder::new().mode(0o700).create(&self.dir)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(FilesError::io(&self.dir, e));
        }
        self.has_dir()?;
        let _lock = self.lock()?;
        // Checked again under the lock: two rooms may save at once.
        if self.read(repo)?.is_some_and(|old| old.saved_today(now)) {
            return Err(FilesError::ScriptsSavedToday(repo.clone()));
        }
        fsx::write_atomic(&self.path(repo), &json)?;
        Ok(sheet)
    }

    /// Whether the repository's scripts should be reviewed: there is no sheet,
    /// or it is from an earlier day and `fingerprint`, only called then,
    /// differs. A sheet that cannot be read is never due.
    pub fn due<E: From<FilesError>>(
        &self,
        repo: &RepoId,
        fingerprint: impl FnOnce() -> Result<String, E>,
    ) -> Result<bool, E> {
        self.due_at(repo, fingerprint, local_now())
    }

    fn due_at<E: From<FilesError>>(
        &self,
        repo: &RepoId,
        fingerprint: impl FnOnce() -> Result<String, E>,
        now: OffsetDateTime,
    ) -> Result<bool, E> {
        match self.read(repo) {
            Ok(None) => Ok(true),
            Ok(Some(sheet)) if sheet.saved_today(now) => Ok(false),
            Ok(Some(sheet)) => Ok(fingerprint()? != sheet.fingerprint),
            Err(FilesError::InvalidScripts { .. }) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Moves a sheet to a repository's new ID, replacing a leftover one there.
    /// Nothing happens when there is none to move, so it is safe to repeat.
    pub fn rename(&self, old: &RepoId, new: &RepoId) -> Result<(), FilesError> {
        if old == new || !self.has_dir()? {
            return Ok(());
        }
        let _lock = self.lock()?;
        let from = self.path(old);
        if !fsx::exists_no_follow(&from)? {
            return Ok(());
        }
        fs::rename(&from, self.path(new)).map_err(|e| FilesError::io(&from, e))?;
        File::open(&self.dir)
            .and_then(|dir| dir.sync_all())
            .map_err(|e| FilesError::io(&self.dir, e))
    }

    /// Deletes the repository's sheet, if any.
    pub fn remove(&self, repo: &RepoId) -> Result<(), FilesError> {
        if !self.has_dir()? {
            return Ok(());
        }
        let _lock = self.lock()?;
        let path = self.path(repo);
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(FilesError::io(&path, e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    const PRINT: &str = "0123456789abcdef";

    fn repo(s: &str) -> RepoId {
        RepoId::new(s).unwrap()
    }

    fn at(text: &str) -> OffsetDateTime {
        OffsetDateTime::parse(text, &Rfc3339).unwrap()
    }

    fn script(command: &str, engine: &str, description: &str) -> Script {
        Script {
            command: command.into(),
            engine: engine.into(),
            description: description.into(),
        }
    }

    fn dev() -> Script {
        script("pnpm run dev", "nextjs", "Start dev server")
    }

    fn sheets() -> (tempfile::TempDir, ScriptSheets) {
        let tmp = tempfile::tempdir().unwrap();
        let sheets = ScriptSheets::new(tmp.path().to_owned());
        (tmp, sheets)
    }

    fn save(
        sheets: &ScriptSheets,
        scripts: Vec<Script>,
        now: &str,
    ) -> Result<ScriptSheet, FilesError> {
        sheets.save_at(&repo("web"), scripts, PRINT.into(), "agent:codex", at(now))
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn saves_a_private_normalized_sheet() {
        let (tmp, sheets) = sheets();
        let web = repo("web");
        assert_eq!(sheets.read(&web).unwrap(), None);
        assert!(
            sheets
                .due(&web, || Ok::<_, FilesError>(PRINT.into()))
                .unwrap()
        );
        sheets.remove(&web).unwrap();
        sheets.rename(&web, &repo("site")).unwrap();
        assert!(
            !tmp.path().join("scripts").exists(),
            "reading creates nothing"
        );

        let saved = save(
            &sheets,
            vec![script(
                " pnpm run dev ",
                " NextJS ",
                " Iniciar en desarrollo ",
            )],
            "2026-12-01T10:00:00.5Z",
        )
        .unwrap();
        assert_eq!(saved.updated_at, "2026-12-01T10:00:00Z");
        assert_eq!(saved.scripts[0].command, "pnpm run dev");
        assert_eq!(saved.scripts[0].engine, "nextjs");
        assert_eq!(sheets.read(&web).unwrap(), Some(saved));
        assert_eq!(mode(&tmp.path().join("scripts")), 0o700);
        assert_eq!(mode(&tmp.path().join("scripts/web.json")), 0o600);

        sheets.rename(&web, &repo("site")).unwrap();
        sheets.rename(&web, &repo("site")).unwrap();
        assert_eq!(sheets.read(&web).unwrap(), None);
        assert!(sheets.read(&repo("site")).unwrap().is_some());
        sheets.remove(&repo("site")).unwrap();
        assert_eq!(sheets.read(&repo("site")).unwrap(), None);
    }

    #[test]
    fn checks_every_limit() {
        let (_tmp, sheets) = sheets();
        let many: Vec<Script> = (0..=MAX_SCRIPTS)
            .map(|n| script(&format!("make t{n}"), "make", "Test"))
            .collect();
        let mut bad = vec![many, vec![dev(), dev()]];
        let long = "a".repeat(MAX_COMMAND_CHARS + 1);
        for command in [
            "",
            &long,
            "a && b",
            "node index.js & tsc -w",
            "a || b",
            "a; b",
            "a | b",
            "a < b",
            "a > b",
            "echo `id`",
            "echo $(id)",
            "a\nb",
            "pnpm run d\u{200b}ev",
        ] {
            bad.push(vec![script(command, "rust", "Run")]);
        }
        let long = "a".repeat(MAX_ENGINE_CHARS + 1);
        for engine in ["", &long, "-node", "node_js", "r\u{fc}st"] {
            bad.push(vec![script("make", engine, "Run")]);
        }
        let long = "a".repeat(MAX_DESCRIPTION_CHARS + 1);
        for description in [
            "",
            &long,
            "one two three four five",
            "a\nb",
            "a\u{202e}b",
            "a\u{200b}b",
            "a\u{2066}b",
            "\u{3164}",
            "a\u{115f}",
            "a\u{1160}",
            "a\u{ffa0}",
            "a\u{e0041}",
            "...",
        ] {
            bad.push(vec![script("make", "make", description)]);
        }
        for scripts in bad {
            let shown = format!("{scripts:?}");
            assert!(
                matches!(
                    save(&sheets, scripts, "2026-12-01T10:00:00Z"),
                    Err(FilesError::Invalid(_))
                ),
                "{shown}"
            );
        }
        assert_eq!(sheets.read(&repo("web")).unwrap(), None);
        let eight: Vec<Script> = (0..MAX_SCRIPTS)
            .map(|n| script(&format!("make t{n}"), "c++/c#.net", "one two three four"))
            .collect();
        save(&sheets, eight, "2026-12-01T10:00:00Z").unwrap();
        save(&sheets, Vec::new(), "2026-12-02T10:00:00Z").unwrap();
    }

    #[test]
    fn one_save_a_day_by_the_server_date() {
        let (_tmp, sheets) = sheets();
        let web = repo("web");
        save(&sheets, vec![dev()], "2026-12-01T10:00:00Z").unwrap();
        for same_day in ["2026-12-01T23:59:59Z", "2026-11-30T10:00:00Z"] {
            assert!(matches!(
                save(&sheets, Vec::new(), same_day),
                Err(FilesError::ScriptsSavedToday(_))
            ));
            let due = sheets.due_at(
                &web,
                || -> Result<String, FilesError> { panic!("not called on the same day") },
                at(same_day),
            );
            assert!(!due.unwrap());
        }
        let due = |now: &str, print: &str| {
            sheets
                .due_at(&web, || Ok::<_, FilesError>(print.into()), at(now))
                .unwrap()
        };
        assert!(!due("2026-12-02T00:00:00Z", PRINT));
        assert!(due("2026-12-02T00:00:00Z", "ffffffffffffffff"));
        // Five hours behind UTC, 02:00 UTC is still the day of the save.
        assert!(!due("2026-12-01T21:00:00-05:00", "ffffffffffffffff"));
        // Ahead of UTC, the save and `now` both fall on December 2.
        save(&sheets, vec![dev()], "2026-12-02T20:00:00Z").unwrap();
        assert!(matches!(
            save(&sheets, vec![dev()], "2026-12-03T06:00:00+09:00"),
            Err(FilesError::ScriptsSavedToday(_))
        ));
        save(&sheets, vec![dev()], "2026-12-03T06:00:00Z").unwrap();
    }

    #[test]
    fn concurrent_saves_let_exactly_one_through() {
        let (_tmp, sheets) = sheets();
        let start = std::sync::Barrier::new(8);
        let results: Vec<_> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        save(&sheets, vec![dev()], "2026-12-01T10:00:00Z")
                    })
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert!(
            results
                .iter()
                .filter_map(|r| r.as_ref().err())
                .all(|e| matches!(e, FilesError::ScriptsSavedToday(_))),
            "{results:?}"
        );
    }

    #[test]
    fn invalid_files_and_links_are_kept() {
        let (tmp, sheets) = sheets();
        let web = repo("web");
        save(&sheets, vec![dev()], "2026-12-01T10:00:00Z").unwrap();
        let path = tmp.path().join("scripts/web.json");
        let good = fs::read_to_string(&path).unwrap();
        let large = " ".repeat(MAX_SHEET_BYTES as usize + 1);
        for text in [
            "{ hand edit",
            &good.replace("pnpm run dev", "a && b"),
            &good.replace("\"version\": 1", "\"version\": 2"),
            &large,
        ] {
            fs::write(&path, text).unwrap();
            assert!(matches!(
                sheets.read(&web),
                Err(FilesError::InvalidScripts { .. })
            ));
            assert!(
                !sheets
                    .due(&web, || Ok::<_, FilesError>(PRINT.into()))
                    .unwrap()
            );
            let err = save(&sheets, vec![dev()], "2026-12-05T10:00:00Z").unwrap_err();
            assert!(err.to_string().contains("web.json"), "{err}");
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }

        let elsewhere = tmp.path().join("elsewhere");
        fs::rename(tmp.path().join("scripts"), &elsewhere).unwrap();
        symlink(&elsewhere, tmp.path().join("scripts")).unwrap();
        fs::write(elsewhere.join("web.json"), &good).unwrap();
        assert!(sheets.read(&web).is_err());
        assert!(save(&sheets, vec![dev()], "2026-12-05T10:00:00Z").is_err());
        assert!(sheets.remove(&web).is_err());
        assert_eq!(
            fs::read_to_string(elsewhere.join("web.json")).unwrap(),
            good
        );
    }
}
