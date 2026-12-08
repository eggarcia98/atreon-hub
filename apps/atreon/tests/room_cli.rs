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
    assert!(root.join("rooms/fix-login/.atreon/handoff.json").is_file());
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
