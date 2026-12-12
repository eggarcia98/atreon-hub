//! Embeds the source commit in the binary as `ATREON_COMMIT` (40 hex
//! characters, or empty when unknown), `ATREON_DIRTY` (`1` when the
//! checkout had changes) and `ATREON_VERSION_TEXT` for `--version`, such
//! as `0.1.0 (3f2a…c9e1)` or `0.1.0 (3f2a…c9e1, modified)`.
//!
//! An update build exports a commit without `.git` and sets
//! `ATREON_BUILD_COMMIT`, which is then authoritative. Otherwise the commit
//! comes from the Git checkout being built (best effort).

use std::path::PathBuf;
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn is_commit(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn main() {
    println!("cargo:rerun-if-env-changed=ATREON_BUILD_COMMIT");
    if let Ok(commit) = std::env::var("ATREON_BUILD_COMMIT") {
        if !is_commit(&commit) {
            panic!("ATREON_BUILD_COMMIT must be a full lowercase commit ID, got {commit:?}");
        }
        emit(Some(&commit), false);
        return;
    }

    // Rebuild when HEAD moves; the dirty flag is refreshed only then.
    for path in ["HEAD", "index"] {
        if let Some(p) = git(&["rev-parse", "--git-path", path]) {
            println!("cargo:rerun-if-changed={}", PathBuf::from(p).display());
        }
    }
    if let Some(reference) = git(&["symbolic-ref", "-q", "HEAD"])
        && let Some(p) = git(&["rev-parse", "--git-path", &reference])
    {
        println!("cargo:rerun-if-changed={}", PathBuf::from(p).display());
    }

    let commit = git(&["rev-parse", "HEAD"]).filter(|c| is_commit(c));
    let dirty = commit.is_some()
        && git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
    emit(commit.as_deref(), dirty);
}

fn emit(commit: Option<&str>, dirty: bool) {
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let text = match commit {
        Some(c) if dirty => format!("{version} ({c}, modified)"),
        Some(c) => format!("{version} ({c})"),
        None => format!("{version} (commit unknown)"),
    };
    println!(
        "cargo:rustc-env=ATREON_COMMIT={}",
        commit.unwrap_or_default()
    );
    println!("cargo:rustc-env=ATREON_DIRTY={}", if dirty { 1 } else { 0 });
    println!("cargo:rustc-env=ATREON_VERSION_TEXT={text}");
}
