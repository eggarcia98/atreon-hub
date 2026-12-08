//! End-to-end CLI flow for repositories and rooms.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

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

fn run(config: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_atreon"))
        .env("ATREON_CONFIG", config)
        .args(args)
        .output()
        .unwrap()
}

fn ok(out: Output) -> String {
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn clone_create_close_release_flow() {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let config = tmp.path().join("config.toml");
    let root = tmp.path().join("root");

    let origin = tmp.path().join("origin-frontend");
    fs::create_dir(&origin).unwrap();
    git(&origin, &["init", "-q", "-b", "main"]);
    fs::write(origin.join(".gitignore"), "node_modules/\n").unwrap();
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "-q", "-m", "init"]);

    ok(run(
        &config,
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
    ok(run(
        &config,
        &[
            "repo",
            "clone",
            "--id",
            "frontend",
            "--url",
            origin.to_str().unwrap(),
            "--frontend",
        ],
    ));
    assert!(ok(run(&config, &["repo", "list"])).contains("frontend [frontend]  ready"));
    // Without --id, the ID is the repository name from the URL.
    let out = ok(run(
        &config,
        &["repo", "clone", "--url", origin.to_str().unwrap()],
    ));
    assert!(out.starts_with("Cloned origin-frontend "), "{out}");

    let out = ok(run(
        &config,
        &[
            "room",
            "create",
            "--title",
            "Fix login",
            "--repo",
            "frontend",
        ],
    ));
    assert!(out.contains("Room 1: Fix login"), "{out}");
    assert!(
        out.contains("base origin/main"),
        "the default branch is used: {out}"
    );
    assert!(out.contains("state:   ready"), "{out}");
    let wt = root.join("rooms/fix-login/frontend");
    assert!(wt.join(".git").is_file());

    // The plan, as an agent keeps it from inside the worktree.
    let plan_cmd = |args: &[&str], stdin: Option<&str>| {
        use std::io::Write as _;
        let mut child = Command::new(env!("CARGO_BIN_EXE_atreon"))
            .env("ATREON_CONFIG", &config)
            .env("ATREON_TOOL", "claude")
            .current_dir(&wt)
            .arg("plan")
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.unwrap_or("").as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    assert!(ok(plan_cmd(&["show"], None)).contains("The plan is empty."));
    ok(plan_cmd(
        &[
            "overview",
            "--summary",
            "-",
            "--budget",
            "4",
            "--in",
            "Login form",
        ],
        Some("Fix the **login**.\n"),
    ));
    ok(plan_cmd(
        &["add", "S1", "--title", "Login", "--estimate", "0"],
        None,
    ));
    ok(plan_cmd(
        &[
            "add",
            "S1.1",
            "--parent",
            "S1",
            "--title",
            "Validate input",
            "--estimate",
            "1.5",
            "--file",
            "frontend:src/login.ts",
            "--check",
            "Empty email rejected",
        ],
        None,
    ));
    ok(plan_cmd(
        &["check", "S1.1", "1", "--note", "unit test"],
        None,
    ));
    ok(plan_cmd(
        &["set", "S1.1", "--status", "done", "--note", "Merged"],
        None,
    ));
    assert_eq!(
        ok(plan_cmd(&["question", "Keep the old form?"], None))
            .lines()
            .next(),
        Some("Q1")
    );
    ok(plan_cmd(
        &[
            "log", "--kind", "decision", "--title", "Use zod", "--item", "S1.1",
        ],
        None,
    ));
    ok(plan_cmd(
        &["next", "--step", "Ship it", "--step", "- ask QA"],
        None,
    ));
    assert!(
        !plan_cmd(&["next"], None).status.success(),
        "a step or --clear is needed"
    );
    let bad = plan_cmd(&["set", "nope", "--status", "done"], None);
    assert!(!bad.status.success());
    let shown = ok(plan_cmd(&["show"], None));
    assert!(
        shown.contains("Progress: 1 of 1 items done, 1.5 h of 1.5 h estimated, budget 4 h"),
        "{shown}"
    );
    assert!(shown.contains("[x] S1.1 Validate input (1.5 h)"), "{shown}");
    assert!(
        shown.contains("agent:claude [progress] (S1.1) todo → done"),
        "{shown}"
    );
    assert!(shown.contains("Q1: Keep the old form?"), "{shown}");
    assert!(
        shown.contains("## Next steps\n1. Ship it\n2. - ask QA\n"),
        "{shown}"
    );
    let file = root.join("rooms/fix-login/.atreon/plan.json");
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // Release is refused while the room is ready.
    assert!(
        !run(&config, &["room", "release", "--id", "1"])
            .status
            .success()
    );
    ok(run(&config, &["room", "close", "--id", "1"]));

    fs::create_dir(wt.join("node_modules")).unwrap();
    fs::write(wt.join("node_modules/x.js"), "x").unwrap();
    let plan = ok(run(&config, &["room", "release", "--id", "1"]));
    assert!(plan.contains("node_modules/"), "{plan}");
    assert!(plan.contains("--confirm"), "{plan}");
    assert!(wt.exists(), "a plan never removes anything");

    fs::write(wt.join("draft.txt"), "unsaved").unwrap();
    let blocked = run(&config, &["room", "release", "--id", "1", "--confirm"]);
    assert!(!blocked.status.success());
    assert!(String::from_utf8_lossy(&blocked.stdout).contains("BLOCKED"));
    assert!(wt.join("draft.txt").exists());
    fs::remove_file(wt.join("draft.txt")).unwrap();

    let done = ok(run(&config, &["room", "release", "--id", "1", "--confirm"]));
    assert!(done.contains("released"), "{done}");
    assert!(!wt.exists());
    assert!(root.join("rooms/fix-login/.atreon/findings").is_dir());
    assert!(ok(run(&config, &["room", "list"])).contains("released"));
}

#[test]
fn missing_config_is_reported() {
    let out = Command::new(env!("CARGO_BIN_EXE_atreon"))
        .env_remove("ATREON_CONFIG")
        .args(["room", "list"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--config"));
}
