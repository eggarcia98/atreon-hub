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
    #[error("task ID must be a positive integer")]
    InvalidTaskId,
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

/// Positive task ID, local to one instance and never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TaskId(NonZeroU64);

impl TaskId {
    /// Wraps a positive integer.
    pub fn new(value: u64) -> Result<Self, IdError> {
        NonZeroU64::new(value)
            .map(Self)
            .ok_or(IdError::InvalidTaskId)
    }

    /// Returns the numeric value.
    pub fn get(&self) -> u64 {
        self.0.get()
    }

    /// Directory name under `tasks/`, for example `task-101`.
    pub fn dir_name(&self) -> String {
        format!("task-{}", self.0)
    }

    /// Task branch name created in every task worktree, for example `ai/task-101`.
    pub fn branch_name(&self) -> String {
        format!("ai/task-{}", self.0)
    }
}

impl fmt::Display for TaskId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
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
    fn task_id_is_positive_and_derives_names() {
        assert_eq!(TaskId::new(0), Err(IdError::InvalidTaskId));
        let id = TaskId::new(101).unwrap();
        assert_eq!(id.dir_name(), "task-101");
        assert_eq!(id.branch_name(), "ai/task-101");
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
