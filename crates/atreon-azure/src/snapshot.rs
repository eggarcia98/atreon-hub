//! The work items linked to a room: `<room>/.atreon/azure.json`.
//!
//! A room links any number of work items (epics, stories, bugs, tasks), up
//! to [`MAX_LINKS`], each with its descendants when asked. They need not be
//! related in Azure. Each link is a snapshot taken when it was made or
//! refreshed; it is not kept in sync with Azure.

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
/// The most work items one room links.
pub const MAX_LINKS: usize = 20;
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

/// Every work item linked to a room, in the order they were linked.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RoomLinks {
    pub links: Vec<Snapshot>,
}

/// The file as written before a room could link several work items.
#[derive(Deserialize)]
#[serde(untagged)]
enum OnDisk {
    Links(RoomLinks),
    One(Snapshot),
}

impl RoomLinks {
    /// `private_dir` is the room's `.atreon/` directory.
    pub fn path(private_dir: &Path) -> PathBuf {
        private_dir.join(FILE)
    }

    /// The room's links; none when the file is missing.
    pub fn load(private_dir: &Path) -> Result<Self, AzureError> {
        let path = Self::path(private_dir);
        let Some(bytes) = files::read_small(&path, MAX_FILE_BYTES)? else {
            return Ok(Self::default());
        };
        match serde_json::from_slice(&bytes) {
            Ok(OnDisk::Links(links)) => Ok(links),
            Ok(OnDisk::One(snapshot)) => Ok(Self {
                links: vec![snapshot],
            }),
            Err(e) => Err(AzureError::Invalid(format!("{}: {e}", path.display()))),
        }
    }

    /// Writes the links, or removes the file when there are none.
    pub fn save(&self, private_dir: &Path) -> Result<(), AzureError> {
        if self.links.is_empty() {
            return files::remove(&Self::path(private_dir));
        }
        let json =
            serde_json::to_vec_pretty(self).map_err(|e| AzureError::Invalid(e.to_string()))?;
        files::write_atomic(&Self::path(private_dir), &json)
    }

    pub fn get(&self, root: u32) -> Option<&Snapshot> {
        self.links.iter().find(|l| l.root == root)
    }

    /// Adds a link, or replaces the one with the same root in place.
    pub fn put(&mut self, snapshot: Snapshot) -> Result<(), AzureError> {
        if let Some(old) = self.links.iter_mut().find(|l| l.root == snapshot.root) {
            *old = snapshot;
            return Ok(());
        }
        if self.links.len() >= MAX_LINKS {
            return Err(AzureError::Invalid(format!(
                "a room links at most {MAX_LINKS} work items; unlink one first"
            )));
        }
        self.links.push(snapshot);
        Ok(())
    }

    /// Removes the link with this root; whether there was one.
    pub fn remove(&mut self, root: u32) -> bool {
        let before = self.links.len();
        self.links.retain(|l| l.root != root);
        self.links.len() != before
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

    fn snap(root: u32) -> Snapshot {
        Snapshot {
            root,
            tree: true,
            organization: "contoso".into(),
            project: "Web".into(),
            fetched_at: "2026-12-06T00:00:00Z".into(),
            truncated: false,
            items: vec![SnapshotItem {
                id: root,
                kind: "Epic".into(),
                title: "Payments".into(),
                state: "New".into(),
                assigned_to: None,
                parent: None,
                depth: 0,
                url: "u".into(),
                summary: Some("text".into()),
            }],
        }
    }

    #[test]
    fn saves_and_loads_several_links() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(RoomLinks::load(tmp.path()).unwrap().links.is_empty());
        let mut links = RoomLinks::default();
        links.put(snap(1)).unwrap();
        links.put(snap(2)).unwrap();
        let mut again = snap(1);
        again.tree = false;
        links.put(again).unwrap();
        assert_eq!(links.links.len(), 2);
        assert!(!links.links[0].tree, "replaced in place");
        links.save(tmp.path()).unwrap();
        assert_eq!(RoomLinks::load(tmp.path()).unwrap(), links);

        assert!(links.remove(1));
        assert!(!links.remove(1));
        assert!(links.remove(2));
        links.save(tmp.path()).unwrap();
        assert!(!RoomLinks::path(tmp.path()).exists());
    }

    #[test]
    fn reads_a_single_link_file() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            RoomLinks::path(tmp.path()),
            serde_json::to_vec(&snap(7)).unwrap(),
        )
        .unwrap();
        assert_eq!(RoomLinks::load(tmp.path()).unwrap().links, vec![snap(7)]);
    }

    #[test]
    fn limits_the_links() {
        let mut links = RoomLinks::default();
        for i in 1..=MAX_LINKS as u32 {
            links.put(snap(i)).unwrap();
        }
        assert!(links.put(snap(999)).is_err());
        links.put(snap(1)).unwrap();
    }
}
