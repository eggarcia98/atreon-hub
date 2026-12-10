//! `atreon proposal` as an agent in a pre-room uses it, while the server
//! holds the instance lock.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};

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

fn run_in(config: &Path, cwd: &Path, args: &[&str], stdin: &str) -> Output {
    use std::io::Write as _;
    let mut child = Command::new(env!("CARGO_BIN_EXE_atreon"))
        .env("ATREON_CONFIG", config)
        .env("ATREON_TOOL", "claude-code")
        .current_dir(cwd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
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
fn agent_builds_a_proposal_in_a_pre_room() {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let config = tmp.path().join("config.toml");
    let root = tmp.path().join("root");
    let here = tmp.path();
    let cli = |cwd: &Path, args: &[&str]| run_in(&config, cwd, args, "");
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
    ok(cli(
        here,
        &["room", "create", "--title", "Auth", "--repo", "backend"],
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
            "--repo",
            "frontend",
        ],
    ));

    let loaded = Config::load(&config).unwrap();
    let _lock = InstanceLock::acquire(&ManagedRoot::open(&loaded).unwrap()).unwrap();

    let auth = root.join("rooms/auth/backend");
    let idea = root.join("rooms/pre-idea/frontend");
    let finding = ok(cli(
        &auth,
        &[
            "finding",
            "add",
            "--type",
            "security",
            "--severity",
            "high",
            "--title",
            "Token logged",
            "--body",
            "b",
        ],
    ));
    let finding = finding.trim();

    // Only in pre-rooms; and a pre-room keeps no plan.
    fails(cli(&auth, &["proposal", "show"]), "not a pre-room");
    fails(
        cli(&idea, &["plan", "overview", "--summary", "x"]),
        "keeps no plan",
    );
    ok(cli(&idea, &["plan", "show"]));

    assert!(ok(cli(&idea, &["proposal", "show"])).contains("empty"));
    ok(run_in(
        &config,
        &idea,
        &[
            "proposal",
            "feedback",
            "--verdict",
            "worth",
            "--summary",
            "-",
        ],
        "Worth doing.\n\nRisk: the token is logged.",
    ));
    ok(cli(
        &idea,
        &[
            "proposal",
            "room",
            "--title",
            "Login hardening",
            "--kind",
            "bug",
            "--branch",
            "fix/login-hardening",
            "--repo",
            "backend=origin/main",
            "--repo",
            "frontend",
            "--finding",
            finding,
            "--notes",
            "Fix the token log first.",
        ],
    ));
    ok(cli(
        &idea,
        &["proposal", "room", "--title", "Docs", "--repo", "frontend"],
    ));

    // References are checked now, not in the operator's form.
    fails(
        cli(
            &idea,
            &["proposal", "room", "--title", "X", "--repo", "mobile"],
        ),
        "not in this instance's catalog",
    );
    fails(
        cli(
            &idea,
            &[
                "proposal",
                "room",
                "--title",
                "X",
                "--repo",
                "backend",
                "--finding",
                "00000000-0000-4000-8000-000000000009",
            ],
        ),
        "not a finding of any room",
    );
    fails(
        cli(
            &idea,
            &[
                "proposal",
                "room",
                "--title",
                "X",
                "--repo",
                "backend",
                "--branch",
                "bad branch",
            ],
        ),
        "invalid branch",
    );

    let shown = ok(cli(&idea, &["proposal", "show"]));
    assert!(shown.contains("Verdict: worth"), "{shown}");
    assert!(shown.contains("Room: Login hardening (bug)"), "{shown}");
    assert!(shown.contains(&format!("finding: {finding}")), "{shown}");
    assert!(
        shown.contains("repo: frontend from default branch"),
        "{shown}"
    );

    let json = ok(cli(&idea, &["proposal", "show", "--json"]));
    let doc: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(doc["updated_by"], "agent:claude-code");
    assert_eq!(doc["rooms"].as_array().unwrap().len(), 2);
    assert_eq!(
        doc["rooms"][0]["repositories"][0]["base_ref"],
        "origin/main"
    );
    let file = root.join("rooms/pre-idea/.atreon/proposal.json");
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );

    ok(cli(&idea, &["proposal", "drop-room", "--title", "docs"]));
    let json = ok(cli(&idea, &["proposal", "show", "--json"]));
    assert!(!json.contains("\"Docs\""), "{json}");
    ok(cli(&idea, &["proposal", "clear"]));
    assert!(ok(cli(&idea, &["proposal", "show"])).contains("empty"));

    // A hand-broken file is reported and never replaced.
    fs::write(&file, "{oops").unwrap();
    fails(
        cli(&idea, &["proposal", "feedback", "--verdict", "unsure"]),
        "proposal.json is invalid",
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "{oops");
}
