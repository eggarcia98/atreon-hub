//! Isolation checks for instance configuration and managed roots, using
//! temporary directories only.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use atreon_core::InstanceName;
use atreon_instance::{Config, InstanceError, InstanceLock, ManagedRoot};
use tempfile::TempDir;

fn private_tempdir() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

fn config(root: PathBuf, exclude: Vec<PathBuf>) -> Config {
    Config::generate(InstanceName::new("dev").unwrap(), 7401, root, exclude).unwrap()
}

#[test]
fn create_then_open_root() {
    let tmp = private_tempdir();
    let cfg = config(tmp.path().join("dev"), vec![]);
    let root = ManagedRoot::create(&cfg).unwrap();
    for sub in ["data", "repositories", "tasks"] {
        let meta = fs::metadata(root.path().join(sub)).unwrap();
        assert!(meta.is_dir());
        assert_eq!(meta.permissions().mode() & 0o777, 0o700, "{sub}");
    }
    assert_eq!(ManagedRoot::open(&cfg).unwrap(), root);
}

#[test]
fn create_accepts_empty_existing_root_and_refuses_non_empty() {
    let tmp = private_tempdir();
    let root = tmp.path().join("dev");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    ManagedRoot::create(&config(root.clone(), vec![])).unwrap();

    let other = tmp.path().join("other");
    fs::create_dir(&other).unwrap();
    fs::set_permissions(&other, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(other.join("unexpected"), b"x").unwrap();
    assert!(matches!(
        ManagedRoot::create(&config(other, vec![])),
        Err(InstanceError::RootNotEmpty(_))
    ));
}

#[test]
fn open_requires_layout() {
    let tmp = private_tempdir();
    let cfg = config(tmp.path().join("dev"), vec![]);
    ManagedRoot::create(&cfg).unwrap();
    fs::remove_dir(tmp.path().join("dev/tasks")).unwrap();
    assert!(matches!(
        ManagedRoot::open(&cfg),
        Err(InstanceError::MissingLayout(_))
    ));
}

#[test]
fn rejects_equal_and_nested_excluded_roots() {
    let tmp = private_tempdir();
    let prod = tmp.path().join("prod");
    for (root, exclude) in [
        (prod.clone(), prod.clone()),                          // equal
        (prod.join("dev"), prod.clone()),                      // root inside excluded
        (tmp.path().join("all"), tmp.path().join("all/prod")), // excluded inside root
    ] {
        let err = ManagedRoot::create(&config(root.clone(), vec![exclude])).unwrap_err();
        assert!(
            matches!(err, InstanceError::OverlapsExcluded { .. }),
            "{root:?}: {err}"
        );
    }
}

#[test]
fn rejects_excluded_alias_through_symlink() {
    let tmp = private_tempdir();
    let real = tmp.path().join("real");
    fs::create_dir(&real).unwrap();
    let alias = tmp.path().join("alias");
    symlink(&real, &alias).unwrap();
    // The excluded path is given through a symlink; it must still match.
    let err = ManagedRoot::create(&config(real.join("dev"), vec![alias])).unwrap_err();
    assert!(
        matches!(err, InstanceError::OverlapsExcluded { .. }),
        "{err}"
    );
}

#[test]
fn rejects_symlink_component_in_root() {
    let tmp = private_tempdir();
    let real = tmp.path().join("real");
    fs::create_dir(&real).unwrap();
    let link = tmp.path().join("link");
    symlink(&real, &link).unwrap();
    let err = ManagedRoot::create(&config(link.join("dev"), vec![])).unwrap_err();
    assert!(matches!(err, InstanceError::SymlinkComponent(_)), "{err}");
}

#[test]
fn rejects_relative_dot_and_shallow_roots() {
    let tmp = private_tempdir();
    let dotted = PathBuf::from(format!("{}/x/../dev", tmp.path().display()));
    assert!(matches!(
        ManagedRoot::create(&config(dotted, vec![])),
        Err(InstanceError::NotNormalizedAbsolute(_))
    ));
    assert!(matches!(
        ManagedRoot::create(&config(PathBuf::from("/home"), vec![])),
        Err(InstanceError::RootTooShallow(_))
    ));
}

#[test]
fn rejects_root_inside_git_work_tree() {
    let tmp = private_tempdir();
    let checkout = tmp.path().join("source-checkout");
    fs::create_dir_all(checkout.join(".git")).unwrap();
    let err = ManagedRoot::create(&config(checkout.join("data/dev"), vec![])).unwrap_err();
    assert!(
        matches!(err, InstanceError::InsideGitWorkTree { .. }),
        "{err}"
    );
}

#[test]
fn rejects_root_with_open_permissions() {
    let tmp = private_tempdir();
    let cfg = config(tmp.path().join("dev"), vec![]);
    ManagedRoot::create(&cfg).unwrap();
    fs::set_permissions(tmp.path().join("dev"), fs::Permissions::from_mode(0o750)).unwrap();
    assert!(matches!(
        ManagedRoot::open(&cfg),
        Err(InstanceError::PermissionsTooOpen { .. })
    ));
}

#[test]
fn lock_is_exclusive_and_released_on_drop() {
    let tmp = private_tempdir();
    let root = ManagedRoot::create(&config(tmp.path().join("dev"), vec![])).unwrap();
    let first = InstanceLock::acquire(&root).unwrap();
    assert!(matches!(
        InstanceLock::acquire(&root),
        Err(InstanceError::AlreadyLocked(_))
    ));
    drop(first);
    InstanceLock::acquire(&root).unwrap();
}

#[test]
fn two_instances_side_by_side() {
    let tmp = private_tempdir();
    let dev_root = tmp.path().join("dev");
    let prod_root = tmp.path().join("prod");
    let dev = ManagedRoot::create(&config(dev_root.clone(), vec![prod_root.clone()])).unwrap();
    let prod = ManagedRoot::create(&config(prod_root, vec![dev_root])).unwrap();
    let _a = InstanceLock::acquire(&dev).unwrap();
    let _b = InstanceLock::acquire(&prod).unwrap();
    assert_ne!(dev.database_path(), prod.database_path());
}

#[test]
fn config_write_and_load() {
    let tmp = private_tempdir();
    let path = tmp.path().join("cfg/atreon/config.toml");
    let cfg = config(tmp.path().join("dev"), vec![]);
    cfg.write_new(&path).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(Config::load(&path).unwrap(), cfg);
    assert!(matches!(
        cfg.write_new(&path),
        Err(InstanceError::ConfigExists(_))
    ));
}

#[test]
fn config_load_rejects_readable_or_linked_file() {
    let tmp = private_tempdir();
    let path = tmp.path().join("config.toml");
    config(tmp.path().join("dev"), vec![])
        .write_new(&path)
        .unwrap();

    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(
        Config::load(&path),
        Err(InstanceError::PermissionsTooOpen { .. })
    ));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();

    let link = tmp.path().join("link.toml");
    symlink(&path, &link).unwrap();
    assert!(matches!(
        Config::load(&link),
        Err(InstanceError::SymlinkComponent(_))
    ));
}

#[test]
fn config_load_reports_invalid_content() {
    let tmp = private_tempdir();
    let path: &Path = &tmp.path().join("config.toml");
    let cfg = config(tmp.path().join("dev"), vec![]);
    cfg.write_new(path).unwrap();
    let text = fs::read_to_string(path).unwrap().replace("7401", "0");
    fs::write(path, text).unwrap();
    assert!(matches!(
        Config::load(path),
        Err(InstanceError::InvalidConfig { .. })
    ));
}
