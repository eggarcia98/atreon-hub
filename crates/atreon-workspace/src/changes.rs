//! What changed in a room worktree, read from Git, and the operator's
//! review actions on it: accept (stage), undo an accept, and reject
//! (restore the earlier version).
//!
//! Two scopes are compared:
//! - **uncommitted**: the worktree and index against `HEAD` (`git status`);
//! - **branch**: `HEAD` against the merge base with the room's base, which
//!   is what a pull request would show.
//!
//! Every command runs the system `git` with explicit arguments. Paths are
//! literal (`--literal-pathspecs`), and repository settings that would run
//! programs while reading (`core.fsmonitor`, external diff, text
//! conversion) are turned off, since the repository is data. Before a reject
//! changes a file, the current file is copied to a backup folder, so a
//! rejected change can be recovered.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use crate::WorkspaceError;
use crate::git::{Git, GitError};

/// The most files listed per scope.
pub const MAX_FILES: usize = 1000;
/// Largest earlier version returned for review.
pub const MAX_ORIGINAL_BYTES: u64 = 2 * 1024 * 1024;

/// Read-only flags given to every command.
const SAFE: [&str; 3] = ["-c", "core.fsmonitor=false", "--literal-pathspecs"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Untracked,
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChangedFile {
    /// Relative to the worktree.
    pub path: String,
    /// The earlier path of a rename or copy.
    pub orig_path: Option<String>,
    pub kind: ChangeKind,
    /// Accepted: the change is in the index (uncommitted scope only).
    pub staged: bool,
    /// Not yet accepted: the worktree differs from the index.
    pub unstaged: bool,
    /// Lines added and removed; `None` for binary files or when unknown.
    pub added: Option<u64>,
    pub removed: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Operation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorktreeChanges {
    /// The checked-out branch; `None` when detached.
    pub branch: Option<String>,
    pub head: Option<String>,
    /// What the branch is compared with: the base ref when it still
    /// resolves, else the commit the room started from.
    pub base: String,
    pub merge_base: Option<String>,
    /// Commits on the branch that the base lacks, and the reverse.
    pub ahead: u64,
    pub behind: u64,
    /// A merge, rebase, cherry-pick or revert in progress.
    pub operation: Option<Operation>,
    pub uncommitted: Vec<ChangedFile>,
    pub branch_files: Vec<ChangedFile>,
    /// More than [`MAX_FILES`] files in a scope.
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Uncommitted,
    Branch,
}

/// An earlier version of a file, for comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Original {
    /// The file did not exist there.
    Absent,
    Text {
        content: String,
    },
    Binary {
        size: u64,
    },
    TooLarge {
        size: u64,
    },
}

fn invalid(message: impl Into<String>) -> WorkspaceError {
    WorkspaceError::InvalidInput(message.into())
}

/// A path relative to the worktree, without `..`, `.`, empty parts or a
/// `.git` part.
pub fn check_relative(path: &str) -> Result<(), WorkspaceError> {
    if path.is_empty() || path.contains('\0') || path.starts_with('/') || path.ends_with('/') {
        return Err(invalid(format!(
            "\"{path}\" is not a file path in the worktree"
        )));
    }
    for part in Path::new(path).components() {
        match part {
            Component::Normal(name) if name != ".git" => {}
            _ => {
                return Err(invalid(format!(
                    "\"{path}\" is not a file path in the worktree"
                )));
            }
        }
    }
    if path.split('/').any(|p| p.is_empty() || p == ".") {
        return Err(invalid(format!(
            "\"{path}\" is not a file path in the worktree"
        )));
    }
    Ok(())
}

fn args<'a>(rest: &[&'a str]) -> Vec<&'a str> {
    let mut all: Vec<&str> = SAFE.to_vec();
    all.extend_from_slice(rest);
    all
}

fn text(s: &[u8]) -> String {
    String::from_utf8_lossy(s).into_owned()
}

fn resolve(git: &Git, wt: &Path, rev: &str) -> Result<Option<String>, GitError> {
    let spec = format!("{rev}^{{commit}}");
    let out = git.output(
        Some(wt),
        &args(&["rev-parse", "--verify", "--quiet", &spec]),
    );
    match out {
        Ok(o) => Ok(Some(text(&o).trim().to_string())),
        Err(GitError::Failed { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Lines added and removed by path.
type Counts = HashMap<String, (Option<u64>, Option<u64>)>;

/// The branch, the `HEAD` commit and the changed files.
type Status = (Option<String>, Option<String>, Vec<ChangedFile>);

/// `git status --porcelain=v2 -z --branch`.
fn status(git: &Git, wt: &Path) -> Result<Status, GitError> {
    let out = git.output(
        Some(wt),
        &args(&[
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--untracked-files=all",
        ]),
    )?;
    let mut fields = out.split(|b| *b == 0).filter(|s| !s.is_empty());
    let (mut branch, mut head) = (None, None);
    let mut files = Vec::new();
    while let Some(entry) = fields.next() {
        let line = text(entry);
        if let Some(rest) = line.strip_prefix("# branch.head ") {
            branch = (rest != "(detached)").then(|| rest.to_string());
            continue;
        }
        if let Some(rest) = line.strip_prefix("# branch.oid ") {
            head = (rest != "(initial)").then(|| rest.to_string());
            continue;
        }
        let kind_char = line.chars().next().unwrap_or(' ');
        match kind_char {
            '1' | '2' | 'u' => {
                let n = match kind_char {
                    '1' => 9,
                    '2' => 10,
                    _ => 11,
                };
                let parts: Vec<&str> = line.splitn(n, ' ').collect();
                if parts.len() < n {
                    continue;
                }
                let xy: Vec<char> = parts[1].chars().collect();
                let (x, y) = (
                    xy.first().copied().unwrap_or('.'),
                    xy.get(1).copied().unwrap_or('.'),
                );
                let path = parts[n - 1].to_string();
                let orig_path = if kind_char == '2' {
                    fields.next().map(text)
                } else {
                    None
                };
                let kind = if kind_char == 'u' {
                    ChangeKind::Conflict
                } else {
                    let c = if y != '.' { y } else { x };
                    match c {
                        'A' => ChangeKind::Added,
                        'D' => ChangeKind::Deleted,
                        'R' => ChangeKind::Renamed,
                        'C' => ChangeKind::Copied,
                        'T' => ChangeKind::TypeChanged,
                        _ if x == 'R' => ChangeKind::Renamed,
                        _ if x == 'A' => ChangeKind::Added,
                        _ => ChangeKind::Modified,
                    }
                };
                let conflict = kind == ChangeKind::Conflict;
                files.push(ChangedFile {
                    path,
                    orig_path,
                    kind,
                    staged: !conflict && x != '.',
                    unstaged: conflict || y != '.',
                    added: None,
                    removed: None,
                });
            }
            '?' => files.push(ChangedFile {
                path: line[2..].to_string(),
                orig_path: None,
                kind: ChangeKind::Untracked,
                staged: false,
                unstaged: true,
                added: None,
                removed: None,
            }),
            _ => {}
        }
    }
    Ok((branch, head, files))
}

/// `git diff --numstat -z`: lines added and removed by path (the new path
/// of a rename). Binary files have no counts.
fn numstat(git: &Git, wt: &Path, range: &[&str]) -> Result<Counts, GitError> {
    let mut a = vec![
        "diff",
        "--numstat",
        "-z",
        "-M",
        "--no-ext-diff",
        "--no-textconv",
    ];
    a.extend_from_slice(range);
    let out = git.output(Some(wt), &args(&a))?;
    let mut map = HashMap::new();
    let mut fields = out.split(|b| *b == 0);
    while let Some(entry) = fields.next() {
        if entry.is_empty() {
            continue;
        }
        let line = text(entry);
        let mut cols = line.splitn(3, '\t');
        let (Some(add), Some(del), Some(path)) = (cols.next(), cols.next(), cols.next()) else {
            continue;
        };
        let path = if path.is_empty() {
            // A rename: the old and the new path follow.
            let _old = fields.next();
            match fields.next() {
                Some(new) => text(new),
                None => continue,
            }
        } else {
            path.to_string()
        };
        map.insert(path, (add.parse().ok(), del.parse().ok()));
    }
    Ok(map)
}

/// `git diff --name-status -z <from> <to>`.
fn name_status(git: &Git, wt: &Path, from: &str, to: &str) -> Result<Vec<ChangedFile>, GitError> {
    let out = git.output(
        Some(wt),
        &args(&[
            "diff",
            "--name-status",
            "-z",
            "-M",
            "--no-ext-diff",
            from,
            to,
        ]),
    )?;
    let mut fields = out.split(|b| *b == 0).filter(|s| !s.is_empty());
    let mut files = Vec::new();
    while let Some(status) = fields.next() {
        let status = text(status);
        let code = status.chars().next().unwrap_or('M');
        let (orig_path, path) = if matches!(code, 'R' | 'C') {
            let old = fields.next().map(text);
            (old, fields.next().map(text))
        } else {
            (None, fields.next().map(text))
        };
        let Some(path) = path else { break };
        let kind = match code {
            'A' => ChangeKind::Added,
            'D' => ChangeKind::Deleted,
            'R' => ChangeKind::Renamed,
            'C' => ChangeKind::Copied,
            'T' => ChangeKind::TypeChanged,
            'U' => ChangeKind::Conflict,
            _ => ChangeKind::Modified,
        };
        files.push(ChangedFile {
            path,
            orig_path,
            kind,
            staged: false,
            unstaged: false,
            added: None,
            removed: None,
        });
    }
    Ok(files)
}

fn operation(git: &Git, wt: &Path) -> Result<Option<Operation>, GitError> {
    let dir = git.git_dir(wt)?;
    Ok(if dir.join("MERGE_HEAD").exists() {
        Some(Operation::Merge)
    } else if dir.join("rebase-merge").exists() || dir.join("rebase-apply").exists() {
        Some(Operation::Rebase)
    } else if dir.join("CHERRY_PICK_HEAD").exists() {
        Some(Operation::CherryPick)
    } else if dir.join("REVERT_HEAD").exists() {
        Some(Operation::Revert)
    } else {
        None
    })
}

/// Lines of a new, untracked text file (counted up to 1 MiB).
fn count_lines(path: &Path) -> Option<u64> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 1024 * 1024 {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    let lines = bytes.iter().filter(|b| **b == b'\n').count() as u64;
    Some(if bytes.last().is_some_and(|b| *b != b'\n') {
        lines + 1
    } else {
        lines
    })
}

/// Changes of the worktree at `wt`, whose room started from `base_ref` at
/// `base_commit`.
pub fn changes(
    git: &Git,
    wt: &Path,
    base_ref: &str,
    base_commit: &str,
) -> Result<WorktreeChanges, WorkspaceError> {
    let (branch, head, mut uncommitted) = status(git, wt)?;
    if head.is_some() {
        let counts = numstat(git, wt, &["HEAD"])?;
        for f in &mut uncommitted {
            if let Some((a, r)) = counts.get(&f.path) {
                f.added = *a;
                f.removed = *r;
            }
        }
    }
    for f in &mut uncommitted {
        if f.kind == ChangeKind::Untracked {
            f.added = count_lines(&wt.join(&f.path));
            f.removed = f.added.map(|_| 0);
        }
    }

    let base = if resolve(git, wt, base_ref)?.is_some() {
        base_ref
    } else {
        base_commit
    }
    .to_string();
    let mut merge_base = None;
    let (mut ahead, mut behind) = (0, 0);
    let mut branch_files = Vec::new();
    if head.is_some() {
        if let Ok(out) = git.output(Some(wt), &args(&["merge-base", "HEAD", &base])) {
            merge_base = Some(text(&out).trim().to_string());
        }
        if let Ok(out) = git.output(
            Some(wt),
            &args(&[
                "rev-list",
                "--left-right",
                "--count",
                &format!("{base}...HEAD"),
            ]),
        ) {
            let counts = text(&out);
            let mut nums = counts
                .split_whitespace()
                .filter_map(|n| n.parse::<u64>().ok());
            behind = nums.next().unwrap_or(0);
            ahead = nums.next().unwrap_or(0);
        }
        if let Some(mb) = &merge_base {
            branch_files = name_status(git, wt, mb, "HEAD")?;
            let counts = numstat(git, wt, &[mb, "HEAD"])?;
            for f in &mut branch_files {
                if let Some((a, r)) = counts.get(&f.path) {
                    f.added = *a;
                    f.removed = *r;
                }
            }
        }
    }
    let truncated = uncommitted.len() > MAX_FILES || branch_files.len() > MAX_FILES;
    uncommitted.truncate(MAX_FILES);
    branch_files.truncate(MAX_FILES);
    // Conflicts first, then by path.
    uncommitted.sort_by(|a, b| {
        (a.kind != ChangeKind::Conflict, &a.path).cmp(&(b.kind != ChangeKind::Conflict, &b.path))
    });
    branch_files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(WorktreeChanges {
        branch,
        head,
        base,
        operation: operation(git, wt)?,
        merge_base,
        ahead,
        behind,
        uncommitted,
        branch_files,
        truncated,
    })
}

/// The listed change for `path` in `scope`, or an error: only listed files
/// can be compared or acted on.
pub fn find<'a>(
    c: &'a WorktreeChanges,
    scope: Scope,
    path: &str,
) -> Result<&'a ChangedFile, WorkspaceError> {
    check_relative(path)?;
    let list = match scope {
        Scope::Uncommitted => &c.uncommitted,
        Scope::Branch => &c.branch_files,
    };
    list.iter()
        .find(|f| f.path == path)
        .ok_or_else(|| invalid(format!("{path} has no change to review here")))
}

/// The commit a scope compares with: `HEAD`, or the merge base.
pub fn source(c: &WorktreeChanges, scope: Scope) -> Result<String, WorkspaceError> {
    match scope {
        Scope::Uncommitted => c
            .head
            .clone()
            .ok_or_else(|| invalid("the branch has no commit yet")),
        Scope::Branch => c
            .merge_base
            .clone()
            .ok_or_else(|| invalid("no merge base with the room's base")),
    }
}

/// The blob of `path` in commit `rev`, if any.
fn blob(git: &Git, wt: &Path, rev: &str, path: &str) -> Result<Option<String>, GitError> {
    let out = git.output(Some(wt), &args(&["ls-tree", "-z", rev, "--", path]))?;
    let entry = text(out.split(|b| *b == 0).next().unwrap_or_default());
    // "<mode> <type> <object>\t<path>"
    let meta = entry.split('\t').next().unwrap_or_default();
    let mut parts = meta.split(' ');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(_), Some("blob"), Some(object)) => Ok(Some(object.to_string())),
        _ => Ok(None),
    }
}

/// The version of `path` in commit `rev`.
pub fn original(git: &Git, wt: &Path, rev: &str, path: &str) -> Result<Original, WorkspaceError> {
    check_relative(path)?;
    let Some(object) = blob(git, wt, rev, path)? else {
        return Ok(Original::Absent);
    };
    let size: u64 = git
        .text(Some(wt), &args(&["cat-file", "-s", &object]))?
        .trim()
        .parse()
        .map_err(|_| GitError::Parse("cat-file -s".into()))?;
    if size > MAX_ORIGINAL_BYTES {
        return Ok(Original::TooLarge { size });
    }
    let bytes = git.output(Some(wt), &args(&["cat-file", "blob", &object]))?;
    if bytes.contains(&0) {
        return Ok(Original::Binary { size });
    }
    match String::from_utf8(bytes) {
        Ok(content) => Ok(Original::Text { content }),
        Err(_) => Ok(Original::Binary { size }),
    }
}

/// Whether a text still holds conflict markers.
pub fn has_conflict_markers(content: &[u8]) -> bool {
    content.split(|b| *b == b'\n').any(|line| {
        line.starts_with(b"<<<<<<< ")
            || line.starts_with(b">>>>>>> ")
            || line == b"<<<<<<<"
            || line == b">>>>>>>"
    })
}

/// Accepts an uncommitted change: `git add` (also for a deletion). A
/// conflict is accepted only once its markers are gone.
pub fn accept(git: &Git, wt: &Path, file: &ChangedFile) -> Result<(), WorkspaceError> {
    if file.kind == ChangeKind::Conflict
        && fs::read(wt.join(&file.path)).is_ok_and(|c| has_conflict_markers(&c))
    {
        return Err(invalid(format!(
            "{} still has conflict markers; resolve every block first",
            file.path
        )));
    }
    git.output(Some(wt), &args(&["add", "--all", "--", &file.path]))?;
    Ok(())
}

/// Undoes an accept: takes the change out of the index, keeping the file.
pub fn unaccept(git: &Git, wt: &Path, file: &ChangedFile) -> Result<(), WorkspaceError> {
    let mut a = vec!["restore", "--staged", "--", file.path.as_str()];
    if let Some(orig) = &file.orig_path {
        a.push(orig);
    }
    git.output(Some(wt), &args(&a))?;
    Ok(())
}

/// Copies the worktree's `path` into `backup` (same relative path), if it
/// is a regular file.
fn back_up(wt: &Path, path: &str, backup: &Path) -> Result<Option<PathBuf>, WorkspaceError> {
    let from = wt.join(path);
    match fs::symlink_metadata(&from) {
        Ok(m) if m.is_file() => {}
        _ => return Ok(None),
    }
    let to = backup.join(path);
    let io = |p: &Path| {
        let p = p.to_path_buf();
        move |source| WorkspaceError::Io { path: p, source }
    };
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(io(parent))?;
    }
    fs::copy(&from, &to).map_err(io(&to))?;
    Ok(Some(to))
}

fn remove_file(wt: &Path, path: &str) -> Result<(), WorkspaceError> {
    let p = wt.join(path);
    match fs::symlink_metadata(&p) {
        Ok(m) if m.is_dir() => Err(invalid(format!("{path} is a folder"))),
        Ok(_) => fs::remove_file(&p).map_err(|source| WorkspaceError::Io { path: p, source }),
        Err(_) => Ok(()),
    }
}

/// Rejects a change: the file goes back to its version in `rev` (`HEAD`
/// for uncommitted changes, the merge base for the branch), after the
/// current file is copied under `backup`. A file that did not exist there
/// is removed. Branch rejects change only the worktree, so they show as
/// uncommitted changes to commit.
pub fn reject(
    git: &Git,
    wt: &Path,
    scope: Scope,
    rev: &str,
    file: &ChangedFile,
    backup: &Path,
) -> Result<Option<PathBuf>, WorkspaceError> {
    let saved = back_up(wt, &file.path, backup)?;
    let mut paths = vec![file.path.as_str()];
    if let Some(orig) = &file.orig_path
        && file.kind == ChangeKind::Renamed
    {
        paths.push(orig);
    }
    for path in paths {
        let existed = blob(git, wt, rev, path)?.is_some();
        let tracked = !git
            .output(Some(wt), &args(&["ls-files", "-z", "--", path]))?
            .is_empty();
        match (existed, scope) {
            (true, Scope::Uncommitted) => {
                git.output(
                    Some(wt),
                    &args(&[
                        "restore",
                        &format!("--source={rev}"),
                        "--staged",
                        "--worktree",
                        "--",
                        path,
                    ]),
                )?;
            }
            (true, Scope::Branch) => {
                git.output(
                    Some(wt),
                    &args(&[
                        "restore",
                        &format!("--source={rev}"),
                        "--worktree",
                        "--",
                        path,
                    ]),
                )?;
            }
            (false, Scope::Uncommitted) if tracked => {
                // Added in the index: restore removes it from both.
                git.output(
                    Some(wt),
                    &args(&[
                        "restore",
                        &format!("--source={rev}"),
                        "--staged",
                        "--worktree",
                        "--",
                        path,
                    ]),
                )?;
                remove_file(wt, path)?;
            }
            (false, _) => remove_file(wt, path)?,
        }
    }
    Ok(saved)
}

/// A folder name for one reject's backup: `<stamp>-<repo>`.
pub fn backup_name(stamp: &str, repo: &str) -> OsString {
    let mut name = OsString::from(stamp);
    name.push("-");
    name.push(std::ffi::OsStr::from_bytes(repo.as_bytes()));
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn sh(dir: &Path, cmd: &str) {
        let ok = Command::new("sh")
            .arg("-c")
            .arg(cmd)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .status()
            .unwrap()
            .success();
        assert!(ok, "{cmd}");
    }

    fn repo() -> (tempfile::TempDir, Git) {
        let dir = tempfile::tempdir().unwrap();
        sh(
            dir.path(),
            "git init -q -b main && printf 'a\\nb\\n' > keep.txt && echo old > gone.txt && \
             git add . && git commit -qm init && git checkout -qb feat && \
             echo branch > added.txt && git add . && git commit -qm feat",
        );
        (dir, Git::discover().unwrap())
    }

    fn get<'a>(list: &'a [ChangedFile], path: &str) -> &'a ChangedFile {
        list.iter()
            .find(|f| f.path == path)
            .unwrap_or_else(|| panic!("{path} in {list:?}"))
    }

    #[test]
    fn lists_uncommitted_and_branch_changes() {
        let (dir, git) = repo();
        let wt = dir.path();
        sh(
            wt,
            "printf 'a\\nB\\nc\\n' > keep.txt && rm gone.txt && echo new > 'n w*.txt'",
        );
        let c = changes(&git, wt, "main", "main").unwrap();
        assert_eq!(c.branch.as_deref(), Some("feat"));
        assert_eq!((c.ahead, c.behind), (1, 0));
        let keep = get(&c.uncommitted, "keep.txt");
        assert_eq!(
            (keep.kind, keep.added, keep.removed),
            (ChangeKind::Modified, Some(2), Some(1))
        );
        assert_eq!(get(&c.uncommitted, "gone.txt").kind, ChangeKind::Deleted);
        let new = get(&c.uncommitted, "n w*.txt");
        assert_eq!((new.kind, new.added), (ChangeKind::Untracked, Some(1)));
        assert_eq!(get(&c.branch_files, "added.txt").kind, ChangeKind::Added);
        assert_eq!(c.operation, None);

        let rev = source(&c, Scope::Uncommitted).unwrap();
        assert_eq!(
            original(&git, wt, &rev, "keep.txt").unwrap(),
            Original::Text {
                content: "a\nb\n".into()
            }
        );
        assert_eq!(
            original(&git, wt, &rev, "n w*.txt").unwrap(),
            Original::Absent
        );
        assert!(find(&c, Scope::Uncommitted, "../x").is_err());
        assert!(find(&c, Scope::Uncommitted, "other.txt").is_err());
    }

    #[test]
    fn accept_unaccept_and_reject_with_a_backup() {
        let (dir, git) = repo();
        let wt = dir.path();
        sh(wt, "echo changed > keep.txt && echo new > 'n*.txt'");
        let backup = tempfile::tempdir().unwrap();

        let c = changes(&git, wt, "main", "main").unwrap();
        accept(&git, wt, get(&c.uncommitted, "keep.txt")).unwrap();
        let c = changes(&git, wt, "main", "main").unwrap();
        let keep = get(&c.uncommitted, "keep.txt");
        assert!(keep.staged && !keep.unstaged);
        unaccept(&git, wt, keep).unwrap();
        let c = changes(&git, wt, "main", "main").unwrap();
        assert!(!get(&c.uncommitted, "keep.txt").staged);

        // Rejecting restores HEAD's version and keeps a copy.
        let rev = source(&c, Scope::Uncommitted).unwrap();
        let saved = reject(
            &git,
            wt,
            Scope::Uncommitted,
            &rev,
            get(&c.uncommitted, "keep.txt"),
            backup.path(),
        )
        .unwrap();
        assert_eq!(fs::read_to_string(wt.join("keep.txt")).unwrap(), "a\nb\n");
        assert_eq!(fs::read_to_string(saved.unwrap()).unwrap(), "changed\n");
        // A new file is removed, after its copy.
        reject(
            &git,
            wt,
            Scope::Uncommitted,
            &rev,
            get(&c.uncommitted, "n*.txt"),
            backup.path(),
        )
        .unwrap();
        assert!(!wt.join("n*.txt").exists());
        assert!(backup.path().join("n*.txt").exists());

        // Rejecting a branch change brings back the merge base's version
        // in the worktree only.
        let c = changes(&git, wt, "main", "main").unwrap();
        let mb = source(&c, Scope::Branch).unwrap();
        reject(
            &git,
            wt,
            Scope::Branch,
            &mb,
            get(&c.branch_files, "added.txt"),
            backup.path(),
        )
        .unwrap();
        assert!(!wt.join("added.txt").exists());
        let c = changes(&git, wt, "main", "main").unwrap();
        assert_eq!(get(&c.uncommitted, "added.txt").kind, ChangeKind::Deleted);
    }

    #[test]
    fn conflicts_are_listed_and_accepted_only_when_resolved() {
        let (dir, git) = repo();
        let wt = dir.path();
        sh(
            wt,
            "git checkout -q main && echo main > keep.txt && git commit -qam m && \
             git checkout -q feat && echo feat > keep.txt && git commit -qam f && \
             (git merge -q main >/dev/null 2>&1 || true)",
        );
        let c = changes(&git, wt, "main", "main").unwrap();
        assert_eq!(c.operation, Some(Operation::Merge));
        let keep = get(&c.uncommitted, "keep.txt");
        assert_eq!(keep.kind, ChangeKind::Conflict);
        assert!(accept(&git, wt, keep).is_err());
        fs::write(wt.join("keep.txt"), "both\n").unwrap();
        accept(&git, wt, keep).unwrap();
        let c = changes(&git, wt, "main", "main").unwrap();
        assert!(get(&c.uncommitted, "keep.txt").staged);
    }

    #[test]
    fn paths_must_stay_in_the_worktree() {
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../b",
            "a//b",
            ".git/config",
            "a/./b",
            "dir/",
        ] {
            assert!(check_relative(bad).is_err(), "{bad}");
        }
        check_relative("src/a b*.ts").unwrap();
    }
}
