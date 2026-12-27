//! `atreon scripts` as an agent uses it: from inside a room worktree, while
//! the server holds the instance lock.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

use atreon_instance::{Config, InstanceLock, ManagedRoot};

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
    Command::new(env!("CARGO_BIN_EXE_atreon"))
        .env("ATREON_CONFIG", config)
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
fn agent_records_scripts_from_its_worktree_once_a_day() {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let config = tmp.path().join("config.toml");
    let root = tmp.path().join("root");
    let here = tmp.path();
    let cli = |cwd: &Path, args: &[&str]| run_in(&config, cwd, args);
    ok(cli(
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
    for name in ["backend", "frontend", "other"] {
        let origin = tmp.path().join("origins").join(name);
        fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "-q", "-b", "main"]);
        fs::write(origin.join("package.json"), "{}\n").unwrap();
        git(&origin, &["add", "."]);
        git(&origin, &["commit", "-q", "-m", "init"]);
        ok(cli(
            here,
            &["repo", "clone", "--url", origin.to_str().unwrap()],
        ));
    }
    ok(cli(
        here,
        &[
            "room", "create", "--title", "Auth", "--repo", "backend", "--repo", "frontend",
        ],
    ));
    ok(cli(
        here,
        &[
            "room",
            "create",
            "--title",
            "Idea",
            "--pre-room",
            "--repo",
            "backend",
        ],
    ));
    let loaded = Config::load(&config).unwrap();
    let _lock = InstanceLock::acquire(&ManagedRoot::open(&loaded).unwrap()).unwrap();

    let backend = root.join("rooms/auth/backend");
    let idea = root.join("rooms/pre-idea/backend");
    let status = ok(cli(&backend, &["scripts", "status"]));
    assert!(
        status.contains("Scripts review due for: backend."),
        "{status}"
    );
    assert!(status.contains(" scripts save --script"), "{status}");
    assert!(!status.contains("scripts status"), "{status}");
    let show = ok(cli(&backend, &["scripts", "show"]));
    assert_eq!(
        show,
        "backend: not reviewed yet\nfrontend: not reviewed yet\n"
    );
    assert!(
        !root.join("data/scripts").exists(),
        "reading creates nothing"
    );

    let save = |cwd: &Path, extra: &[&str]| {
        let mut args = vec!["scripts", "save"];
        args.extend_from_slice(extra);
        cli(cwd, &args)
    };
    let run = ["--script", "pnpm run dev", "nextjs", "Start dev server"];
    fails(save(here, &run), "not inside a room worktree");
    fails(save(&idea, &run), "pre-room");
    fails(save(&backend, &[]), "--script");
    fails(save(&backend, &["--script", "make", "make"]), "3 values");
    fails(
        save(&backend, &[&run[..], &["--none"]].concat()),
        "cannot be used with",
    );
    fails(
        save(&backend, &[&["--repo", "other"][..], &run].concat()),
        "not a repository of room 1",
    );
    fails(
        save(&backend, &["--script", "a && b", "node", "Run"]),
        "may not contain &",
    );

    let saved = ok(save(
        &backend,
        &[&run[..], &["--script", "pnpm test", "node", "Run tests"]].concat(),
    ));
    assert_eq!(saved, "Saved 2 scripts of backend.\n");
    fails(save(&backend, &run), "already updated today; do not retry");
    let saved = ok(save(&backend, &["--repo", "frontend", "--none"]));
    assert_eq!(saved, "Saved 0 scripts of frontend.\n");

    let status = ok(cli(&backend, &["scripts", "status"]));
    assert_eq!(status, "No scripts review is due.\n");
    let status = ok(cli(&idea, &["scripts", "status"]));
    assert_eq!(status, "Pre-rooms record no scripts.\n");
    let show = ok(cli(&backend, &["scripts", "show"]));
    assert!(
        show.contains("  pnpm run dev  [nextjs]  Start dev server\n"),
        "{show}"
    );
    assert!(show.contains("  pnpm test  [node]  Run tests\n"), "{show}");
    assert!(show.contains("  no scripts\n"), "{show}");
}
