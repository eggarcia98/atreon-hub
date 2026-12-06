//! Managed-root validation and layout.

use std::fs;
use std::path::{Path, PathBuf};

use crate::fsutil::{
    create_private_dir_all, lstat, reject_symlink_components, require_normalized_absolute,
    require_private,
};
use crate::{Config, InstanceError};

/// Subdirectories every managed root contains.
const LAYOUT: [&str; 3] = ["data", "repositories", "rooms"];

/// A managed root that passed every isolation check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedRoot {
    path: PathBuf,
}

impl ManagedRoot {
    /// Validates the managed root of an existing instance.
    ///
    /// The root and its `data/`, `repositories/` and `rooms/` subdirectories
    /// must exist, be real directories owned by the current user, and be
    /// private (no group or other permissions).
    pub fn open(config: &Config) -> Result<Self, InstanceError> {
        let path = check_location(config)?;
        let meta = lstat(&path)?.ok_or_else(|| InstanceError::MissingLayout(path.clone()))?;
        require_private_dir(&path, &meta)?;
        for name in LAYOUT {
            let sub = path.join(name);
            let meta = lstat(&sub)?.ok_or_else(|| InstanceError::MissingLayout(sub.clone()))?;
            require_private_dir(&sub, &meta)?;
        }
        Ok(Self { path })
    }

    /// Creates the managed root layout for a new instance.
    ///
    /// The root may be absent or an existing empty private directory. Any
    /// other pre-existing content is refused rather than adopted.
    pub fn create(config: &Config) -> Result<Self, InstanceError> {
        let (path, exists) = Self::check_creatable(config)?;
        if !exists {
            create_private_dir_all(&path)?;
        }
        for name in LAYOUT {
            create_private_dir_all(&path.join(name))?;
        }
        Self::open(config)
    }

    /// Runs every check `create` performs, without creating anything, so a
    /// caller can validate the root before writing other files.
    pub fn preflight_create(config: &Config) -> Result<(), InstanceError> {
        Self::check_creatable(config).map(|_| ())
    }

    /// Returns the validated root path and whether it already exists (as an
    /// empty private directory).
    fn check_creatable(config: &Config) -> Result<(PathBuf, bool), InstanceError> {
        let path = check_location(config)?;
        match lstat(&path)? {
            None => Ok((path, false)),
            Some(meta) => {
                require_private_dir(&path, &meta)?;
                let mut entries = fs::read_dir(&path).map_err(|e| InstanceError::io(&path, e))?;
                if entries.next().is_some() {
                    return Err(InstanceError::RootNotEmpty(path));
                }
                Ok((path, true))
            }
        }
    }

    /// Absolute path of the managed root.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `<root>/data`.
    pub fn data_dir(&self) -> PathBuf {
        self.path.join("data")
    }

    /// `<root>/data/manager.db`.
    pub fn database_path(&self) -> PathBuf {
        self.data_dir().join("manager.db")
    }

    /// `<root>/data/instance.lock`.
    pub fn lock_path(&self) -> PathBuf {
        self.data_dir().join("instance.lock")
    }

    /// `<root>/repositories`.
    pub fn repositories_dir(&self) -> PathBuf {
        self.path.join("repositories")
    }

    /// `<root>/rooms`.
    pub fn rooms_dir(&self) -> PathBuf {
        self.path.join("rooms")
    }
}

fn require_private_dir(path: &Path, meta: &fs::Metadata) -> Result<(), InstanceError> {
    if !meta.file_type().is_dir() {
        return Err(InstanceError::NotADirectory(path.to_owned()));
    }
    require_private(path, meta)
}

/// Location checks shared by `open` and `create`; does not require the root
/// to exist.
fn check_location(config: &Config) -> Result<PathBuf, InstanceError> {
    let root = require_normalized_absolute(&config.paths.managed_root)?;
    // Require at least two normal components (e.g. /srv/aim), so the root is
    // never `/` or a top-level system directory such as `/home`.
    if root.components().count() < 3 {
        return Err(InstanceError::RootTooShallow(root));
    }
    reject_symlink_components(&root)?;
    for excluded in &config.paths.exclude {
        let excluded = comparable(excluded)?;
        if root.starts_with(&excluded) || excluded.starts_with(&root) {
            return Err(InstanceError::OverlapsExcluded { root, excluded });
        }
    }
    reject_inside_git_work_tree(&root)?;
    Ok(root)
}

/// Path used for overlap comparison. Uses the canonical path when it can be
/// resolved; otherwise (for example another user's private directory) the
/// lexically normalized absolute path.
fn comparable(path: &Path) -> Result<PathBuf, InstanceError> {
    match fs::canonicalize(path) {
        Ok(p) => Ok(p),
        Err(_) => require_normalized_absolute(path),
    }
}

/// Refuses a root that is, or is inside, a Git working tree. This catches the
/// source checkout and any other repository without relying on configuration.
fn reject_inside_git_work_tree(root: &Path) -> Result<(), InstanceError> {
    for ancestor in root.ancestors() {
        let git_dir = ancestor.join(".git");
        if lstat(&git_dir)?.is_some() {
            return Err(InstanceError::InsideGitWorkTree {
                root: root.to_owned(),
                git_dir,
            });
        }
    }
    Ok(())
}
