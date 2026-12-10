//! `atreon finding` as an agent uses it: from inside a room worktree,
//! while the server holds the instance lock.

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
            "room",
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

    let src = root.join("rooms/auth/backend/src");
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
    let file = root.join(format!("rooms/auth/.atreon/findings/{id}.md"));
    let doc = fs::read_to_string(&file).unwrap();
    assert!(doc.contains("origin: agent\n"), "{doc}");
    assert!(doc.contains("repository: backend\n"), "{doc}");
    assert!(doc.contains("## Location\n\nsrc/auth.rs:1\n"), "{doc}");
    let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);

    let list = ok(run_in(&config, &src, &["finding", "list"]));
    assert!(list.contains(id), "{list}");
    assert!(list.contains("critical"), "{list}");
    let by_room = ok(run_in(&config, here, &["finding", "list", "--room", "1"]));
    assert_eq!(by_room, list);

    fails(add(here, &[]), "not inside a room worktree");
    fails(
        add(&root.join("rooms/auth"), &[]),
        "not inside a room worktree",
    );
    fails(add(&src, &["--repo", "frontend"]), "not part of room 1");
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

#[test]
fn all_rooms_lists_findings_filtered_by_repository() {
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
    for name in ["backend", "frontend"] {
        let origin = tmp.path().join("origins").join(name);
        fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "-q", "-b", "main"]);
        fs::write(origin.join("README.md"), "x\n").unwrap();
        git(&origin, &["add", "."]);
        git(&origin, &["commit", "-q", "-m", "init"]);
        ok(cli(
            here,
            &["repo", "clone", "--url", origin.to_str().unwrap()],
        ));
    }
    let room = |args: &[&str]| {
        let mut all = vec!["room", "create"];
        all.extend_from_slice(args);
        ok(cli(here, &all));
    };
    room(&["--title", "Auth", "--repo", "backend", "--repo", "frontend"]);
    room(&["--title", "Speed", "--repo", "frontend"]);
    room(&["--title", "Idea", "--pre-room", "--repo", "backend"]);

    let loaded = Config::load(&config).unwrap();
    let _lock = InstanceLock::acquire(&ManagedRoot::open(&loaded).unwrap()).unwrap();

    let add = |cwd: &Path, title: &str, repo: &str| {
        cli(
            cwd,
            &[
                "finding",
                "add",
                "--type",
                "bug",
                "--severity",
                "high",
                "--title",
                title,
                "--body",
                "Details of the finding.",
                "--repo",
                repo,
            ],
        )
    };
    let auth = root.join("rooms/auth/backend");
    let speed = root.join("rooms/speed/frontend");
    let idea = root.join("rooms/pre-idea/backend");
    ok(add(&auth, "Token logged", "backend"));
    ok(add(&auth, "Form not validated", "frontend"));
    let slow = ok(add(&speed, "Slow list", "frontend"));
    let resolved = ok(add(&speed, "Old frontend bug", "frontend"));
    let file = root.join(format!(
        "rooms/speed/.atreon/findings/{}.md",
        resolved.trim()
    ));
    let doc = fs::read_to_string(&file).unwrap();
    fs::write(&file, doc.replace("status: open\n", "status: resolved\n")).unwrap();

    // A pre-room records no findings: a discard would delete them.
    fails(add(&idea, "Lost", "backend"), "pre-room");

    // From the pre-room: its repository (backend) by default.
    let list = ok(cli(&idea, &["finding", "list", "--all-rooms"]));
    assert!(list.contains("room 1 (auth)"), "{list}");
    assert!(list.contains("Token logged"), "{list}");
    assert!(!list.contains("Form not validated"), "{list}");
    assert!(!list.contains("Slow list"), "{list}");

    // `--repo` replaces the filter, across rooms; resolved ones are hidden.
    let list = ok(cli(
        &idea,
        &["finding", "list", "--all-rooms", "--repo", "frontend"],
    ));
    assert!(list.contains("Form not validated"), "{list}");
    assert!(
        list.contains(&format!("room 2 (speed)  {}", slow.trim())),
        "{list}"
    );
    assert!(!list.contains("Token logged"), "{list}");
    assert!(!list.contains("Old frontend bug"), "{list}");

    let list = ok(cli(
        &idea,
        &[
            "finding",
            "list",
            "--all-rooms",
            "--repo",
            "frontend",
            "--status",
            "resolved",
        ],
    ));
    assert!(list.contains("Old frontend bug"), "{list}");
    assert!(!list.contains("Slow list"), "{list}");

    // Outside any room: every repository; `--long` adds the details.
    let list = ok(cli(here, &["finding", "list", "--all-rooms", "--long"]));
    for title in ["Token logged", "Form not validated", "Slow list"] {
        assert!(list.contains(title), "{list}");
    }
    assert!(list.contains("    Details of the finding."), "{list}");

    let none = ok(cli(
        &idea,
        &["finding", "list", "--all-rooms", "--status", "dismissed"],
    ));
    assert!(none.contains("No matching findings"), "{none}");
    fails(
        cli(here, &["finding", "list", "--all-rooms", "--room", "1"]),
        "cannot be used with",
    );
}
