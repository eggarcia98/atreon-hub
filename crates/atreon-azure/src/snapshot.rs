//! The work items linked to a room: `<room>/.atreon/azure.json`.
//!
//! A room links one work item (an epic, a story, a bug or a task) and, when
//! asked, its descendants. The file is a snapshot taken when the link was
//! made or refreshed; it is not kept in sync with Azure.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{AzureError, Client, WorkItem, files, html_to_text, now_utc};

const FILE: &str = "azure.json";
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// How many levels below the linked item a tree goes (epic → feature →
/// story → task).
pub const MAX_TREE_DEPTH: usize = 3;
/// The most work items one snapshot holds.
pub const MAX_TREE_ITEMS: usize = 300;
/// Plain-text fields are cut to this many characters in the snapshot.
const MAX_TEXT_CHARS: usize = 8_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Snapshot {
    /// The linked work item.
    pub root: u32,
    /// Whether its descendants are included.
    pub tree: bool,
    /// The organization and project it came from.
    pub organization: String,
    pub project: String,
    pub fetched_at: String,
    /// The tree was cut at [`MAX_TREE_ITEMS`].
    #[serde(default)]
    pub truncated: bool,
    /// The linked item first, then its descendants breadth first.
    pub items: Vec<SnapshotItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SnapshotItem {
    pub id: u32,
    pub kind: String,
    pub title: String,
    pub state: String,
    pub assigned_to: Option<String>,
    pub parent: Option<u32>,
    /// 0 for the linked item.
    pub depth: usize,
    pub url: String,
    /// Plain text of the description (and acceptance criteria or repro
    /// steps), for the linked item only.
    pub summary: Option<String>,
}

impl Snapshot {
    /// `private_dir` is the room's `.atreon/` directory.
    pub fn path(private_dir: &Path) -> PathBuf {
        private_dir.join(FILE)
    }

    pub fn load(private_dir: &Path) -> Result<Option<Self>, AzureError> {
        let path = Self::path(private_dir);
        let Some(bytes) = files::read_small(&path, MAX_FILE_BYTES)? else {
            return Ok(None);
        };
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| AzureError::Invalid(format!("{}: {e}", path.display())))
    }

    pub fn save(&self, private_dir: &Path) -> Result<(), AzureError> {
        let json =
            serde_json::to_vec_pretty(self).map_err(|e| AzureError::Invalid(e.to_string()))?;
        files::write_atomic(&Self::path(private_dir), &json)
    }

    pub fn remove(private_dir: &Path) -> Result<(), AzureError> {
        files::remove(&Self::path(private_dir))
    }

    /// Reads `root` (and its descendants when `tree`) from Azure.
    pub fn fetch(
        client: &Client,
        organization: &str,
        project: &str,
        root: u32,
        tree: bool,
    ) -> Result<Self, AzureError> {
        let (items, truncated) = if tree {
            client.tree(root, MAX_TREE_DEPTH, MAX_TREE_ITEMS)?
        } else {
            (vec![(client.item(root)?, 0)], false)
        };
        Ok(Self {
            root,
            tree,
            organization: organization.to_owned(),
            project: project.to_owned(),
            fetched_at: now_utc(),
            truncated,
            items: items
                .into_iter()
                .map(|(item, depth)| SnapshotItem::from_item(item, depth))
                .collect(),
        })
    }
}

impl SnapshotItem {
    fn from_item(item: WorkItem, depth: usize) -> Self {
        let summary = (depth == 0).then(|| summary(&item)).flatten();
        Self {
            id: item.id,
            kind: item.kind,
            title: item.title,
            state: item.state,
            assigned_to: item.assigned_to,
            parent: item.parent,
            depth,
            url: item.url,
            summary,
        }
    }
}

/// Description, acceptance criteria and repro steps as plain text.
pub fn summary(item: &WorkItem) -> Option<String> {
    let parts: Vec<String> = [
        ("", &item.description_html),
        ("Acceptance criteria", &item.acceptance_criteria_html),
        ("Repro steps", &item.repro_steps_html),
    ]
    .into_iter()
    .filter_map(|(label, html)| {
        let text = html_to_text(html.as_deref()?);
        (!text.is_empty()).then(|| {
            if label.is_empty() {
                text
            } else {
                format!("{label}:\n{text}")
            }
        })
    })
    .collect();
    if parts.is_empty() {
        return None;
    }
    let text = parts.join("\n\n");
    Some(if text.chars().count() > MAX_TEXT_CHARS {
        let cut: String = text.chars().take(MAX_TEXT_CHARS).collect();
        format!("{cut}…")
    } else {
        text
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_loads() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(Snapshot::load(tmp.path()).unwrap().is_none());
        let snap = Snapshot {
            root: 1,
            tree: true,
            organization: "contoso".into(),
            project: "Web".into(),
            fetched_at: "2026-12-06T00:00:00Z".into(),
            truncated: false,
            items: vec![SnapshotItem {
                id: 1,
                kind: "Epic".into(),
                title: "Payments".into(),
                state: "New".into(),
                assigned_to: None,
                parent: None,
                depth: 0,
                url: "u".into(),
                summary: Some("text".into()),
            }],
        };
        snap.save(tmp.path()).unwrap();
        assert_eq!(Snapshot::load(tmp.path()).unwrap(), Some(snap));
        Snapshot::remove(tmp.path()).unwrap();
        assert!(Snapshot::load(tmp.path()).unwrap().is_none());
    }
}
