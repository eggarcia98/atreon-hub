//! `ai-manager finding` as an agent uses it: from inside a task worktree,
//! while the server holds the instance lock.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

use aim_instance::{Config, InstanceLock, ManagedRoot};

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

fn run_in(config: &Path, cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ai-manager"))
        .env("AI_MANAGER_CONFIG", config)
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap()
}

fn text(out: &Output) -> String {
    format!(
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn ok(out: Output) -> String {
    assert!(out.status.success(), "{}", text(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn fails(out: Output, expected: &str) {
    assert!(!out.status.success(), "{}", text(&out));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains(expected), "{expected:?} not in {stderr}");
}

#[test]
fn agent_records_a_finding_from_its_worktree() {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let config = tmp.path().join("config.toml");
    let root = tmp.path().join("root");
    let origin = tmp.path().join("backend");
    fs::create_dir(&origin).unwrap();
    git(&origin, &["init", "-q", "-b", "main"]);
    fs::create_dir(origin.join("src")).unwrap();
    fs::write(origin.join("src/auth.rs"), "fn main() {}\n").unwrap();
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "-q", "-m", "init"]);

    let here = tmp.path();
    ok(run_in(
        &config,
        here,
        &[
            "instance",
            "init",
            "--name",
            "dev",
            "--port",
            "7401",
            "--root",
            root.to_str().unwrap(),
        ],
    ));
    ok(run_in(
        &config,
        here,
        &["repo", "clone", "--url", origin.to_str().unwrap()],
    ));
    ok(run_in(
        &config,
        here,
        &[
            "task",
            "create",
            "--title",
            "Auth",
            "--repo",
            "backend=origin/main",
        ],
    ));

    // Hold the instance lock, as a running server does.
    let loaded = Config::load(&config).unwrap();
    let _lock = InstanceLock::acquire(&ManagedRoot::open(&loaded).unwrap()).unwrap();

    let src = root.join("tasks/task-1/backend/src");
    let add = |cwd: &Path, extra: &[&str]| {
        let mut args = vec![
            "finding",
            "add",
            "--type",
            "security",
            "--severity",
            "critical",
            "--title",
            "Token logged",
            "--body",
            "The refresh token is written to the log.",
        ];
        args.extend_from_slice(extra);
        run_in(&config, cwd, &args)
    };

    let id = ok(add(&src, &["--location", "src/auth.rs:1"]));
    let id = id.trim();
    assert_eq!(id.len(), 36, "{id}");
    let file = root.join(format!("tasks/task-1/.ai-manager/findings/{id}.md"));
    let doc = fs::read_to_string(&file).unwrap();
    assert!(doc.contains("origin: agent\n"), "{doc}");
    assert!(doc.contains("repository: backend\n"), "{doc}");
    assert!(doc.contains("## Location\n\nsrc/auth.rs:1\n"), "{doc}");
    let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);

    let list = ok(run_in(&config, &src, &["finding", "list"]));
    assert!(list.contains(id), "{list}");
    assert!(list.contains("critical"), "{list}");
    let by_task = ok(run_in(&config, here, &["finding", "list", "--task", "1"]));
    assert_eq!(by_task, list);

    fails(add(here, &[]), "not inside a task worktree");
    fails(
        add(&root.join("tasks/task-1"), &[]),
        "not inside a task worktree",
    );
    fails(add(&src, &["--repo", "frontend"]), "not part of task 1");
    fails(add(&src, &["--location", "/etc/passwd"]), "relative");
    fails(
        run_in(
            &config,
            &src,
            &[
                "finding",
                "add",
                "--type",
                "nit",
                "--severity",
                "low",
                "--title",
                "t",
                "--body",
                "b",
            ],
        ),
        "unknown type",
    );
}
