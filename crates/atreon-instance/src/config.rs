//! The instance `config.toml`: the only source of isolation policy.
//!
//! Example:
//!
//! ```toml
//! [instance]
//! name = "dev"
//! id = "0f8c2a51-6a8e-4c43-9a59-5d2f0c1e7b3d"
//!
//! [server]
//! port = 7401
//!
//! [paths]
//! managed_root = "/home/ai-manager-dev/.local/share/atreon"
//! exclude = [
//!   "/home/ai-manager-prod/.local/share/atreon",
//!   "/home/developer/development/ai-session-manager",
//! ]
//!
//! [auth]
//! token = "<64 hex characters>"
//!
//! # Optional: the read-only room docs site on its own loopback port.
//! [docs]
//! port = 7402
//! public_url = "https://rooms.example.com"
//!
//! # Optional: update this instance from the web UI by building a branch
//! # of a catalog repository that holds the Atreon Hub source.
//! [update]
//! repository = "atreon-hub"
//! branch = "main"
//! ```

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use atreon_core::{InstanceId, InstanceName, RepoId};
use serde::{Deserialize, Serialize};

use crate::InstanceError;
use crate::fsutil::{
    create_private_dir_all, lstat, reject_symlink_components, require_normalized_absolute,
    require_private, write_new_private_file,
};

/// Parsed and validated instance configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub instance: InstanceSection,
    pub server: ServerSection,
    pub paths: PathsSection,
    pub auth: AuthSection,
    /// The room docs site; off when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docs: Option<DocsSection>,
    /// Updating from the web UI by building a source branch; off when
    /// absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<UpdateSection>,
}

/// Where the web UI's Update button builds this instance from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateSection {
    /// Catalog repository with the Atreon Hub source.
    pub repository: RepoId,
    /// Branch of `origin` to build.
    #[serde(default = "default_update_branch")]
    pub branch: String,
}

fn default_update_branch() -> String {
    "main".to_owned()
}

/// A conservative branch name check; Git checks it again before use.
fn valid_branch(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with(['-', '/', '.'])
        && !name.ends_with(['/', '.'])
        && !name.contains("..")
        && !name.contains("//")
        && !name.ends_with(".lock")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
}

/// The read-only room docs site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocsSection {
    /// Loopback TCP port of the docs site; must differ from `server.port`.
    pub port: u16,
    /// Where readers reach the site, such as a Cloudflare Tunnel hostname
    /// (`https://rooms.example.com`). Only used for links; the site itself
    /// always listens on loopback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
}

impl DocsSection {
    /// The address readers use: the public URL, or the loopback one.
    pub fn url(&self) -> String {
        match &self.public_url {
            Some(url) => url.trim_end_matches('/').to_owned(),
            None => format!("http://127.0.0.1:{}", self.port),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstanceSection {
    pub name: InstanceName,
    pub id: InstanceId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerSection {
    /// Loopback TCP port the server listens on.
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathsSection {
    /// Absolute managed root for this instance.
    pub managed_root: PathBuf,
    /// Absolute paths the managed root must not overlap, such as the other
    /// instance's managed root and the source checkout.
    #[serde(default)]
    pub exclude: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthSection {
    pub token: ApiToken,
}

/// Bearer token for the instance API. `Debug` never prints the value.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ApiToken(String);

impl ApiToken {
    /// Number of random bytes in a generated token (encoded as 64 hex characters).
    const BYTES: usize = 32;

    /// Generates a new random token.
    pub fn generate() -> Result<Self, InstanceError> {
        let mut bytes = [0u8; Self::BYTES];
        getrandom::fill(&mut bytes).map_err(|e| InstanceError::Random(e.to_string()))?;
        let mut hex = String::with_capacity(Self::BYTES * 2);
        for b in bytes {
            hex.push_str(&format!("{b:02x}"));
        }
        Ok(Self(hex))
    }

    /// Returns the secret value. Callers must not log it.
    pub fn expose(&self) -> &str {
        &self.0
    }

    fn validate(&self) -> Result<(), String> {
        let ok = self.0.len() == Self::BYTES * 2
            && self
                .0
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if ok {
            Ok(())
        } else {
            Err(format!(
                "auth.token must be {} lowercase hex characters",
                Self::BYTES * 2
            ))
        }
    }
}

impl fmt::Debug for ApiToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiToken(<redacted>)")
    }
}

impl Config {
    /// Builds a new configuration with a fresh instance ID and token.
    pub fn generate(
        name: InstanceName,
        port: u16,
        managed_root: PathBuf,
        exclude: Vec<PathBuf>,
    ) -> Result<Self, InstanceError> {
        Ok(Self {
            instance: InstanceSection {
                name,
                id: InstanceId::generate(),
            },
            server: ServerSection { port },
            paths: PathsSection {
                managed_root,
                exclude,
            },
            auth: AuthSection {
                token: ApiToken::generate()?,
            },
            docs: None,
            update: None,
        })
    }

    /// Checks values that do not touch the filesystem.
    pub fn validate(&self) -> Result<(), String> {
        if self.server.port == 0 {
            return Err("server.port must be between 1 and 65535".into());
        }
        if !self.paths.managed_root.is_absolute() {
            return Err("paths.managed_root must be an absolute path".into());
        }
        if let Some(p) = self.paths.exclude.iter().find(|p| !p.is_absolute()) {
            return Err(format!(
                "paths.exclude entries must be absolute: {}",
                p.display()
            ));
        }
        if let Some(docs) = &self.docs {
            if docs.port == 0 || docs.port == self.server.port {
                return Err(
                    "docs.port must be between 1 and 65535 and differ from server.port".into(),
                );
            }
            if let Some(url) = &docs.public_url {
                let ok = (url.starts_with("https://") || url.starts_with("http://"))
                    && url.len() <= 2_000
                    && !url
                        .chars()
                        .any(|c| c.is_whitespace() || c.is_control() || c == '"');
                if !ok {
                    return Err("docs.public_url must be an http(s) URL".into());
                }
            }
        }
        if let Some(update) = &self.update
            && !valid_branch(&update.branch)
        {
            return Err(format!(
                "update.branch is not a usable branch name: {:?}",
                update.branch
            ));
        }
        self.auth.token.validate()
    }

    /// Loads and validates a config file.
    ///
    /// The file must be a regular file (not a symlink) owned by the current
    /// user and not readable by group or others, because it holds the token.
    pub fn load(path: &Path) -> Result<Self, InstanceError> {
        let path = require_normalized_absolute(path)?;
        reject_symlink_components(&path)?;
        let meta = lstat(&path)?.ok_or_else(|| {
            InstanceError::io(
                &path,
                std::io::Error::new(std::io::ErrorKind::NotFound, "config file not found"),
            )
        })?;
        if !meta.file_type().is_file() {
            return Err(InstanceError::NotAFile(path));
        }
        require_private(&path, &meta)?;
        let text = fs::read_to_string(&path).map_err(|e| InstanceError::io(&path, e))?;
        let config: Self = toml::from_str(&text).map_err(|e| InstanceError::InvalidConfig {
            path: path.clone(),
            message: e.to_string(),
        })?;
        config
            .validate()
            .map_err(|message| InstanceError::InvalidConfig { path, message })?;
        Ok(config)
    }

    /// Writes this config to a new file with mode 0600, creating missing
    /// parent directories with mode 0700. Never overwrites an existing file.
    pub fn write_new(&self, path: &Path) -> Result<(), InstanceError> {
        let path = require_normalized_absolute(path)?;
        self.validate()
            .map_err(|message| InstanceError::InvalidConfig {
                path: path.clone(),
                message,
            })?;
        reject_symlink_components(&path)?;
        if lstat(&path)?.is_some() {
            return Err(InstanceError::ConfigExists(path));
        }
        if let Some(parent) = path.parent() {
            create_private_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| InstanceError::InvalidConfig {
            path: path.clone(),
            message: e.to_string(),
        })?;
        write_new_private_file(&path, text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Config {
        Config::generate(
            InstanceName::new("dev").unwrap(),
            7401,
            PathBuf::from("/srv/aim/dev"),
            vec![PathBuf::from("/srv/aim/prod")],
        )
        .unwrap()
    }

    #[test]
    fn token_debug_is_redacted() {
        let config = sample();
        let debug = format!("{config:?}");
        assert!(!debug.contains(config.auth.token.expose()));
        assert!(debug.contains("<redacted>"));
    }

    #[test]
    fn generated_tokens_are_valid_and_distinct() {
        let a = ApiToken::generate().unwrap();
        let b = ApiToken::generate().unwrap();
        assert!(a.validate().is_ok());
        assert_ne!(a, b);
    }

    #[test]
    fn validate_rejects_bad_values() {
        let mut c = sample();
        c.server.port = 0;
        assert!(c.validate().is_err());

        let mut c = sample();
        c.paths.managed_root = PathBuf::from("relative/root");
        assert!(c.validate().is_err());

        let mut c = sample();
        c.paths.exclude.push(PathBuf::from("relative"));
        assert!(c.validate().is_err());

        let mut c = sample();
        c.auth.token = ApiToken("short".into());
        assert!(c.validate().is_err());

        let mut c = sample();
        c.docs = Some(DocsSection {
            port: 7401,
            public_url: None,
        });
        assert!(c.validate().is_err(), "same port as the API");
        c.docs = Some(DocsSection {
            port: 7402,
            public_url: Some("javascript:x".into()),
        });
        assert!(c.validate().is_err());
        c.docs = Some(DocsSection {
            port: 7402,
            public_url: Some("https://rooms.example.com/".into()),
        });
        assert!(c.validate().is_ok());
        assert_eq!(c.docs.unwrap().url(), "https://rooms.example.com");
    }

    #[test]
    fn update_section_defaults_and_checks() {
        let base = toml::to_string_pretty(&sample()).unwrap();
        let c: Config =
            toml::from_str(&format!("{base}\n[update]\nrepository = \"atreon-hub\"\n")).unwrap();
        let update = c.update.as_ref().unwrap();
        assert_eq!(update.repository.as_str(), "atreon-hub");
        assert_eq!(update.branch, "main");
        assert!(c.validate().is_ok());

        for bad in ["-x", "a..b", "a b", "a/", "x.lock", "", "a;b"] {
            let mut c = c.clone();
            c.update.as_mut().unwrap().branch = bad.to_owned();
            assert!(c.validate().is_err(), "{bad:?}");
        }
        assert!(
            toml::from_str::<Config>(&format!("{base}\n[update]\nrepository = \"Bad Id\"\n"))
                .is_err()
        );
    }

    #[test]
    fn toml_round_trip_and_unknown_fields() {
        let c = sample();
        let text = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(c, back);

        let extra = format!("{text}\n[surprise]\nvalue = 1\n");
        assert!(toml::from_str::<Config>(&extra).is_err());
    }
}
