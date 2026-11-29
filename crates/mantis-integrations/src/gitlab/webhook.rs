//! GitLab webhooks: secret-token verification and typed payloads for merge
//! request and note (comment) events. Only the fields MANTIS uses are typed;
//! unknown fields are ignored.

use mantis_core::{MantisError, Result};
use serde::{Deserialize, Serialize};

/// Verify `X-Gitlab-Token` against the configured secret in constant time.
/// An empty secret never verifies.
pub fn verify_token(secret: &str, header: Option<&str>) -> bool {
    if secret.is_empty() {
        return false;
    }
    let Some(got) = header else { return false };
    crate::webhook::constant_time_eq(secret.as_bytes(), got.as_bytes())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct User {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
    pub username: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: i64,
    #[serde(default)]
    pub name: Option<String>,
    /// `group/subgroup/project`
    pub path_with_namespace: String,
    #[serde(default)]
    pub web_url: Option<String>,
    #[serde(default)]
    pub git_http_url: Option<String>,
    #[serde(default)]
    pub default_branch: Option<String>,
}

impl Project {
    /// `(owner, name)` split at the last `/` (owner may contain subgroups).
    pub fn owner_and_name(&self) -> Option<(&str, &str)> {
        let (o, n) = self.path_with_namespace.rsplit_once('/')?;
        (!o.is_empty() && !n.is_empty()).then_some((o, n))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Commit {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergeRequestAttributes {
    pub iid: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    /// opened | closed | locked | merged
    pub state: String,
    /// open | close | reopen | update | merge | approved | unapproved | approval | unapproval
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub draft: Option<bool>,
    #[serde(default)]
    pub work_in_progress: Option<bool>,
    #[serde(default)]
    pub source_branch: String,
    #[serde(default)]
    pub target_branch: String,
    #[serde(default)]
    pub last_commit: Option<Commit>,
    /// Previous head; present on `update` when new commits were pushed.
    #[serde(default)]
    pub oldrev: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

impl MergeRequestAttributes {
    pub fn is_draft(&self) -> bool {
        self.draft.or(self.work_in_progress).unwrap_or(false)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergeRequestEvent {
    pub object_kind: String,
    pub user: User,
    pub project: Project,
    pub object_attributes: MergeRequestAttributes,
    #[serde(default)]
    pub labels: Vec<Label>,
    /// `{"draft": {"previous": true, "current": false}, ...}` for updates.
    #[serde(default)]
    pub changes: Option<serde_json::Value>,
}

impl MergeRequestEvent {
    /// The MR was marked ready (draft → not draft) in this update.
    pub fn became_ready(&self) -> bool {
        let Some(c) = &self.changes else { return false };
        ["draft", "work_in_progress"].iter().any(|k| c[k]["previous"] == true && c[k]["current"] == false)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteAttributes {
    pub id: i64,
    #[serde(default)]
    pub note: String,
    /// MergeRequest | Issue | Commit | Snippet
    pub noteable_type: String,
    #[serde(default)]
    pub system: Option<bool>,
    #[serde(default)]
    pub discussion_id: Option<String>,
    /// `DiffNote` for inline comments, `DiscussionNote`, or null.
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteMergeRequest {
    pub iid: u64,
    #[serde(default)]
    pub state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteEvent {
    pub object_kind: String,
    pub user: User,
    pub project: Project,
    pub object_attributes: NoteAttributes,
    #[serde(default)]
    pub merge_request: Option<NoteMergeRequest>,
}

/// A parsed GitLab webhook. Unsupported events are kept as `Other`.
#[derive(Debug, Clone, PartialEq)]
pub enum GitLabEvent {
    MergeRequest(Box<MergeRequestEvent>),
    Note(Box<NoteEvent>),
    Other(String),
}

impl GitLabEvent {
    /// Parse by `X-Gitlab-Event` (`Merge Request Hook`, `Note Hook`, ...).
    pub fn parse(event: &str, body: &[u8]) -> Result<Self> {
        fn de<T: serde::de::DeserializeOwned>(event: &str, body: &[u8]) -> Result<Box<T>> {
            serde_json::from_slice(body).map(Box::new).map_err(|e| MantisError::Invalid(format!("malformed {event} payload: {e}")))
        }
        Ok(match event {
            "Merge Request Hook" => GitLabEvent::MergeRequest(de(event, body)?),
            "Note Hook" => GitLabEvent::Note(de(event, body)?),
            other => GitLabEvent::Other(other.to_string()),
        })
    }

    pub fn project_path(&self) -> Option<&str> {
        match self {
            GitLabEvent::MergeRequest(e) => Some(&e.project.path_with_namespace),
            GitLabEvent::Note(e) => Some(&e.project.path_with_namespace),
            GitLabEvent::Other(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_comparison() {
        assert!(verify_token("s3cret", Some("s3cret")));
        assert!(!verify_token("s3cret", Some("s3cre")));
        assert!(!verify_token("s3cret", Some("s3cret ")));
        assert!(!verify_token("s3cret", None));
        assert!(!verify_token("", Some("")), "empty secret never verifies");
    }
}
