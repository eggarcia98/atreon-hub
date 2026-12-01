//! Task-private documents under `tasks/task-<id>/.ai-manager/`: finding
//! files and `handoff.json`.
//!
//! Files are the canonical record (there is no copy in SQLite). Every
//! write is atomic and owner-only; files that fail validation, for example
//! after a hand edit, are reported as invalid and never deleted. See
//! `docs/STORAGE_DESIGN.md` ("Task-local findings").

mod finding;
mod fsx;
mod handoff;
mod text;

use std::io;
use std::path::{Path, PathBuf};

use aim_core::{FindingId, RepoId, TaskId};

pub use finding::{
    Finding, FindingStatus, FindingType, MAX_BODY_CHARS, MAX_LOCATION_CHARS, MAX_TITLE_CHARS,
    NewFinding, Origin, Severity,
};
pub use handoff::{
    HANDOFF_VERSION, Handoff, HandoffEdit, MAX_ITEM_CHARS, MAX_ITEMS, MAX_TEXT_CHARS,
    PromptContext, PromptRepo, RepoAccess, render_prompt,
};

/// Largest finding file read, in bytes.
const MAX_FINDING_BYTES: u64 = 256 * 1024;
/// Largest `handoff.json` read, in bytes.
const MAX_HANDOFF_BYTES: u64 = 1024 * 1024;

/// Errors raised while reading or writing task files.
#[derive(Debug, thiserror::Error)]
pub enum FilesError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{0} already exists; it will not be overwritten")]
    Exists(PathBuf),
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("finding {0} does not exist in this task")]
    FindingNotFound(FindingId),
    #[error("finding file {file} is invalid: {error}")]
    InvalidFinding { file: String, error: String },
    #[error("handoff.json is invalid: {0}")]
    InvalidHandoff(String),
    #[error("handoff.json is missing")]
    MissingHandoff,
}

impl FilesError {
    fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}

/// One file in `findings/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindingEntry {
    Valid(Finding),
    /// Shown to the operator with the reason; never hidden or deleted.
    Invalid {
        file: String,
        error: String,
    },
}

/// Current UTC time in RFC 3339, whole seconds.
pub fn now_utc() -> String {
    use time::format_description::well_known::Rfc3339;
    time::OffsetDateTime::now_utc()
        .replace_nanosecond(0)
        .ok()
        .and_then(|t| t.format(&Rfc3339).ok())
        .unwrap_or_default()
}

/// The private files of one task.
#[derive(Debug, Clone)]
pub struct TaskFiles {
    task: TaskId,
    dir: PathBuf,
}

impl TaskFiles {
    /// `private_dir` is the task's `.ai-manager/` directory.
    pub fn new(task: TaskId, private_dir: PathBuf) -> Self {
        Self {
            task,
            dir: private_dir,
        }
    }

    pub fn findings_dir(&self) -> PathBuf {
        self.dir.join("findings")
    }

    pub fn handoff_path(&self) -> PathBuf {
        self.dir.join("handoff.json")
    }

    fn finding_path(&self, id: FindingId) -> PathBuf {
        self.findings_dir().join(finding::file_name(id))
    }

    /// Reads one file of `findings/` by name.
    fn read_entry(&self, name: &str, members: &[RepoId]) -> Result<FindingEntry, FilesError> {
        let invalid = |error: String| FindingEntry::Invalid {
            file: name.to_owned(),
            error,
        };
        let Some(stem) = name.strip_suffix(".md") else {
            return Ok(invalid("not a finding file (expected <id>.md)".into()));
        };
        let Ok(id) = stem.parse::<FindingId>() else {
            return Ok(invalid("the file name is not a finding ID".into()));
        };
        let text = match fsx::read_bounded(&self.findings_dir().join(name), MAX_FINDING_BYTES)? {
            None => return Err(FilesError::FindingNotFound(id)),
            Some(fsx::ReadOutcome::Text(text)) => text,
            Some(fsx::ReadOutcome::NotRegular) => {
                return Ok(invalid("not a regular file".into()));
            }
            Some(fsx::ReadOutcome::TooLarge) => {
                return Ok(invalid(format!("larger than {MAX_FINDING_BYTES} bytes")));
            }
            Some(fsx::ReadOutcome::NotUtf8) => return Ok(invalid("not UTF-8 text".into())),
        };
        let finding = match Finding::parse(&text) {
            Ok(f) => f,
            Err(e) => return Ok(invalid(e)),
        };
        if finding.id != id {
            return Ok(invalid(format!(
                "the file name does not match its id ({})",
                finding.id
            )));
        }
        if !members.contains(&finding.repository) {
            return Ok(invalid(format!(
                "repository {} is not part of this task",
                finding.repository
            )));
        }
        Ok(FindingEntry::Valid(finding))
    }

    /// Every finding file: valid ones newest first, then invalid ones by
    /// file name. Temporary files (names starting with `.`) are skipped.
    pub fn findings(&self, members: &[RepoId]) -> Result<Vec<FindingEntry>, FilesError> {
        let dir = self.findings_dir();
        let entries = std::fs::read_dir(&dir).map_err(|e| FilesError::io(&dir, e))?;
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| FilesError::io(&dir, e))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            match self.read_entry(&name, members) {
                // Removed while listing.
                Err(FilesError::FindingNotFound(_)) => {}
                other => out.push(other?),
            }
        }
        out.sort_by(|a, b| match (a, b) {
            (FindingEntry::Valid(a), FindingEntry::Valid(b)) => b
                .created_at
                .cmp(&a.created_at)
                .then_with(|| a.id.cmp(&b.id)),
            (FindingEntry::Valid(_), FindingEntry::Invalid { .. }) => std::cmp::Ordering::Less,
            (FindingEntry::Invalid { .. }, FindingEntry::Valid(_)) => std::cmp::Ordering::Greater,
            (FindingEntry::Invalid { file: a, .. }, FindingEntry::Invalid { file: b, .. }) => {
                a.cmp(b)
            }
        });
        Ok(out)
    }

    /// The valid finding `id`.
    pub fn finding(&self, id: FindingId, members: &[RepoId]) -> Result<Finding, FilesError> {
        match self.read_entry(&finding::file_name(id), members)? {
            FindingEntry::Valid(f) => Ok(f),
            FindingEntry::Invalid { file, error } => {
                Err(FilesError::InvalidFinding { file, error })
            }
        }
    }

    /// Validates and writes a new finding. Its repository must belong to
    /// the task (`members`).
    pub fn add_finding(&self, new: NewFinding, members: &[RepoId]) -> Result<Finding, FilesError> {
        if !members.contains(&new.repository) {
            return Err(FilesError::Invalid(format!(
                "repository {} is not part of task {} (task repositories: {})",
                new.repository,
                self.task,
                join(members)
            )));
        }
        let finding = Finding::create(new).map_err(FilesError::Invalid)?;
        fsx::create_atomic(&self.finding_path(finding.id), finding.render().as_bytes())?;
        Ok(finding)
    }

    /// Changes the status of a valid finding.
    pub fn set_status(
        &self,
        id: FindingId,
        status: FindingStatus,
        members: &[RepoId],
    ) -> Result<Finding, FilesError> {
        let mut finding = self.finding(id, members)?;
        if finding.status != status {
            finding.status = status;
            fsx::write_atomic(&self.finding_path(id), finding.render().as_bytes())?;
        }
        Ok(finding)
    }

    /// Writes the initial, empty `handoff.json` unless one exists.
    pub fn init_handoff(&self, repositories: Vec<RepoId>) -> Result<(), FilesError> {
        let handoff = Handoff::empty(self.task, repositories, now_utc());
        match fsx::create_atomic(&self.handoff_path(), &handoff.to_json()) {
            Ok(()) | Err(FilesError::Exists(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// The current, valid `handoff.json`.
    pub fn handoff(&self) -> Result<Handoff, FilesError> {
        let text = match fsx::read_bounded(&self.handoff_path(), MAX_HANDOFF_BYTES)? {
            None => return Err(FilesError::MissingHandoff),
            Some(fsx::ReadOutcome::Text(text)) => text,
            Some(fsx::ReadOutcome::NotRegular) => {
                return Err(FilesError::InvalidHandoff("not a regular file".into()));
            }
            Some(fsx::ReadOutcome::TooLarge) => {
                return Err(FilesError::InvalidHandoff(format!(
                    "larger than {MAX_HANDOFF_BYTES} bytes"
                )));
            }
            Some(fsx::ReadOutcome::NotUtf8) => {
                return Err(FilesError::InvalidHandoff("not UTF-8 text".into()));
            }
        };
        Handoff::parse(&text, self.task).map_err(FilesError::InvalidHandoff)
    }

    /// Replaces `handoff.json` with `edit`. Every referenced finding must
    /// be a valid finding of this task. An invalid existing file is
    /// replaced too: the operator saw it flagged and chose to save.
    pub fn save_handoff(
        &self,
        edit: HandoffEdit,
        members: &[RepoId],
    ) -> Result<Handoff, FilesError> {
        let edit = edit.normalized();
        for id in &edit.finding_ids {
            self.finding(*id, members)?;
        }
        let handoff = Handoff {
            version: HANDOFF_VERSION,
            task_id: self.task.get(),
            repositories: members.to_vec(),
            goal: edit.goal,
            progress: edit.progress,
            decisions: edit.decisions,
            next_steps: edit.next_steps,
            finding_ids: edit.finding_ids,
            source_session_id: edit.source_session_id,
            source_run_id: edit.source_run_id,
            updated_at: now_utc(),
        };
        handoff.validate(self.task).map_err(FilesError::Invalid)?;
        fsx::write_atomic(&self.handoff_path(), &handoff.to_json())?;
        Ok(handoff)
    }
}

fn join(repos: &[RepoId]) -> String {
    repos
        .iter()
        .map(RepoId::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Text appended to an agent's system prompt so it knows how to record a
/// finding when the operator asks. `program` is the absolute path of the
/// `ai-manager` binary; the instance config reaches the agent through
/// `AI_MANAGER_CONFIG`.
pub fn agent_instructions(program: &Path, task: TaskId, repositories: &[RepoId]) -> String {
    format!(
        "This session runs inside AI Session Manager, {task_dir}, with repositories: {repos}.\n\
         When the operator asks you to record a finding (a bug, security, performance, \
         refactor or improvement note for this task), record it with this command from inside \
         one of the task's repositories, instead of writing files yourself:\n\
         \n\
         {program} finding add --type <bug|security|performance|refactor|improvement> \
         --severity <low|medium|high|critical> --title \"<one line>\" --body \"<description>\" \
         [--repo <repository>] [--location <path:line>] [--action \"<suggested fix>\"]\n\
         \n\
         --repo defaults to the repository of the current directory. The command prints the new \
         finding ID. Run `{program} finding list` to see the task's findings. Only record \
         findings when the operator asks; never edit or delete files under .ai-manager/.",
        task_dir = task.dir_name(),
        repos = join(repositories),
        program = program.display(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn repo(s: &str) -> RepoId {
        RepoId::new(s).unwrap()
    }

    fn setup() -> (tempfile::TempDir, TaskFiles, Vec<RepoId>) {
        let tmp = tempfile::tempdir().unwrap();
        let private = tmp.path().join(".ai-manager");
        fs::create_dir_all(private.join("findings")).unwrap();
        let files = TaskFiles::new(TaskId::new(3).unwrap(), private);
        (tmp, files, vec![repo("frontend"), repo("backend")])
    }

    fn new_finding(repository: &str) -> NewFinding {
        NewFinding {
            repository: repo(repository),
            kind: FindingType::Security,
            severity: Severity::Critical,
            origin: Origin::Operator,
            title: "Secret in log".into(),
            description: "The token is logged.".into(),
            location: None,
            action: None,
        }
    }

    #[test]
    fn adds_lists_and_updates_findings() {
        let (_tmp, files, members) = setup();
        let first = files.add_finding(new_finding("backend"), &members).unwrap();
        let path = files.findings_dir().join(first.file_name());
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let err = files
            .add_finding(new_finding("other"), &members)
            .unwrap_err();
        assert!(err.to_string().contains("not part of task 3"), "{err}");

        let updated = files
            .set_status(first.id, FindingStatus::Resolved, &members)
            .unwrap();
        assert_eq!(updated.status, FindingStatus::Resolved);
        let listed = files.findings(&members).unwrap();
        assert_eq!(listed, vec![FindingEntry::Valid(updated)]);
        assert!(matches!(
            files.set_status(FindingId::generate(), FindingStatus::Open, &members),
            Err(FilesError::FindingNotFound(_))
        ));
    }

    #[test]
    fn invalid_files_are_listed_with_reasons_and_kept() {
        let (tmp, files, members) = setup();
        let good = files
            .add_finding(new_finding("frontend"), &members)
            .unwrap();
        let dir = files.findings_dir();
        fs::write(dir.join("notes.txt"), "x").unwrap();
        let wrong_id = FindingId::generate();
        fs::write(dir.join(format!("{wrong_id}.md")), good.render()).unwrap();
        let broken = FindingId::generate();
        fs::write(dir.join(format!("{broken}.md")), "# hand edit\n").unwrap();
        let outside = tmp.path().join("outside.md");
        fs::write(&outside, good.render()).unwrap();
        let linked = FindingId::generate();
        symlink(&outside, dir.join(format!("{linked}.md"))).unwrap();
        fs::write(dir.join(".tmp-ignored"), "x").unwrap();

        let listed = files.findings(&members).unwrap();
        assert_eq!(listed.len(), 5);
        assert_eq!(listed[0], FindingEntry::Valid(good.clone()));
        let reasons: Vec<String> = listed[1..]
            .iter()
            .map(|e| match e {
                FindingEntry::Invalid { file, error } => format!("{file}: {error}"),
                FindingEntry::Valid(_) => panic!("expected invalid"),
            })
            .collect();
        let all = reasons.join("\n");
        assert!(all.contains("notes.txt: not a finding file"), "{all}");
        assert!(all.contains("does not match its id"), "{all}");
        assert!(all.contains("must start with"), "{all}");
        assert!(all.contains("not a regular file"), "{all}");
        assert!(dir.join("notes.txt").exists(), "invalid files are kept");

        // A finding of a repository no longer in the task is flagged.
        let only_backend = [repo("backend")];
        assert!(matches!(
            files.findings(&only_backend).unwrap()[..],
            [FindingEntry::Invalid { .. }, ..]
        ));
        // Status changes refuse invalid files.
        assert!(matches!(
            files.set_status(broken, FindingStatus::Resolved, &members),
            Err(FilesError::InvalidFinding { .. })
        ));
    }

    #[test]
    fn handoff_init_save_and_invalid_file() {
        let (_tmp, files, members) = setup();
        assert!(matches!(files.handoff(), Err(FilesError::MissingHandoff)));
        files.init_handoff(members.clone()).unwrap();
        let initial = files.handoff().unwrap();
        assert!(initial.is_empty());
        // A second init keeps the existing file.
        files.init_handoff(vec![]).unwrap();
        assert_eq!(files.handoff().unwrap(), initial);

        let finding = files.add_finding(new_finding("backend"), &members).unwrap();
        let edit = HandoffEdit {
            goal: " Ship it ".into(),
            finding_ids: vec![finding.id],
            ..Default::default()
        };
        let saved = files.save_handoff(edit.clone(), &members).unwrap();
        assert_eq!(saved.goal, "Ship it");
        assert_eq!(files.handoff().unwrap(), saved);

        let missing = HandoffEdit {
            finding_ids: vec![FindingId::generate()],
            ..edit
        };
        assert!(matches!(
            files.save_handoff(missing, &members),
            Err(FilesError::FindingNotFound(_))
        ));

        fs::write(files.handoff_path(), "{ not json").unwrap();
        assert!(matches!(
            files.handoff(),
            Err(FilesError::InvalidHandoff(_))
        ));
        files
            .save_handoff(HandoffEdit::default(), &members)
            .unwrap();
        assert!(files.handoff().unwrap().is_empty());
    }

    #[test]
    fn agent_instructions_name_the_command_and_repositories() {
        let text = agent_instructions(
            Path::new("/home/svc/.local/bin/ai-manager"),
            TaskId::new(4).unwrap(),
            &[repo("frontend"), repo("backend")],
        );
        assert!(text.contains("task-4, with repositories: frontend, backend"));
        assert!(text.contains("/home/svc/.local/bin/ai-manager finding add --type"));
    }
}
