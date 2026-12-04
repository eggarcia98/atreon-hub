//! Pull request status of task branches, read with the GitHub CLI.
//!
//! For each task worktree that exists, the server runs
//! `gh pr list --head <branch> --state all --limit 1 --json ...` in that
//! worktree (`gh` finds the repository from its remote), as the service
//! user, with a minimal environment and a timeout. It only reads: it never
//! creates, edits or merges a pull request. Results are cached for a minute
//! so the UI can ask often. Without `gh`, or without a signed-in `gh`, the
//! answer says so and lists nothing.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;

/// How long one `gh` call may take.
const GH_TIMEOUT: Duration = Duration::from_secs(15);
/// How long an answer is reused.
const CACHE_FOR: Duration = Duration::from_secs(60);

/// The newest pull request whose head is a task branch.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct PullRequest {
    pub repo_id: String,
    pub branch: String,
    pub number: u64,
    /// `open`, `draft`, `merged` or `closed`.
    pub state: String,
    pub url: String,
    pub title: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct PullRequests {
    /// Whether `gh` was found.
    pub available: bool,
    /// Why nothing could be read, if so (for example, not signed in).
    pub problem: Option<String>,
    /// By task ID; tasks without a pull request are left out.
    pub tasks: BTreeMap<u64, Vec<PullRequest>>,
}

/// One task worktree to look up.
pub(crate) struct Lookup {
    pub task: u64,
    pub repo_id: String,
    pub branch: String,
    pub worktree: PathBuf,
}

type Cached = (Instant, Result<Option<PullRequest>, String>);

fn cache() -> &'static Mutex<HashMap<(PathBuf, String), Cached>> {
    static CACHE: OnceLock<Mutex<HashMap<(PathBuf, String), Cached>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// `gh` on `PATH`, or the distribution's `/usr/bin/gh`.
pub(crate) fn find_gh() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain([PathBuf::from("/usr/bin")])
        .map(|dir| dir.join("gh"))
        .find(|p| p.is_file())
}

/// Looks up every worktree in parallel (cached answers are reused).
pub(crate) fn pull_requests(home: &Path, lookups: Vec<Lookup>) -> PullRequests {
    let Some(gh) = find_gh() else {
        return PullRequests {
            available: false,
            problem: Some("The GitHub CLI (gh) is not installed for the service user.".into()),
            tasks: BTreeMap::new(),
        };
    };
    let results: Vec<(u64, Result<Option<PullRequest>, String>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = lookups
            .into_iter()
            .map(|l| {
                let gh = &gh;
                scope.spawn(move || (l.task, cached_lookup(gh, home, &l)))
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut out = PullRequests {
        available: true,
        problem: None,
        tasks: BTreeMap::new(),
    };
    for (task, result) in results {
        match result {
            Ok(Some(pr)) => out.tasks.entry(task).or_default().push(pr),
            Ok(None) => {}
            // A repository without a GitHub remote has no pull requests;
            // only problems that affect every lookup are reported.
            Err(problem) if problem.starts_with("gh: ") => {}
            Err(problem) => {
                out.problem.get_or_insert(problem);
            }
        }
    }
    out
}

fn cached_lookup(gh: &Path, home: &Path, l: &Lookup) -> Result<Option<PullRequest>, String> {
    let key = (l.worktree.clone(), l.branch.clone());
    if let Some((at, result)) = cache().lock().unwrap_or_else(|p| p.into_inner()).get(&key)
        && at.elapsed() < CACHE_FOR
    {
        return result.clone();
    }
    let result = lookup(gh, home, l);
    cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(key, (Instant::now(), result.clone()));
    result
}

fn lookup(gh: &Path, home: &Path, l: &Lookup) -> Result<Option<PullRequest>, String> {
    let output = run_gh(
        gh,
        home,
        &l.worktree,
        &[
            "pr",
            "list",
            "--head",
            &l.branch,
            "--state",
            "all",
            "--limit",
            "1",
            "--json",
            "number,state,isDraft,url,title",
        ],
    )?;
    parse(&output, &l.repo_id, &l.branch)
}

fn parse(output: &[u8], repo_id: &str, branch: &str) -> Result<Option<PullRequest>, String> {
    let items: Vec<serde_json::Value> = serde_json::from_slice(output)
        .map_err(|_| "gh printed something other than a pull request list.".to_owned())?;
    let Some(item) = items.first() else {
        return Ok(None);
    };
    let field = |name: &str| item.get(name).and_then(|v| v.as_str()).unwrap_or_default();
    let draft = item.get("isDraft").and_then(|v| v.as_bool()) == Some(true);
    let state = match (field("state"), draft) {
        ("OPEN", true) => "draft",
        ("OPEN", false) => "open",
        ("MERGED", _) => "merged",
        ("CLOSED", _) => "closed",
        _ => return Ok(None),
    };
    let Some(number) = item.get("number").and_then(|v| v.as_u64()) else {
        return Ok(None);
    };
    Ok(Some(PullRequest {
        repo_id: repo_id.to_owned(),
        branch: branch.to_owned(),
        number,
        state: state.to_owned(),
        url: field("url").to_owned(),
        title: field("title").chars().take(200).collect(),
    }))
}

fn run_gh(gh: &Path, home: &Path, cwd: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut child = Command::new(gh)
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .env("HOME", home)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run gh: {e}"))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() > GH_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("gh did not answer in time.".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(format!("gh failed: {e}")),
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("gh failed: {e}"))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let first = stderr.lines().map(str::trim).find(|l| !l.is_empty());
    Err(match first {
        Some(line) if line.contains("auth login") || line.contains("not logged") => {
            "gh is not signed in: run `gh auth login` as the service user.".into()
        }
        Some(line) => format!("gh: {}", line.chars().take(200).collect::<String>()),
        None => "gh failed.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn reads_the_pull_request_state() {
        let pr = |json: &str| parse(json.as_bytes(), "app", "feat/x").unwrap();
        assert_eq!(pr("[]"), None);
        let open =
            pr(r#"[{"number":7,"state":"OPEN","isDraft":false,"url":"u","title":"T"}]"#).unwrap();
        assert_eq!((open.number, open.state.as_str()), (7, "open"));
        let draft = pr(r#"[{"number":7,"state":"OPEN","isDraft":true,"url":"u","title":"T"}]"#);
        assert_eq!(draft.unwrap().state, "draft");
        let merged = pr(r#"[{"number":7,"state":"MERGED","isDraft":false,"url":"u","title":"T"}]"#);
        assert_eq!(merged.unwrap().state, "merged");
        assert!(parse(b"oops", "app", "b").is_err());
    }
}
