//! Bitbucket Cloud webhooks: `X-Hub-Signature` (HMAC-SHA256, `sha256=<hex>`)
//! verification and typed payloads for `pullrequest:created`,
//! `pullrequest:updated` and `pullrequest:comment_created`.

use mantis_core::{MantisError, Result};
use serde::{Deserialize, Serialize};

/// Verify `X-Hub-Signature: sha256=<hex>` over the raw body (constant time).
/// Same scheme as GitHub's `X-Hub-Signature-256`; an empty secret never verifies.
pub fn verify_signature(secret: &[u8], body: &[u8], header: Option<&str>) -> bool {
    crate::webhook::verify_signature(secret, body, header)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Actor {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub nickname: Option<String>,
    #[serde(default)]
    pub uuid: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
    /// `user`, or `app_user` for access-token bots.
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
}

impl Actor {
    pub fn login(&self) -> String {
        self.nickname.clone().or_else(|| self.display_name.clone()).or_else(|| self.account_id.clone()).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Repository {
    /// `workspace/repo_slug`
    pub full_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub uuid: Option<String>,
    #[serde(default)]
    pub is_private: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Branch {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Commit {
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Endpoint {
    pub branch: Branch,
    #[serde(default)]
    pub commit: Option<Commit>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PullRequest {
    pub id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    /// OPEN | MERGED | DECLINED | SUPERSEDED
    pub state: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub author: Option<Actor>,
    pub source: Endpoint,
    pub destination: Endpoint,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Content {
    #[serde(default)]
    pub raw: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParentRef {
    pub id: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub id: i64,
    pub content: Content,
    #[serde(default)]
    pub user: Option<Actor>,
    #[serde(default)]
    pub inline: Option<serde_json::Value>,
    #[serde(default)]
    pub parent: Option<ParentRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PullRequestEvent {
    pub actor: Actor,
    pub pullrequest: PullRequest,
    pub repository: Repository,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommentEvent {
    pub actor: Actor,
    pub pullrequest: PullRequest,
    pub repository: Repository,
    pub comment: Comment,
}

/// A parsed Bitbucket webhook, by `X-Event-Key`. Unsupported keys are `Other`.
#[derive(Debug, Clone, PartialEq)]
pub enum BitbucketEvent {
    PullRequestCreated(Box<PullRequestEvent>),
    PullRequestUpdated(Box<PullRequestEvent>),
    /// `pullrequest:fulfilled` (merged) / `pullrequest:rejected` (declined).
    PullRequestClosed(Box<PullRequestEvent>),
    CommentCreated(Box<CommentEvent>),
    Other(String),
}

impl BitbucketEvent {
    pub fn parse(event_key: &str, body: &[u8]) -> Result<Self> {
        fn de<T: serde::de::DeserializeOwned>(event: &str, body: &[u8]) -> Result<Box<T>> {
            serde_json::from_slice(body).map(Box::new).map_err(|e| MantisError::Invalid(format!("malformed {event} payload: {e}")))
        }
        Ok(match event_key {
            "pullrequest:created" => BitbucketEvent::PullRequestCreated(de(event_key, body)?),
            "pullrequest:updated" => BitbucketEvent::PullRequestUpdated(de(event_key, body)?),
            "pullrequest:fulfilled" | "pullrequest:rejected" => BitbucketEvent::PullRequestClosed(de(event_key, body)?),
            "pullrequest:comment_created" => BitbucketEvent::CommentCreated(de(event_key, body)?),
            other => BitbucketEvent::Other(other.to_string()),
        })
    }

    pub fn repo_full_name(&self) -> Option<&str> {
        match self {
            BitbucketEvent::PullRequestCreated(e) | BitbucketEvent::PullRequestUpdated(e) | BitbucketEvent::PullRequestClosed(e) => {
                Some(&e.repository.full_name)
            }
            BitbucketEvent::CommentCreated(e) => Some(&e.repository.full_name),
            BitbucketEvent::Other(_) => None,
        }
    }
}
