//! GitHub webhook verification and typed payloads.
//!
//! Reactions are *not* delivered by GitHub webhooks; they are polled through
//! [`crate::ScmProvider::list_reactions`] from a background job.

use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use mantis_core::{MantisError, Result};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

/// Verify `X-Hub-Signature-256: sha256=<hex>` over the raw body. Constant-time
/// (via `Mac::verify_slice`). An empty secret never verifies.
pub fn verify_signature(secret: &[u8], body: &[u8], header: Option<&str>) -> bool {
    if secret.is_empty() {
        return false;
    }
    let Some(sig_hex) = header.and_then(|h| h.trim().strip_prefix("sha256=")) else { return false };
    let Ok(sig) = hex::decode(sig_hex) else { return false };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret) else { return false };
    mac.update(body);
    mac.verify_slice(&sig).is_ok()
}

/// Constant-time byte comparison (length mismatch returns early; lengths are not secret).
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Compute the header value for a body (tests, local tooling).
pub fn sign(secret: &[u8], body: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("hmac accepts any key length");
    mac.update(body);
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

// ───── payload types (only the fields MANTIS uses; unknown fields ignored) ─────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub login: String,
    #[serde(default)]
    pub id: i64,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstallationRef {
    pub id: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Repository {
    pub id: i64,
    pub name: String,
    pub full_name: String,
    pub owner: Account,
    #[serde(default)]
    pub private: bool,
    #[serde(default)]
    pub default_branch: Option<String>,
    #[serde(default)]
    pub clone_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GitRef {
    #[serde(rename = "ref")]
    pub ref_name: String,
    pub sha: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    pub user: Account,
    pub head: GitRef,
    pub base: GitRef,
    #[serde(default)]
    pub draft: bool,
    pub state: String,
    #[serde(default)]
    pub merged: Option<bool>,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub labels: Vec<Label>,
    #[serde(default)]
    pub additions: Option<u32>,
    #[serde(default)]
    pub deletions: Option<u32>,
    #[serde(default)]
    pub changed_files: Option<u32>,
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub merged_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub closed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PullRequestEvent {
    pub action: String,
    pub number: u64,
    pub pull_request: PullRequest,
    pub repository: Repository,
    #[serde(default)]
    pub installation: Option<InstallationRef>,
    pub sender: Account,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    pub number: u64,
    #[serde(default)]
    pub title: String,
    /// Present only when the issue is a pull request.
    #[serde(default)]
    pub pull_request: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub id: i64,
    #[serde(default)]
    pub body: String,
    pub user: Account,
    /// GitHub's `author_association` (`OWNER`, `MEMBER`, `COLLABORATOR`, `CONTRIBUTOR`, `NONE`...).
    #[serde(default)]
    pub author_association: Option<String>,
}

impl Comment {
    /// Whether the author belongs to the repository (owner, org member or
    /// collaborator) rather than being an outside contributor. A valid webhook
    /// signature authenticates GitHub, not the author's right to change settings.
    pub fn author_is_maintainer(&self) -> bool {
        matches!(self.author_association.as_deref(), Some("OWNER" | "MEMBER" | "COLLABORATOR"))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IssueCommentEvent {
    pub action: String,
    pub issue: Issue,
    pub comment: Comment,
    pub repository: Repository,
    #[serde(default)]
    pub installation: Option<InstallationRef>,
    pub sender: Account,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewComment {
    pub id: i64,
    #[serde(default)]
    pub body: String,
    pub user: Account,
    /// GitHub's `author_association`, as on [`Comment`].
    #[serde(default)]
    pub author_association: Option<String>,
    #[serde(default)]
    pub in_reply_to_id: Option<i64>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub line: Option<u32>,
}

impl ReviewComment {
    /// See [`Comment::author_is_maintainer`].
    pub fn author_is_maintainer(&self) -> bool {
        matches!(self.author_association.as_deref(), Some("OWNER" | "MEMBER" | "COLLABORATOR"))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PullRequestReviewCommentEvent {
    pub action: String,
    pub comment: ReviewComment,
    pub pull_request: PullRequest,
    pub repository: Repository,
    #[serde(default)]
    pub installation: Option<InstallationRef>,
    pub sender: Account,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Installation {
    pub id: i64,
    pub account: Account,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstallationRepoRef {
    pub id: i64,
    pub name: String,
    pub full_name: String,
    #[serde(default)]
    pub private: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstallationEvent {
    /// created | deleted | suspend | unsuspend | new_permissions_accepted
    pub action: String,
    pub installation: Installation,
    #[serde(default)]
    pub repositories: Option<Vec<InstallationRepoRef>>,
    pub sender: Account,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstallationRepositoriesEvent {
    /// added | removed
    pub action: String,
    pub installation: Installation,
    #[serde(default)]
    pub repositories_added: Vec<InstallationRepoRef>,
    #[serde(default)]
    pub repositories_removed: Vec<InstallationRepoRef>,
    pub sender: Account,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PushEvent {
    #[serde(rename = "ref")]
    pub ref_name: String,
    pub before: String,
    pub after: String,
    pub repository: Repository,
    #[serde(default)]
    pub installation: Option<InstallationRef>,
}

impl PushEvent {
    /// Branch name for `refs/heads/<branch>` pushes.
    pub fn branch(&self) -> Option<&str> {
        self.ref_name.strip_prefix("refs/heads/")
    }
}

/// A parsed webhook. Unsupported events are kept as `Other` (recorded, then ignored).
#[derive(Debug, Clone, PartialEq)]
pub enum WebhookEvent {
    Ping,
    PullRequest(Box<PullRequestEvent>),
    IssueComment(Box<IssueCommentEvent>),
    PullRequestReviewComment(Box<PullRequestReviewCommentEvent>),
    Installation(Box<InstallationEvent>),
    InstallationRepositories(Box<InstallationRepositoriesEvent>),
    Push(Box<PushEvent>),
    Other(String),
}

impl WebhookEvent {
    /// Parse by `X-GitHub-Event` name.
    pub fn parse(event: &str, body: &[u8]) -> Result<Self> {
        fn de<T: serde::de::DeserializeOwned>(event: &str, body: &[u8]) -> Result<Box<T>> {
            serde_json::from_slice(body).map(Box::new).map_err(|e| MantisError::Invalid(format!("malformed {event} payload: {e}")))
        }
        Ok(match event {
            "ping" => WebhookEvent::Ping,
            "pull_request" => WebhookEvent::PullRequest(de(event, body)?),
            "issue_comment" => WebhookEvent::IssueComment(de(event, body)?),
            "pull_request_review_comment" => WebhookEvent::PullRequestReviewComment(de(event, body)?),
            "installation" => WebhookEvent::Installation(de(event, body)?),
            "installation_repositories" => WebhookEvent::InstallationRepositories(de(event, body)?),
            "push" => WebhookEvent::Push(de(event, body)?),
            other => WebhookEvent::Other(other.to_string()),
        })
    }

    pub fn installation_id(&self) -> Option<i64> {
        match self {
            WebhookEvent::PullRequest(e) => e.installation.as_ref().map(|i| i.id),
            WebhookEvent::IssueComment(e) => e.installation.as_ref().map(|i| i.id),
            WebhookEvent::PullRequestReviewComment(e) => e.installation.as_ref().map(|i| i.id),
            WebhookEvent::Installation(e) => Some(e.installation.id),
            WebhookEvent::InstallationRepositories(e) => Some(e.installation.id),
            WebhookEvent::Push(e) => e.installation.as_ref().map(|i| i.id),
            _ => None,
        }
    }

    pub fn repo_full_name(&self) -> Option<&str> {
        match self {
            WebhookEvent::PullRequest(e) => Some(&e.repository.full_name),
            WebhookEvent::IssueComment(e) => Some(&e.repository.full_name),
            WebhookEvent::PullRequestReviewComment(e) => Some(&e.repository.full_name),
            WebhookEvent::Push(e) => Some(&e.repository.full_name),
            _ => None,
        }
    }
}

/// Commands addressed to the bot in PR comments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MantisCommand {
    Review,
    ReReview,
    Help,
    /// `@mantis remember <rule>`: record a team rule for future reviews.
    Remember(String),
    /// `@mantis fix` (as a reply on a MANTIS comment: that finding) or
    /// `@mantis fix all` (every open Medium+ finding of the latest review):
    /// commit the fix to the pull request's branch.
    Fix {
        all: bool,
    },
    /// `@mantis ask <question>`: answer a question about the code in a reply.
    Ask(String),
    Unknown(String),
}

/// Find the first `@<handle> <command>` mention (case-insensitive). `@mantis`
/// with no command is treated as `help`. `@mantisbot` does not match `@mantis`.
pub fn parse_command(body: &str, handle: &str) -> Option<MantisCommand> {
    let needle = format!("@{}", handle.trim_start_matches('@').to_ascii_lowercase());
    let lower = body.to_ascii_lowercase();
    let mut search_from = 0;
    while let Some(pos) = lower[search_from..].find(&needle) {
        let start = search_from + pos;
        let end = start + needle.len();
        search_from = end;
        // Must be a standalone mention: not preceded by a word char, not followed by one.
        let before_ok = start == 0 || !is_word(lower.as_bytes()[start - 1]);
        let after_ok = end == lower.len() || !is_word(lower.as_bytes()[end]) && lower.as_bytes()[end] != b'-';
        if !before_ok || !after_ok {
            continue;
        }
        // Skip lines that are quotes of earlier comments.
        let line_start = lower[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
        if lower[line_start..start].trim_start().starts_with('>') {
            continue;
        }
        let rest = &body[end..];
        let trimmed = rest.trim_start_matches([' ', '\t', ':', ',']);
        let word: String = trimmed.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>().to_ascii_lowercase();
        if word == "remember" {
            let text: String = trimmed[word.len()..].trim_start_matches([' ', '\t', ':', ',']).trim().chars().take(1000).collect();
            return Some(if text.is_empty() { MantisCommand::Help } else { MantisCommand::Remember(text) });
        }
        if word == "ask" {
            let text: String = trimmed[word.len()..].trim_start_matches([' ', '\t', ':', ',']).trim().chars().take(2000).collect();
            return Some(if text.is_empty() { MantisCommand::Help } else { MantisCommand::Ask(text) });
        }
        if word == "fix" || word == "autofix" {
            let next: String = trimmed[word.len()..]
                .trim_start_matches([' ', '\t', ':', ','])
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_lowercase();
            return Some(MantisCommand::Fix { all: next == "all" });
        }
        return Some(match word.as_str() {
            "review" => MantisCommand::Review,
            "re-review" | "rereview" | "retry" => MantisCommand::ReReview,
            "help" | "" => MantisCommand::Help,
            other => MantisCommand::Unknown(other.to_string()),
        });
    }
    None
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

pub fn help_text(handle: &str) -> String {
    format!(
        "**MANTIS commands**\n\n\
         | Command | What it does |\n|---|---|\n\
         | `@{handle} review` | Review the latest commit of this pull request |\n\
         | `@{handle} re-review` | Re-run the review even if this commit was already reviewed |\n\
         | `@{handle} remember <rule>` | Remember a team rule for future reviews (e.g. `@{handle} remember we don't enforce naming in tests`) |\n\
         | `@{handle} fix` | Reply this on a MANTIS comment to commit its fix to this branch (GitHub, same-repository branches) |\n\
         | `@{handle} fix all` | Commit fixes for every open Medium+ finding of the latest review |\n\
         | `@{handle} ask <question>` | Answer a question about the code (e.g. `@{handle} ask what calls this function?`) |\n\
         | `@{handle} help` | Show this message |\n\n\
         React with :+1: / :-1: on MANTIS comments to tune which kinds of comments you get; \
         reply to a comment to say why."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_repository_members_are_maintainers() {
        let c = |assoc: Option<&str>| -> Comment {
            let mut v = serde_json::json!({"id": 1, "body": "@mantis remember x", "user": {"login": "u"}});
            if let Some(a) = assoc {
                v["author_association"] = a.into();
            }
            serde_json::from_value(v).unwrap()
        };
        for a in ["OWNER", "MEMBER", "COLLABORATOR"] {
            assert!(c(Some(a)).author_is_maintainer(), "{a}");
        }
        for a in [Some("CONTRIBUTOR"), Some("FIRST_TIME_CONTRIBUTOR"), Some("NONE"), None] {
            assert!(!c(a).author_is_maintainer(), "{a:?}");
        }
    }

    #[test]
    fn signature_vectors() {
        // Test vector from GitHub's webhook docs ("Validating webhook deliveries").
        let secret = b"It's a Secret to Everybody";
        let body = b"Hello, World!";
        let expected = "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";
        assert_eq!(sign(secret, body), expected);
        assert!(verify_signature(secret, body, Some(expected)));
        assert!(!verify_signature(secret, b"Hello, World", Some(expected)));
        assert!(!verify_signature(b"wrong", body, Some(expected)));
        assert!(!verify_signature(secret, body, None));
        assert!(!verify_signature(secret, body, Some("sha1=abc")));
        assert!(!verify_signature(secret, body, Some("sha256=zz")));
        assert!(!verify_signature(b"", body, Some(expected)), "empty secret never verifies");
    }

    #[test]
    fn commands() {
        assert_eq!(parse_command("@mantis review", "mantis"), Some(MantisCommand::Review));
        assert_eq!(parse_command("@mantis fix", "mantis"), Some(MantisCommand::Fix { all: false }));
        assert_eq!(parse_command("please @mantis fix this one", "mantis"), Some(MantisCommand::Fix { all: false }));
        assert_eq!(parse_command("@mantis fix all", "mantis"), Some(MantisCommand::Fix { all: true }));
        assert_eq!(parse_command("@Mantis: Fix ALL please", "mantis"), Some(MantisCommand::Fix { all: true }));
        assert_eq!(
            parse_command("@mantis ask what calls `settle`?\nthanks", "mantis"),
            Some(MantisCommand::Ask("what calls `settle`?\nthanks".into()))
        );
        assert_eq!(parse_command("@mantis ask", "mantis"), Some(MantisCommand::Help));
        assert_eq!(parse_command("@mantis autofix", "mantis"), Some(MantisCommand::Fix { all: false }));
        assert_eq!(parse_command("@mantis fixall", "mantis"), Some(MantisCommand::Unknown("fixall".into())));
        assert_eq!(parse_command("> @mantis fix all\nthanks", "mantis"), None, "quoted commands are ignored");
        assert_eq!(parse_command("hey @MANTIS: re-review please", "mantis"), Some(MantisCommand::ReReview));
        assert_eq!(parse_command("thanks @mantis", "mantis"), Some(MantisCommand::Help));
        assert_eq!(parse_command("@mantis help", "@mantis"), Some(MantisCommand::Help));
        assert_eq!(parse_command("@mantis deploy", "mantis"), Some(MantisCommand::Unknown("deploy".into())));
        assert_eq!(
            parse_command("@mantis remember: We don't enforce naming in tests", "mantis"),
            Some(MantisCommand::Remember("We don't enforce naming in tests".into()))
        );
        assert_eq!(parse_command("@mantis remember", "mantis"), Some(MantisCommand::Help));
        assert_eq!(parse_command("@mantisbot review", "mantis"), None);
        assert_eq!(parse_command("@mantis-bot review", "mantis"), None);
        assert_eq!(parse_command("email me@mantis.dev", "mantis"), None);
        assert_eq!(parse_command("> @mantis review\nok", "mantis"), None, "quoted text is ignored");
        assert_eq!(parse_command("no mention", "mantis"), None);
    }

    #[test]
    fn parses_pull_request_event() {
        let body = serde_json::json!({
            "action": "opened", "number": 7,
            "pull_request": {
                "number": 7, "title": "T", "body": null, "user": {"login": "dev", "id": 1},
                "head": {"ref": "feat", "sha": "h"}, "base": {"ref": "main", "sha": "b"},
                "draft": false, "state": "open", "labels": [{"name": "x"}]
            },
            "repository": {"id": 9, "name": "r", "full_name": "o/r", "owner": {"login": "o", "id": 2}},
            "installation": {"id": 42},
            "sender": {"login": "dev", "id": 1}
        });
        let ev = WebhookEvent::parse("pull_request", body.to_string().as_bytes()).unwrap();
        assert_eq!(ev.installation_id(), Some(42));
        assert_eq!(ev.repo_full_name(), Some("o/r"));
        match ev {
            WebhookEvent::PullRequest(p) => {
                assert_eq!(p.pull_request.labels[0].name, "x");
                assert_eq!(p.pull_request.head.sha, "h");
            }
            _ => panic!(),
        }
        assert!(WebhookEvent::parse("pull_request", b"{}").is_err());
        assert_eq!(WebhookEvent::parse("star", b"{}").unwrap(), WebhookEvent::Other("star".into()));
    }
}
