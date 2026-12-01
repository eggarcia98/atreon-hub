//! `atreon backup` and `atreon instance active-runs`, as an upgrade uses them.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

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
fn backup_copies_database_and_config_into_a_new_directory() {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let config = tmp.path().join("prod.toml");
    let root = tmp.path().join("root");
    ok(run(
        &config,
        &[
            "instance",
            "init",
            "--name",
            "prod",
            "--port",
            "7400",
            "--root",
            root.to_str().unwrap(),
        ],
    ));

    assert_eq!(ok(run(&config, &["instance", "active-runs"])).trim(), "0");
    ok(run(&config, &["instance", "active-runs", "--require-none"]));

    let dest = tmp.path().join("backups/first");
    let out = ok(run(&config, &["backup", "--dest", dest.to_str().unwrap()]));
    assert!(out.contains("Backed up instance prod"), "{out}");
    for name in ["manager.db", "config.toml"] {
        let mode = fs::metadata(dest.join(name)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{name}");
    }
    assert_eq!(
        fs::read(dest.join("config.toml")).unwrap(),
        fs::read(&config).unwrap()
    );
    let dir_mode = fs::metadata(&dest).unwrap().permissions().mode() & 0o777;
    assert_eq!(dir_mode, 0o700);

    // An existing backup directory is never reused.
    let again = run(&config, &["backup", "--dest", dest.to_str().unwrap()]);
    assert!(!again.status.success());
}
