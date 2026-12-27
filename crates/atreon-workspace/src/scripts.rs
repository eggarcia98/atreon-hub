//! Tells when the files that define a repository's scripts changed.

use std::path::Path;

use crate::{Git, GitError};

/// Manifests and task files, at any depth.
const SCRIPT_FILES: [&str; 32] = [
    "package.json",
    "deno.json",
    "deno.jsonc",
    "turbo.json",
    "nx.json",
    "Cargo.toml",
    ".cargo/config.toml",
    "Makefile",
    "makefile",
    "GNUmakefile",
    "justfile",
    "Justfile",
    ".justfile",
    "Taskfile.yml",
    "Taskfile.yaml",
    "pyproject.toml",
    "tox.ini",
    "noxfile.py",
    "composer.json",
    "Gemfile",
    "Rakefile",
    "go.mod",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "mix.exs",
    "pubspec.yaml",
    "Procfile",
    "compose.yml",
    "compose.yaml",
    "docker-compose.yml",
    "docker-compose.yaml",
];

/// FNV-1a 64: stable across builds, unlike the standard library's hasher.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// A fingerprint of the tracked script files of `worktree`, from the blob IDs
/// in its index: no file is read and no link followed. Changes count once
/// they are staged.
pub fn script_fingerprint(git: &Git, worktree: &Path) -> Result<String, GitError> {
    let mut args: Vec<String> = ["ls-files", "-s", "-z", "--"].map(String::from).into();
    args.extend(SCRIPT_FILES.iter().map(|name| format!(":(glob)**/{name}")));
    let listing = git.output(Some(worktree), &args)?;
    Ok(format!("{:016x}", fnv1a(&listing)))
}

#[cfg(test)]
mod tests {
    use super::fnv1a;

    #[test]
    fn matches_the_published_vectors() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    }
}
