//! Source-control integrations. [`ScmProvider`] is the extension point,
//! implemented for GitHub (GitHub App + REST/GraphQL), GitLab (REST v4,
//! gitlab.com and self-managed) and Bitbucket Cloud (REST 2.0). Every request
//! goes through the shared rate-limit policy in [`ratelimit`].

pub mod bitbucket;
pub mod github;
pub mod gitlab;
pub mod ratelimit;
pub mod render;
pub mod webhook;

pub use bitbucket::BitbucketProvider;
pub use github::{GitHubApp, GitHubConfig, GitHubOAuth, GitHubProvider, OpenPull};
pub use gitlab::GitLabProvider;
pub use ratelimit::RetryPolicy;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use mantis_core::Result;
use serde::{Deserialize, Serialize};

/// `owner/name` of a repository at the SCM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RepoRef {
    pub owner: String,
    pub name: String,
}

impl RepoRef {
    pub fn new(owner: impl Into<String>, name: impl Into<String>) -> Self {
        Self { owner: owner.into(), name: name.into() }
    }
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
    pub fn parse(full: &str) -> Option<Self> {
        let (o, n) = full.split_once('/')?;
        (!o.is_empty() && !n.is_empty() && !n.contains('/')).then(|| Self::new(o, n))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrMetadata {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub author: String,
    pub state: String,
    pub draft: bool,
    pub merged: bool,
    pub base_ref: String,
    pub base_sha: String,
    pub head_ref: String,
    pub head_sha: String,
    /// `owner/name` of the head repository when it is a fork (Bitbucket; GitHub
    /// and GitLab expose fork heads as refs of the base repository).
    #[serde(default)]
    pub head_repo: Option<String>,
    pub url: String,
    pub labels: Vec<String>,
    pub additions: u32,
    pub deletions: u32,
    pub changed_files: u32,
    pub created_at: Option<DateTime<Utc>>,
    pub merged_at: Option<DateTime<Utc>>,
    pub closed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrFile {
    pub path: String,
    pub previous_path: Option<String>,
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
    /// Unified diff of the file (absent for binary/huge files).
    pub patch: Option<String>,
}

/// One inline review comment anchored on the head side of the diff.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InlineComment {
    pub path: String,
    /// Last line of the range (GitHub `line`).
    pub line: u32,
    /// First line for multi-line comments (GitHub `start_line`).
    pub start_line: Option<u32>,
    pub body: String,
    /// Finding fingerprint this comment renders, for id mapping after posting.
    pub fingerprint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewPost {
    pub commit_sha: String,
    pub body: String,
    pub comments: Vec<InlineComment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PostedReview {
    pub review_id: String,
    /// (fingerprint, comment id) for inline comments that were created.
    pub comment_ids: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckRun {
    /// Existing check run id to update; None creates one.
    pub id: Option<String>,
    pub name: String,
    pub head_sha: String,
    /// queued | in_progress | completed
    pub status: String,
    /// success | failure | neutral | cancelled | action_required (when completed)
    pub conclusion: Option<String>,
    pub title: String,
    pub summary: String,
    pub details_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReactionTarget {
    /// The PR / issue itself.
    Issue(u64),
    IssueComment(String),
    ReviewComment(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reaction {
    pub user: String,
    /// GitHub content: +1, -1, laugh, confused, heart, hooray, rocket, eyes
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstallationRepo {
    pub external_id: String,
    pub owner: String,
    pub name: String,
    pub private: bool,
    pub default_branch: String,
    pub clone_url: String,
}

#[async_trait]
pub trait ScmProvider: Send + Sync {
    fn name(&self) -> &'static str;
    async fn get_pull_request(&self, repo: &RepoRef, number: u64) -> Result<PrMetadata>;
    async fn list_pr_files(&self, repo: &RepoRef, number: u64) -> Result<Vec<PrFile>>;
    /// Full unified diff of the PR.
    async fn get_pr_diff(&self, repo: &RepoRef, number: u64) -> Result<String>;
    /// Post a review (event COMMENT) with inline comments.
    async fn post_review(&self, repo: &RepoRef, number: u64, review: &ReviewPost) -> Result<PostedReview>;
    /// Create a PR conversation comment, or update `existing_id`. Returns the comment id.
    async fn upsert_issue_comment(&self, repo: &RepoRef, number: u64, existing_id: Option<&str>, body: &str) -> Result<String>;
    /// Find our comment on the PR by a hidden marker.
    async fn find_issue_comment(&self, repo: &RepoRef, number: u64, marker: &str) -> Result<Option<String>>;
    /// Create or update a check run. Returns its id.
    async fn upsert_check_run(&self, repo: &RepoRef, check: &CheckRun) -> Result<String>;
    async fn add_reaction(&self, repo: &RepoRef, target: &ReactionTarget, content: &str) -> Result<()>;
    /// Reactions are not delivered by webhooks; a job polls them.
    async fn list_reactions(&self, repo: &RepoRef, target: &ReactionTarget) -> Result<Vec<Reaction>>;
    async fn list_installation_repos(&self) -> Result<Vec<InstallationRepo>>;
    /// Resolve the review threads that start with any of `comment_ids` (our
    /// posted inline comments whose findings were fixed). Returns how many
    /// threads were resolved. Providers without thread resolution do nothing.
    async fn resolve_comment_threads(&self, _repo: &RepoRef, _number: u64, _comment_ids: &[String]) -> Result<u64> {
        Ok(0)
    }
    /// Whether the provider user `user_id` has write (developer / maintainer)
    /// access to the repository. `None` when the provider cannot tell with the
    /// credentials MANTIS holds; callers must treat that as "not authorized".
    async fn user_can_write(&self, _repo: &RepoRef, _user_id: &str) -> Result<Option<bool>> {
        Ok(None)
    }
}

/// Hidden marker on the review note that GitLab / Bitbucket post next to
/// their inline comments, so a retried post finds it instead of duplicating it.
pub(crate) fn review_note_marker(commit_sha: &str) -> String {
    format!("<!-- mantis:review-note:{commit_sha} -->")
}

/// Fingerprints of the findings rendered in a comment body
/// (`<!-- mantis:finding:<fp> -->`, see [`render::render_finding_comment_with`]).
pub(crate) fn finding_fingerprints(body: &str) -> Vec<&str> {
    body.match_indices("<!-- mantis:finding:")
        .filter_map(|(i, m)| {
            let rest = &body[i + m.len()..];
            rest.find(" -->").map(|end| rest[..end].trim())
        })
        .filter(|fp| !fp.is_empty())
        .collect()
}

/// Comments MANTIS already created on a PR (a previous, partly failed attempt
/// of the same post): the review note for `commit_sha`, and finding
/// fingerprint → comment id. The summary comment is not considered.
pub(crate) fn already_posted<'a>(
    comments: impl IntoIterator<Item = (String, &'a str)>,
    commit_sha: &str,
) -> (Option<String>, std::collections::HashMap<String, String>) {
    let marker = review_note_marker(commit_sha);
    let (mut note, mut by_fp) = (None, std::collections::HashMap::new());
    for (id, body) in comments {
        if body.contains(render::SUMMARY_MARKER) {
            continue;
        }
        if note.is_none() && body.contains(&marker) {
            note = Some(id.clone());
        }
        for fp in finding_fingerprints(body) {
            by_fp.entry(fp.to_string()).or_insert_with(|| id.clone());
        }
    }
    (note, by_fp)
}

/// Provider base URLs must be `https://`, except on loopback hosts (local
/// instances and tests): tokens are sent with every request. The URL is parsed
/// with the same WHATWG parser reqwest uses, so the host checked here is the
/// host requests go to (`http://example.com\@localhost` is `example.com`).
pub(crate) fn require_secure_url(url: &str, what: &str) -> Result<()> {
    let invalid = |why: &str| Err(mantis_core::MantisError::Invalid(format!("{what} {why}: {url}")));
    let Ok(parsed) = reqwest::Url::parse(url) else { return invalid("is not a valid URL") };
    match parsed.scheme() {
        "https" => Ok(()),
        "http" if matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")) => Ok(()),
        "http" => invalid("must be https (plain http is only allowed for localhost)"),
        _ => invalid("must be https"),
    }
}

#[cfg(test)]
mod helper_tests {
    use super::*;

    #[test]
    fn secure_urls() {
        for ok in [
            "https://gitlab.example.com",
            "HTTPS://gitlab.example.com",
            "http://127.0.0.1:9/2.0",
            "http://localhost:8080",
            "HTTP://LOCALHOST:8080",
            "http://[::1]:3000/x",
        ] {
            assert!(require_secure_url(ok, "u").is_ok(), "{ok}");
        }
        for bad in [
            "http://gitlab.example.com",
            "http://localhost.evil.com",
            "http://127.0.0.1.nip.io",
            // reqwest connects to example.com here, not localhost.
            "http://example.com\\@localhost",
            "http://localhost@evil.com",
            "http://localhost:80@evil.com/",
            "ftp://x",
            "gitlab.com",
        ] {
            assert!(require_secure_url(bad, "u").is_err(), "{bad}");
        }
    }

    #[test]
    fn finds_comments_of_a_previous_attempt() {
        let note = format!("MANTIS found 2 issue(s)\n\n{}", review_note_marker("abc"));
        let a = "<!-- mantis:finding:fp1 -->\n**P1** x";
        let fallback = "Inline comments\n<!-- mantis:finding:fp2 -->\nA\n<!-- mantis:finding:fp3 -->\nB";
        let summary = format!("{}\n<!-- mantis:finding:fp9 -->", render::SUMMARY_MARKER);
        let (n, fps) = already_posted(
            vec![("1".into(), note.as_str()), ("2".into(), a), ("3".into(), fallback), ("4".into(), summary.as_str())],
            "abc",
        );
        assert_eq!(n.as_deref(), Some("1"));
        assert_eq!(fps.get("fp1").map(String::as_str), Some("2"));
        assert_eq!(fps.get("fp3").map(String::as_str), Some("3"));
        assert!(!fps.contains_key("fp9"), "summary findings are not inline comments");
        assert_eq!(already_posted(vec![("1".into(), note.as_str())], "other").0, None, "another head's note");
    }
}
