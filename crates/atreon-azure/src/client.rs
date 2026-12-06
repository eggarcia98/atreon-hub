//! Azure DevOps Boards REST API (version 7.1), authenticated with a PAT.
//!
//! Only these endpoints are used, all available without a paid plan:
//! work item types (connection check), work items with relations, and work
//! item comments (list and add).

use std::time::Duration;

use base64::Engine;
use serde::Serialize;
use serde_json::Value;

use crate::{AzureError, Settings};

const API: &str = "api-version=7.1";
const COMMENTS_API: &str = "api-version=7.1-preview.4";
const TIMEOUT: Duration = Duration::from_secs(20);
/// Work items per batch request (the API's limit).
const BATCH: usize = 200;
/// The largest comment Atreon sends.
pub const MAX_COMMENT_BYTES: usize = 256 * 1024;

/// One work item, as Atreon uses it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct WorkItem {
    pub id: u32,
    /// Epic, Feature, User Story, Product Backlog Item, Bug, Task, Issue…
    pub kind: String,
    pub title: String,
    pub state: String,
    pub assigned_to: Option<String>,
    pub tags: Vec<String>,
    pub iteration: Option<String>,
    pub area: Option<String>,
    pub priority: Option<i64>,
    pub changed_at: Option<String>,
    /// Rich-text fields as Azure stores them (HTML). Show them with
    /// [`crate::html_to_text`], never as HTML.
    pub description_html: Option<String>,
    pub acceptance_criteria_html: Option<String>,
    pub repro_steps_html: Option<String>,
    pub parent: Option<u32>,
    pub children: Vec<u32>,
    pub related: Vec<u32>,
    /// The work item in the Azure DevOps web UI.
    pub url: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Comment {
    pub id: u64,
    pub author: Option<String>,
    pub created_at: Option<String>,
    /// HTML, as stored by Azure.
    pub html: String,
}

pub struct Client {
    http: reqwest::blocking::Client,
    /// `https://dev.azure.com/<organization>/<project>`, project encoded.
    project_url: String,
    auth: String,
}

impl Client {
    pub fn new(settings: &Settings) -> Result<Self, AzureError> {
        settings.validate()?;
        let http = reqwest::blocking::Client::builder()
            .timeout(TIMEOUT)
            .user_agent(concat!("atreon/", env!("CARGO_PKG_VERSION")))
            // A bad token makes Azure redirect to its sign-in page.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| AzureError::Network(e.to_string()))?;
        let token = base64::engine::general_purpose::STANDARD.encode(format!(":{}", settings.pat));
        Ok(Self {
            http,
            project_url: format!(
                "https://dev.azure.com/{}/{}",
                settings.organization,
                encode_segment(&settings.project)
            ),
            auth: format!("Basic {token}"),
        })
    }

    /// Checks the organization, project and token by listing the project's
    /// work item types. Returns their names.
    pub fn check(&self) -> Result<Vec<String>, AzureError> {
        let body = self.get(&format!(
            "{}/_apis/wit/workitemtypes?{API}",
            self.project_url
        ))?;
        Ok(body["value"]
            .as_array()
            .map(|types| {
                types
                    .iter()
                    .filter_map(|t| t["name"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn item(&self, id: u32) -> Result<WorkItem, AzureError> {
        let body = self.get(&format!(
            "{}/_apis/wit/workitems/{id}?$expand=relations&{API}",
            self.project_url
        ))?;
        self.parse_item(&body)
    }

    /// Several work items in one request per 200; IDs that do not exist or
    /// cannot be read are left out.
    pub fn items(&self, ids: &[u32]) -> Result<Vec<WorkItem>, AzureError> {
        let mut out = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(BATCH) {
            let list: Vec<String> = chunk.iter().map(u32::to_string).collect();
            let body = self.get(&format!(
                "{}/_apis/wit/workitems?ids={}&$expand=relations&errorPolicy=omit&{API}",
                self.project_url,
                list.join(",")
            ))?;
            for item in body["value"].as_array().into_iter().flatten() {
                if !item.is_null() {
                    out.push(self.parse_item(item)?);
                }
            }
        }
        Ok(out)
    }

    /// A work item and its descendants, breadth first, at most `limit`
    /// items and `max_depth` levels below it. Each entry carries its depth.
    pub fn tree(
        &self,
        id: u32,
        max_depth: usize,
        limit: usize,
    ) -> Result<(Vec<(WorkItem, usize)>, bool), AzureError> {
        let root = self.item(id)?;
        let mut level = root.children.clone();
        let mut out = vec![(root, 0)];
        let mut seen: std::collections::HashSet<u32> = [id].into();
        let mut truncated = false;
        for depth in 1..=max_depth {
            level.retain(|c| seen.insert(*c));
            if level.is_empty() {
                break;
            }
            if out.len() + level.len() > limit {
                level.truncate(limit.saturating_sub(out.len()));
                truncated = true;
            }
            let items = self.items(&level)?;
            level = items.iter().flat_map(|i| i.children.clone()).collect();
            out.extend(items.into_iter().map(|i| (i, depth)));
            if truncated {
                break;
            }
        }
        if !level.is_empty() && out.len() >= limit {
            truncated = true;
        }
        Ok((out, truncated))
    }

    /// The comments of a work item, newest first (at most 200).
    pub fn comments(&self, id: u32) -> Result<Vec<Comment>, AzureError> {
        let body = self.get(&format!(
            "{}/_apis/wit/workItems/{id}/comments?$top=200&order=desc&{COMMENTS_API}",
            self.project_url
        ))?;
        Ok(body["comments"]
            .as_array()
            .into_iter()
            .flatten()
            .map(parse_comment)
            .collect())
    }

    /// Adds a comment. `html` is Azure's rich text (HTML); Azure sanitizes
    /// it on its side.
    pub fn add_comment(&self, id: u32, html: &str) -> Result<Comment, AzureError> {
        if html.trim().is_empty() {
            return Err(AzureError::Invalid("the comment is empty".into()));
        }
        if html.len() > MAX_COMMENT_BYTES {
            return Err(AzureError::Invalid(format!(
                "the comment is larger than {} KiB",
                MAX_COMMENT_BYTES / 1024
            )));
        }
        let url = format!(
            "{}/_apis/wit/workItems/{id}/comments?{COMMENTS_API}",
            self.project_url
        );
        let response = self
            .http
            .post(&url)
            .header("Authorization", &self.auth)
            .header("Accept", "application/json")
            .json(&serde_json::json!({ "text": html }))
            .send()
            .map_err(network)?;
        Ok(parse_comment(&read(response)?))
    }

    fn get(&self, url: &str) -> Result<Value, AzureError> {
        let response = self
            .http
            .get(url)
            .header("Authorization", &self.auth)
            .header("Accept", "application/json")
            .send()
            .map_err(network)?;
        read(response)
    }

    fn parse_item(&self, v: &Value) -> Result<WorkItem, AzureError> {
        let id = v["id"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| AzureError::Parse("a work item without an id".into()))?;
        let f = &v["fields"];
        let text = |name: &str| {
            f[name]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let mut parent = None;
        let mut children = Vec::new();
        let mut related = Vec::new();
        for rel in v["relations"].as_array().into_iter().flatten() {
            let Some(other) = rel["url"].as_str().and_then(linked_id) else {
                continue;
            };
            match rel["rel"].as_str().unwrap_or_default() {
                "System.LinkTypes.Hierarchy-Reverse" => parent = Some(other),
                "System.LinkTypes.Hierarchy-Forward" => children.push(other),
                "System.LinkTypes.Related" => related.push(other),
                _ => {}
            }
        }
        children.sort_unstable();
        related.sort_unstable();
        Ok(WorkItem {
            id,
            kind: text("System.WorkItemType").unwrap_or_else(|| "Work item".into()),
            title: text("System.Title").unwrap_or_default(),
            state: text("System.State").unwrap_or_default(),
            assigned_to: f["System.AssignedTo"]["displayName"]
                .as_str()
                .map(str::to_owned),
            tags: text("System.Tags")
                .map(|t| {
                    t.split(';')
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
            iteration: text("System.IterationPath"),
            area: text("System.AreaPath"),
            priority: f["Microsoft.VSTS.Common.Priority"].as_i64(),
            changed_at: text("System.ChangedDate"),
            description_html: text("System.Description"),
            acceptance_criteria_html: text("Microsoft.VSTS.Common.AcceptanceCriteria"),
            repro_steps_html: text("Microsoft.VSTS.TCM.ReproSteps"),
            parent,
            children,
            related,
            url: format!("{}/_workitems/edit/{id}", self.project_url),
        })
    }
}

fn network(e: reqwest::Error) -> AzureError {
    AzureError::Network(if e.is_timeout() {
        "no answer within 20 s".into()
    } else {
        e.to_string()
    })
}

fn read(response: reqwest::blocking::Response) -> Result<Value, AzureError> {
    let status = response.status();
    // 203 and redirects: Azure answers an unusable token with its sign-in
    // page instead of 401.
    if status.as_u16() == 401 || status.as_u16() == 203 || status.is_redirection() {
        return Err(AzureError::Unauthorized);
    }
    let bytes = response.bytes().map_err(network)?;
    if !status.is_success() {
        let message = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|v| v["message"].as_str().map(str::to_owned))
            .unwrap_or_else(|| status.to_string());
        return Err(AzureError::Http(match status.as_u16() {
            403 => format!(
                "not allowed ({message}); the token needs the Work Items (Read & write) scope"
            ),
            404 => format!("not found ({message})"),
            _ => message,
        }));
    }
    serde_json::from_slice(&bytes).map_err(|e| AzureError::Parse(e.to_string()))
}

fn parse_comment(c: &Value) -> Comment {
    Comment {
        id: c["id"].as_u64().unwrap_or_default(),
        author: c["createdBy"]["displayName"].as_str().map(str::to_owned),
        created_at: c["createdDate"].as_str().map(str::to_owned),
        html: c["text"].as_str().unwrap_or_default().to_owned(),
    }
}

/// The work item ID at the end of a relation URL
/// (`.../_apis/wit/workItems/123`).
fn linked_id(url: &str) -> Option<u32> {
    let (base, id) = url.rsplit_once('/')?;
    base.to_ascii_lowercase()
        .ends_with("/_apis/wit/workitems")
        .then(|| id.parse().ok())
        .flatten()
}

/// Percent-encodes one URL path segment (everything but unreserved
/// characters).
fn encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_work_item_with_links() {
        let settings = Settings {
            organization: "contoso".into(),
            project: "Web App".into(),
            pat: "x".into(),
        };
        let client = Client::new(&settings).unwrap();
        let item = client
            .parse_item(&serde_json::json!({
                "id": 42,
                "fields": {
                    "System.WorkItemType": "User Story",
                    "System.Title": "Sign in",
                    "System.State": "Active",
                    "System.AssignedTo": {"displayName": "Ana"},
                    "System.Tags": "auth; web",
                    "System.Description": "<div>Hi</div>"
                },
                "relations": [
                    {"rel": "System.LinkTypes.Hierarchy-Reverse", "url": "https://dev.azure.com/contoso/_apis/wit/workItems/7"},
                    {"rel": "System.LinkTypes.Hierarchy-Forward", "url": "https://dev.azure.com/contoso/_apis/wit/workItems/44"},
                    {"rel": "System.LinkTypes.Hierarchy-Forward", "url": "https://dev.azure.com/contoso/_apis/wit/workItems/43"},
                    {"rel": "ArtifactLink", "url": "vstfs:///Git/Commit/abc"}
                ]
            }))
            .unwrap();
        assert_eq!(item.kind, "User Story");
        assert_eq!(item.assigned_to.as_deref(), Some("Ana"));
        assert_eq!(item.tags, ["auth", "web"]);
        assert_eq!(item.parent, Some(7));
        assert_eq!(item.children, [43, 44]);
        assert_eq!(
            item.url,
            "https://dev.azure.com/contoso/Web%20App/_workitems/edit/42"
        );
    }

    #[test]
    fn encodes_path_segments() {
        assert_eq!(encode_segment("Web App/ü"), "Web%20App%2F%C3%BC");
        assert_eq!(linked_id("https://x/_apis/wit/workItems/12"), Some(12));
        assert_eq!(linked_id("https://x/_apis/git/12"), None);
    }
}
