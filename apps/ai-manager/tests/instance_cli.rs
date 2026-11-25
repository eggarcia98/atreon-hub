//! End-to-end tests for `ai-manager instance init` and `instance check`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ai-manager"))
}

fn private_tempdir() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

fn init(config: &Path, name: &str, root: &Path, port: u16, exclude: &[PathBuf]) -> Output {
    let mut cmd = bin();
    cmd.args(["instance", "init", "--config"])
        .arg(config)
        .args(["--name", name, "--root"])
        .arg(root)
        .args(["--port", &port.to_string()]);
    for path in exclude {
        cmd.arg("--exclude").arg(path);
    }
    cmd.output().unwrap()
}

fn check(config: &Path) -> Output {
    bin()
        .args(["instance", "check", "--config"])
        .arg(config)
        .output()
        .unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_ok(output: &Output) {
    assert!(output.status.success(), "stderr: {}", stderr(output));
}

#[test]
fn init_then_check() {
    let tmp = private_tempdir();
    let config = tmp.path().join("dev/config.toml");
    let root = tmp.path().join("dev-root");
    let out = init(&config, "dev", &root, 7401, &[]);
    assert_ok(&out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let token_line = fs::read_to_string(&config)
        .unwrap()
        .lines()
        .find(|l| l.starts_with("token"))
        .unwrap()
        .to_owned();
    let token = token_line.split('"').nth(1).unwrap();
    assert!(!stdout.contains(token), "token must not be printed");
    assert!(root.join("data/manager.db").is_file());

    let out = check(&config);
    assert_ok(&out);
    assert!(String::from_utf8_lossy(&out.stdout).contains("is valid"));
}

#[test]
fn init_refuses_existing_config() {
    let tmp = private_tempdir();
    let config = tmp.path().join("config.toml");
    assert_ok(&init(&config, "dev", &tmp.path().join("a"), 7401, &[]));
    let before = fs::read(&config).unwrap();
    let out = init(&config, "dev", &tmp.path().join("b"), 7401, &[]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("already exists"), "{}", stderr(&out));
    assert_eq!(
        fs::read(&config).unwrap(),
        before,
        "config must be unchanged"
    );
    assert!(!tmp.path().join("b").exists());
}

#[test]
fn init_refuses_overlapping_root() {
    let tmp = private_tempdir();
    let prod_root = tmp.path().join("prod");
    assert_ok(&init(
        &tmp.path().join("prod.toml"),
        "prod",
        &prod_root,
        7400,
        &[],
    ));
    let out = init(
        &tmp.path().join("dev.toml"),
        "dev",
        &prod_root.join("nested-dev"),
        7401,
        std::slice::from_ref(&prod_root),
    );
    assert!(!out.status.success());
    assert!(stderr(&out).contains("overlaps"), "{}", stderr(&out));
    assert!(!prod_root.join("nested-dev").exists());
    assert!(
        !tmp.path().join("dev.toml").exists(),
        "a rejected root must not leave a config file behind"
    );
}

#[test]
fn check_detects_instance_id_mismatch() {
    let tmp = private_tempdir();
    let dev_cfg = tmp.path().join("dev.toml");
    let prod_cfg = tmp.path().join("prod.toml");
    assert_ok(&init(&dev_cfg, "dev", &tmp.path().join("dev"), 7401, &[]));
    assert_ok(&init(
        &prod_cfg,
        "prod",
        &tmp.path().join("prod"),
        7400,
        &[],
    ));

    // Point the dev config at the prod managed root (and its database).
    let dev_text = fs::read_to_string(&dev_cfg).unwrap();
    let swapped = dev_text.replace(
        &tmp.path().join("dev").display().to_string(),
        &tmp.path().join("prod").display().to_string(),
    );
    fs::write(&dev_cfg, swapped).unwrap();

    let out = check(&dev_cfg);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("belongs to instance prod"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn check_rejects_world_readable_config() {
    let tmp = private_tempdir();
    let config = tmp.path().join("config.toml");
    assert_ok(&init(&config, "dev", &tmp.path().join("dev"), 7401, &[]));
    fs::set_permissions(&config, fs::Permissions::from_mode(0o644)).unwrap();
    let out = check(&config);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("group or others"), "{}", stderr(&out));
}

#[test]
fn two_instances_run_checks_side_by_side() {
    let tmp = private_tempdir();
    let dev_root = tmp.path().join("dev");
    let prod_root = tmp.path().join("prod");
    let dev_cfg = tmp.path().join("dev.toml");
    let prod_cfg = tmp.path().join("prod.toml");
    assert_ok(&init(
        &dev_cfg,
        "dev",
        &dev_root,
        7401,
        std::slice::from_ref(&prod_root),
    ));
    assert_ok(&init(
        &prod_cfg,
        "prod",
        &prod_root,
        7400,
        std::slice::from_ref(&dev_root),
    ));
    assert_ok(&check(&dev_cfg));
    assert_ok(&check(&prod_cfg));
    assert_ne!(
        fs::read(dev_root.join("data/manager.db")).unwrap(),
        fs::read(prod_root.join("data/manager.db")).unwrap()
    );
}
