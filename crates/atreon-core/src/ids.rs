use std::fmt;
use std::num::NonZeroU64;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Error returned when an identifier fails validation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IdError {
    #[error("{kind} must not be empty")]
    Empty { kind: &'static str },
    #[error("{kind} must be at most {max} characters")]
    TooLong { kind: &'static str, max: usize },
    #[error("{kind} may only contain lowercase ASCII letters, digits and hyphens")]
    InvalidCharacter { kind: &'static str },
    #[error("{kind} must start and end with a letter or digit")]
    InvalidEdge { kind: &'static str },
    #[error("room ID must be a positive integer")]
    InvalidRoomId,
    #[error("invalid instance ID: {0}")]
    InvalidInstanceId(String),
    #[error("invalid {kind}: {message}")]
    InvalidUuid { kind: &'static str, message: String },
}

/// Validates a normalized slug: lowercase ASCII letters, digits and hyphens,
/// starting and ending with a letter or digit.
fn validate_slug(kind: &'static str, value: &str, max: usize) -> Result<(), IdError> {
    if value.is_empty() {
        return Err(IdError::Empty { kind });
    }
    if value.len() > max {
        return Err(IdError::TooLong { kind, max });
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(IdError::InvalidCharacter { kind });
    }
    if value.starts_with('-') || value.ends_with('-') {
        return Err(IdError::InvalidEdge { kind });
    }
    Ok(())
}

macro_rules! slug_type {
    ($(#[$meta:meta])* $name:ident, $kind:literal, $max:expr) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            /// Maximum length in bytes.
            pub const MAX_LEN: usize = $max;

            /// Validates and wraps `value`.
            pub fn new(value: impl Into<String>) -> Result<Self, IdError> {
                let value = value.into();
                validate_slug($kind, &value, Self::MAX_LEN)?;
                Ok(Self(value))
            }

            /// Returns the identifier as a string slice.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = IdError;
            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::new(value)
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }

        impl FromStr for $name {
            type Err = IdError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::new(s)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

slug_type!(
    /// Human-readable instance name, for example `prod` or `dev`.
    InstanceName,
    "instance name",
    32
);

slug_type!(
    /// Normalized repository ID; also the repository's directory name.
    RepoId,
    "repository ID",
    64
);

/// Random, immutable instance identity stored in `config.toml` and SQLite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct InstanceId(Uuid);

impl InstanceId {
    /// Generates a new random instance ID.
    pub fn generate() -> Self {
        Self(Uuid::new_v4())
    }

    /// Returns the underlying UUID.
    pub fn as_uuid(&self) -> Uuid {
        self.0
    }
}

impl FromStr for InstanceId {
    type Err = IdError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s)
            .map(Self)
            .map_err(|e| IdError::InvalidInstanceId(e.to_string()))
    }
}

impl fmt::Display for InstanceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.hyphenated().fmt(f)
    }
}

/// Positive room ID, local to one instance and never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RoomId(NonZeroU64);

impl RoomId {
    /// Wraps a positive integer.
    pub fn new(value: u64) -> Result<Self, IdError> {
        NonZeroU64::new(value)
            .map(Self)
            .ok_or(IdError::InvalidRoomId)
    }

    /// Returns the numeric value.
    pub fn get(&self) -> u64 {
        self.0.get()
    }

    /// `room-<id>`: the folder of rooms created before folder names and of
    /// rooms whose title gives no name (see `RoomRecord::dir`).
    pub fn dir_name(&self) -> String {
        format!("room-{}", self.0)
    }

    /// Room branch name created in every room worktree, for example `ai/room-101`.
    pub fn branch_name(&self) -> String {
        format!("ai/room-{}", self.0)
    }
}

impl fmt::Display for RoomId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl RepoId {
    /// Derives a repository ID from a remote URL or path: the last path
    /// segment without `.git`, lowercased, with every run of other
    /// characters replaced by one hyphen. For example
    /// `git@github.com:acme/My_App.git` becomes `my-app`. Deterministic;
    /// fails if nothing usable remains.
    pub fn from_remote_url(url: &str) -> Result<Self, IdError> {
        let without_query = url.trim().split(['?', '#']).next().unwrap_or("");
        let trimmed = without_query.trim_end_matches(['/', '\\']);
        // In `scheme://host/path`, the host alone is not a repository name.
        if let Some((_, rest)) = trimmed.split_once("://")
            && !rest.contains('/')
        {
            return Err(IdError::Empty {
                kind: "repository ID",
            });
        }
        let last = trimmed.rsplit(['/', ':', '\\']).next().unwrap_or("");
        let name = match last.len().checked_sub(4) {
            Some(cut) if last[cut..].eq_ignore_ascii_case(".git") => &last[..cut],
            _ => last,
        };
        let mut id = String::with_capacity(name.len());
        for c in name.chars() {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                id.push(c);
            } else if !id.is_empty() && !id.ends_with('-') {
                id.push('-');
            }
        }
        id.truncate(Self::MAX_LEN);
        Self::new(id.trim_end_matches('-'))
    }
}

macro_rules! uuid_id {
    ($(#[$meta:meta])* $name:ident, $kind:literal) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            /// Generates a new random ID.
            pub fn generate() -> Self {
                Self(Uuid::new_v4())
            }
        }

        impl FromStr for $name {
            type Err = IdError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(s)
                    .map(Self)
                    .map_err(|e| IdError::InvalidUuid { kind: $kind, message: e.to_string() })
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.hyphenated().fmt(f)
            }
        }
    };
}

uuid_id!(
    /// Manager session ID: one logical conversation with one tool.
    SessionId,
    "session ID"
);

uuid_id!(
    /// Run ID: one process execution within a session.
    RunId,
    "run ID"
);

uuid_id!(
    /// Finding ID: assigned on creation, never changes; also the file name.
    FindingId,
    "finding ID"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_id_accepts_normalized_values() {
        for ok in ["frontend", "backend-api", "a", "repo2", "x-1-y"] {
            assert!(RepoId::new(ok).is_ok(), "{ok} should be valid");
        }
    }

    #[test]
    fn repo_id_derives_from_remote_urls() {
        let cases = [
            ("https://github.com/acme/frontend.git", "frontend"),
            ("https://github.com/acme/frontend", "frontend"),
            ("https://github.com/acme/frontend/", "frontend"),
            ("git@github.com:acme/My_App.git", "my-app"),
            ("git@host:backend.GIT", "backend"),
            ("ssh://git@host:2222/team/api-server.git", "api-server"),
            ("/srv/fixtures/test-frontend", "test-frontend"),
            ("https://host/org/repo.git?ref=main#readme", "repo"),
            ("https://host/org/Web.App--v2.git", "web-app-v2"),
            ("  https://host/x/__lib__.git  ", "lib"),
        ];
        for (url, expected) in cases {
            assert_eq!(
                RepoId::from_remote_url(url).unwrap().as_str(),
                expected,
                "{url}"
            );
        }
        for bad in [
            "",
            "https://host/",
            "https://host/org/.git",
            "https://host/org/___",
        ] {
            assert!(RepoId::from_remote_url(bad).is_err(), "{bad:?}");
        }
        let long = format!("https://host/{}.git", "a".repeat(100));
        assert_eq!(RepoId::from_remote_url(&long).unwrap().as_str().len(), 64);
    }

    #[test]
    fn repo_id_rejects_invalid_values() {
        let cases = [
            (
                "",
                IdError::Empty {
                    kind: "repository ID",
                },
            ),
            (
                "Frontend",
                IdError::InvalidCharacter {
                    kind: "repository ID",
                },
            ),
            (
                "front_end",
                IdError::InvalidCharacter {
                    kind: "repository ID",
                },
            ),
            (
                "../x",
                IdError::InvalidCharacter {
                    kind: "repository ID",
                },
            ),
            (
                "a/b",
                IdError::InvalidCharacter {
                    kind: "repository ID",
                },
            ),
            (
                "-front",
                IdError::InvalidEdge {
                    kind: "repository ID",
                },
            ),
            (
                "front-",
                IdError::InvalidEdge {
                    kind: "repository ID",
                },
            ),
            (
                "é",
                IdError::InvalidCharacter {
                    kind: "repository ID",
                },
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(RepoId::new(input).unwrap_err(), expected, "input {input:?}");
        }
        assert!(matches!(
            RepoId::new("a".repeat(65)),
            Err(IdError::TooLong { .. })
        ));
    }

    #[test]
    fn instance_name_limits_length() {
        assert!(InstanceName::new("a".repeat(32)).is_ok());
        assert!(InstanceName::new("a".repeat(33)).is_err());
    }

    #[test]
    fn room_id_is_positive_and_derives_names() {
        assert_eq!(RoomId::new(0), Err(IdError::InvalidRoomId));
        let id = RoomId::new(101).unwrap();
        assert_eq!(id.dir_name(), "room-101");
        assert_eq!(id.branch_name(), "ai/room-101");
    }

    #[test]
    fn run_and_session_ids_round_trip() {
        let run = RunId::generate();
        assert_eq!(run.to_string().parse::<RunId>().unwrap(), run);
        assert!("x".parse::<SessionId>().is_err());
        assert_ne!(SessionId::generate(), SessionId::generate());
    }

    #[test]
    fn instance_id_round_trips() {
        let id = InstanceId::generate();
        let parsed: InstanceId = id.to_string().parse().unwrap();
        assert_eq!(id, parsed);
        assert!("not-a-uuid".parse::<InstanceId>().is_err());
    }
}
