//! Bitbucket Cloud, REST API 2.0.
//!
//! * Auth: a workspace, repository or app access token sent as `Bearer`.
//! * Pull requests: metadata, diffstat (+ per-file patches split from the
//!   full diff) and the raw diff.
//! * The summary is a PR comment (found by marker, updated in place); inline
//!   comments use `inline: {path, to}`.
//! * Check runs become commit build statuses (keyed by name).
//! * Reactions are not supported by Bitbucket: listing returns nothing and
//!   adding one is a no-op.

pub mod webhook;

use crate::ratelimit::{self, RetryPolicy, Vendor};
use crate::*;
use mantis_core::MantisError;
use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

pub const DEFAULT_API_URL: &str = "https://api.bitbucket.org/2.0";
const MAX_PAGES: u32 = 50;
const PAGELEN: u32 = 50;

fn error_from_parts(status: u16, text: &str) -> MantisError {
    ratelimit::map_status("bitbucket", status, text)
}

fn net_err(e: reqwest::Error) -> MantisError {
    if e.is_timeout() {
        MantisError::Timeout(format!("bitbucket request: {e}"))
    } else {
        MantisError::Integration(format!("bitbucket request: {e}"))
    }
}

const VENDOR: Vendor = Vendor { name: "bitbucket", error_from_parts, net_err };

/// Bitbucket Cloud REST implementation of [`ScmProvider`].
#[derive(Clone)]
pub struct BitbucketProvider {
    /// API base, default `https://api.bitbucket.org/2.0`.
    api: String,
    http: reqwest::Client,
    token: String,
    retry: RetryPolicy,
    /// The token's own account uuid (`GET /user`), looked up once: only comments
    /// it wrote are trusted as MANTIS's own when a post is retried.
    bot: std::sync::Arc<tokio::sync::OnceCell<Option<String>>>,
}

impl std::fmt::Debug for BitbucketProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BitbucketProvider").field("api", &self.api).field("token", &"<redacted>").finish()
    }
}

#[derive(Deserialize)]
struct Page<T> {
    #[serde(default = "Vec::new")]
    values: Vec<T>,
    #[serde(default)]
    next: Option<String>,
}

#[derive(Deserialize, Default)]
struct BbUser {
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    nickname: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    uuid: Option<String>,
}

impl BbUser {
    fn login(self) -> String {
        self.nickname.or(self.display_name).or(self.account_id).unwrap_or_else(|| "unknown".into())
    }
}

#[derive(Deserialize)]
struct BbName {
    name: String,
}
#[derive(Deserialize)]
struct BbHash {
    hash: String,
}
#[derive(Deserialize)]
struct BbRepoName {
    full_name: String,
}
#[derive(Deserialize)]
struct BbEnd {
    branch: BbName,
    #[serde(default)]
    commit: Option<BbHash>,
    /// The fork, for pull requests from another repository.
    #[serde(default)]
    repository: Option<BbRepoName>,
}
#[derive(Deserialize)]
struct BbHref {
    href: String,
}
#[derive(Deserialize, Default)]
struct BbLinks {
    #[serde(default)]
    html: Option<BbHref>,
}

#[derive(Deserialize)]
struct BbPull {
    id: u64,
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    author: BbUser,
    /// OPEN | MERGED | DECLINED | SUPERSEDED
    state: String,
    #[serde(default)]
    draft: bool,
    source: BbEnd,
    destination: BbEnd,
    #[serde(default)]
    links: BbLinks,
    created_on: Option<chrono::DateTime<chrono::Utc>>,
    updated_on: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Deserialize)]
struct BbPath {
    path: String,
}

#[derive(Deserialize)]
struct BbDiffStat {
    /// added | removed | modified | renamed
    status: String,
    #[serde(default)]
    lines_added: u32,
    #[serde(default)]
    lines_removed: u32,
    old: Option<BbPath>,
    new: Option<BbPath>,
}

#[derive(Deserialize)]
struct BbContent {
    #[serde(default)]
    raw: String,
}

#[derive(Deserialize)]
struct BbComment {
    id: i64,
    content: BbContent,
    #[serde(default)]
    inline: Option<Value>,
    #[serde(default)]
    deleted: bool,
    #[serde(default)]
    user: Option<BbUser>,
}

#[derive(Deserialize)]
struct BbCloneLink {
    name: String,
    href: String,
}
#[derive(Deserialize, Default)]
struct BbRepoLinks {
    #[serde(default)]
    clone: Vec<BbCloneLink>,
}
#[derive(Deserialize)]
struct BbRepo {
    uuid: String,
    full_name: String,
    #[serde(default)]
    is_private: bool,
    #[serde(default)]
    mainbranch: Option<BbName>,
    #[serde(default)]
    links: BbRepoLinks,
}

/// Split a multi-file git diff into `(path, chunk)` (head-side path, or the
/// old path for deletions).
pub(crate) fn split_diff(diff: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut cur = String::new();
    let flush = |chunk: &mut String, out: &mut Vec<(String, String)>| {
        if chunk.is_empty() {
            return;
        }
        let mut path = None;
        for l in chunk.lines() {
            if let Some(p) = l.strip_prefix("+++ b/") {
                path = Some(p.trim_end().to_string());
                break;
            }
            if l == "+++ /dev/null" {
                path = chunk.lines().find_map(|l| l.strip_prefix("--- a/")).map(|p| p.trim_end().to_string());
                break;
            }
        }
        let path = path.or_else(|| chunk.lines().next().and_then(|h| h.rsplit_once(" b/")).map(|(_, p)| p.to_string()));
        if let Some(p) = path {
            out.push((p, std::mem::take(chunk)));
        }
        chunk.clear();
    };
    for line in diff.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            flush(&mut cur, &mut out);
        }
        cur.push_str(line);
    }
    flush(&mut cur, &mut out);
    out
}

/// Strip `user[:pass]@` from an https URL.
fn strip_userinfo(url: &str) -> String {
    match (url.find("://"), url.find('@')) {
        (Some(s), Some(at)) if at > s && !url[s + 3..at].contains('/') => format!("{}{}", &url[..s + 3], &url[at + 1..]),
        _ => url.to_string(),
    }
}

/// Bitbucket build-status key (≤ 40 chars, stable per check name).
pub fn status_key(name: &str) -> String {
    let k: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '-' }).take(40).collect();
    if k.is_empty() {
        "MANTIS".into()
    } else {
        k
    }
}

impl BitbucketProvider {
    pub fn new(api_base: impl AsRef<str>, token: impl Into<String>) -> Result<Self> {
        let api = api_base.as_ref().trim().trim_end_matches('/').to_string();
        crate::require_secure_url(&api, "Bitbucket API URL")?;
        let token = token.into();
        if token.trim().is_empty() {
            return Err(MantisError::Invalid("Bitbucket access token is empty".into()));
        }
        Ok(Self { api, http: crate::github::http_client(30)?, token, retry: RetryPolicy::default(), bot: Default::default() })
    }

    /// Override rate-limit waits / retries / write spacing.
    pub fn with_retry_policy(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    pub fn api_base(&self) -> &str {
        &self.api
    }

    /// `scheme://host[:port]` of the API: pagination `next` links must stay on it,
    /// so the token is never sent anywhere else.
    fn origin(&self) -> &str {
        let after = self.api.find("://").map(|i| i + 3).unwrap_or(0);
        match self.api[after..].find('/') {
            Some(i) => &self.api[..after + i],
            None => &self.api,
        }
    }

    fn repo_path(repo: &RepoRef) -> String {
        format!("/repositories/{}/{}", crate::github::urlencode(&repo.owner), crate::github::urlencode(&repo.name))
    }

    fn pr(repo: &RepoRef, id: u64) -> String {
        format!("{}/pullrequests/{id}", Self::repo_path(repo))
    }

    async fn send(&self, method: Method, path_or_url: &str, body: Option<&Value>, accept: &str) -> Result<reqwest::Response> {
        let url = if path_or_url.starts_with("http") { path_or_url.to_string() } else { format!("{}{}", self.api, path_or_url) };
        let mut req = self.http.request(method.clone(), url).bearer_auth(&self.token).header("Accept", accept);
        if let Some(b) = body {
            req = req.json(b);
        }
        ratelimit::send(req, &method, &ratelimit::token_gate_key(&self.api, &self.token), &self.retry, &VENDOR).await
    }

    async fn json<T: serde::de::DeserializeOwned>(&self, method: Method, path: &str, body: Option<&Value>) -> Result<T> {
        self.send(method, path, body, "application/json").await?.json().await.map_err(net_err)
    }

    /// The token's account uuid, or `None` if it cannot be read (then no earlier
    /// comment is trusted, and a retry may post a duplicate rather than skip).
    async fn bot_id(&self) -> Option<String> {
        self.bot
            .get_or_init(|| async {
                match self.json::<BbUser>(Method::GET, "/user", None).await {
                    Ok(u) => u.uuid,
                    Err(e) => {
                        tracing::warn!(error = %e, "bitbucket: cannot read the token's account; earlier comments will not be reused");
                        None
                    }
                }
            })
            .await
            .clone()
    }

    /// Follows the `next` links of Bitbucket's paged responses.
    async fn paginate<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<Vec<T>> {
        let sep = if path.contains('?') { '&' } else { '?' };
        let mut url = format!("{}{path}{sep}pagelen={PAGELEN}", self.api);
        let mut out = Vec::new();
        for _ in 0..MAX_PAGES {
            let page: Page<T> = self.json(Method::GET, &url, None).await?;
            out.extend(page.values);
            match page.next {
                Some(n) if n.starts_with(&format!("{}/", self.origin())) => url = n,
                Some(n) => {
                    tracing::warn!(next = %n, "bitbucket pagination link leaves the API host; stopping");
                    break;
                }
                None => break,
            }
        }
        Ok(out)
    }

    /// Repository metadata as an [`InstallationRepo`] (validates token access).
    pub async fn get_repository(&self, repo: &RepoRef) -> Result<InstallationRepo> {
        let r: BbRepo = self.json(Method::GET, &Self::repo_path(repo), None).await?;
        Ok(Self::to_repo(r))
    }

    fn to_repo(r: BbRepo) -> InstallationRepo {
        let (owner, name) = r.full_name.split_once('/').map(|(o, n)| (o.to_string(), n.to_string())).unwrap_or_default();
        let clone_url = r
            .links
            .clone
            .iter()
            .find(|l| l.name == "https")
            .map(|l| strip_userinfo(&l.href))
            .unwrap_or_else(|| format!("https://bitbucket.org/{owner}/{name}.git"));
        InstallationRepo {
            external_id: r.uuid,
            owner,
            name,
            private: r.is_private,
            default_branch: r.mainbranch.map(|b| b.name).unwrap_or_else(|| "main".into()),
            clone_url,
        }
    }

    /// Comment payload: `{"content": {"raw"}}` plus `inline: {path, to}` for inline comments.
    pub fn comment_payload(body: &str, inline: Option<&InlineComment>) -> Value {
        let mut v = json!({"content": {"raw": body}});
        if let Some(c) = inline {
            v["inline"] = json!({"path": c.path, "to": c.line});
        }
        v
    }

    async fn create_comment(&self, repo: &RepoRef, number: u64, payload: &Value) -> Result<i64> {
        let c: BbComment = self.json(Method::POST, &format!("{}/comments", Self::pr(repo, number)), Some(payload)).await?;
        Ok(c.id)
    }
}

#[async_trait]
impl ScmProvider for BitbucketProvider {
    fn name(&self) -> &'static str {
        "bitbucket"
    }

    async fn get_pull_request(&self, repo: &RepoRef, number: u64) -> Result<PrMetadata> {
        let p: BbPull = self.json(Method::GET, &Self::pr(repo, number), None).await?;
        let (state, merged) = match p.state.as_str() {
            "OPEN" => ("open", false),
            "MERGED" => ("merged", true),
            _ => ("closed", false),
        };
        let closed_at = (state != "open").then_some(p.updated_on).flatten();
        Ok(PrMetadata {
            number: p.id,
            title: p.title,
            body: p.description.unwrap_or_default(),
            author: p.author.login(),
            state: state.into(),
            draft: p.draft,
            merged,
            base_ref: p.destination.branch.name,
            base_sha: p.destination.commit.map(|c| c.hash).unwrap_or_default(),
            head_repo: p.source.repository.map(|r| r.full_name).filter(|f| !f.eq_ignore_ascii_case(&repo.full_name())),
            head_ref: p.source.branch.name,
            head_sha: p.source.commit.map(|c| c.hash).unwrap_or_default(),
            url: p.links.html.map(|h| h.href).unwrap_or_default(),
            labels: vec![],
            additions: 0,
            deletions: 0,
            changed_files: 0,
            created_at: p.created_on,
            merged_at: if merged { closed_at } else { None },
            closed_at,
        })
    }

    async fn list_pr_files(&self, repo: &RepoRef, number: u64) -> Result<Vec<PrFile>> {
        let stats: Vec<BbDiffStat> = self.paginate(&format!("{}/diffstat", Self::pr(repo, number))).await?;
        let patches: HashMap<String, String> = match self.get_pr_diff(repo, number).await {
            Ok(d) => split_diff(&d).into_iter().collect(),
            Err(e) => {
                tracing::warn!(error = %e, "bitbucket diff unavailable; files listed without patches");
                HashMap::new()
            }
        };
        Ok(stats
            .into_iter()
            .filter_map(|s| {
                let old = s.old.map(|p| p.path);
                let path = s.new.map(|p| p.path).or_else(|| old.clone())?;
                Some(PrFile {
                    patch: patches.get(&path).cloned(),
                    previous_path: if s.status == "renamed" { old } else { None },
                    path,
                    status: s.status,
                    additions: s.lines_added,
                    deletions: s.lines_removed,
                })
            })
            .collect())
    }

    async fn get_pr_diff(&self, repo: &RepoRef, number: u64) -> Result<String> {
        self.send(Method::GET, &format!("{}/diff", Self::pr(repo, number)), None, "text/plain").await?.text().await.map_err(net_err)
    }

    async fn post_review(&self, repo: &RepoRef, number: u64, review: &ReviewPost) -> Result<PostedReview> {
        // A retry after a partial failure must not post the same comment twice:
        // find what an earlier attempt already created (by hidden markers).
        let existing: Vec<BbComment> = self.paginate(&format!("{}/comments", Self::pr(repo, number))).await?;
        let bot = self.bot_id().await;
        let prior = crate::already_posted(
            existing
                .iter()
                .filter(|c| !c.deleted)
                .map(|c| (c.id.to_string(), c.user.as_ref().and_then(|u| u.uuid.as_deref()), c.content.raw.as_str())),
            bot.as_deref(),
            &review.commit_sha,
        );
        let mut review_id = prior.note.clone();
        if review_id.is_none() && !review.body.trim().is_empty() {
            let body = format!("{}\n\n{}", review.body, crate::review_note_marker(&review.commit_sha));
            review_id = Some(self.create_comment(repo, number, &Self::comment_payload(&body, None)).await?.to_string());
        }
        // Bitbucket anchors comments on the PR's current diff only: line numbers of an
        // older head would land on different code, so list them instead.
        let current = self.get_pull_request(repo, number).await?.head_sha;
        let same_head = !current.is_empty()
            && !review.commit_sha.is_empty()
            && (review.commit_sha.starts_with(&current) || current.starts_with(&review.commit_sha));
        let mut comment_ids = Vec::new();
        let mut unanchored = Vec::new();
        for c in &review.comments {
            if let Some(fp) = &c.fingerprint {
                if let Some(id) = prior.inline.get(fp) {
                    comment_ids.push((fp.clone(), id.clone()));
                    continue;
                }
                // Already listed in a fallback comment: not posted again, and not a thread.
                if prior.rendered.contains(fp) {
                    continue;
                }
            }
            if !same_head {
                unanchored.push(c);
                continue;
            }
            match self.create_comment(repo, number, &Self::comment_payload(&c.body, Some(c))).await {
                Ok(id) => {
                    review_id.get_or_insert_with(|| id.to_string());
                    if let Some(fp) = &c.fingerprint {
                        comment_ids.push((fp.clone(), id.to_string()));
                    }
                }
                Err(MantisError::Invalid(msg)) => {
                    tracing::warn!(%msg, path = %c.path, line = c.line, "bitbucket rejected inline anchor");
                    unanchored.push(c);
                }
                Err(e) => return Err(e),
            }
        }
        if !unanchored.is_empty() {
            let mut text = if same_head {
                format!("{}\nInline comments (could not be anchored to the current diff):\n\n", crate::FALLBACK_NOTE_MARKER)
            } else {
                format!(
                    "{}\nInline comments for `{}` (the pull request has new commits since):\n\n",
                    crate::FALLBACK_NOTE_MARKER,
                    review.commit_sha
                )
            };
            for c in &unanchored {
                text.push_str(&format!("#### `{}:{}`\n\n{}\n\n", c.path, c.line, c.body));
            }
            let id = self.create_comment(repo, number, &Self::comment_payload(&text, None)).await?;
            review_id.get_or_insert_with(|| id.to_string());
        }
        Ok(PostedReview { review_id: review_id.unwrap_or_default(), comment_ids })
    }

    async fn upsert_issue_comment(&self, repo: &RepoRef, number: u64, existing_id: Option<&str>, body: &str) -> Result<String> {
        let payload = Self::comment_payload(body, None);
        if let Some(id) = existing_id.filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit())) {
            match self.json::<BbComment>(Method::PUT, &format!("{}/comments/{id}", Self::pr(repo, number)), Some(&payload)).await {
                Ok(c) => return Ok(c.id.to_string()),
                Err(MantisError::NotFound(_)) => {} // deleted by a user: recreate
                Err(e) => return Err(e),
            }
        }
        Ok(self.create_comment(repo, number, &payload).await?.to_string())
    }

    async fn find_issue_comment(&self, repo: &RepoRef, number: u64, marker: &str) -> Result<Option<String>> {
        let comments: Vec<BbComment> = self.paginate(&format!("{}/comments", Self::pr(repo, number))).await?;
        Ok(comments.into_iter().find(|c| !c.deleted && c.inline.is_none() && c.content.raw.contains(marker)).map(|c| c.id.to_string()))
    }

    /// Commit build status (`INPROGRESS | SUCCESSFUL | FAILED | STOPPED`), keyed
    /// by the check name, so re-posting updates it. Returns the key.
    async fn upsert_check_run(&self, repo: &RepoRef, check: &CheckRun) -> Result<String> {
        let state = match (check.status.as_str(), check.conclusion.as_deref()) {
            ("queued" | "in_progress", _) => "INPROGRESS",
            (_, Some("success" | "neutral" | "skipped")) => "SUCCESSFUL",
            (_, Some("cancelled")) => "STOPPED",
            (_, Some(_)) => "FAILED",
            _ => "INPROGRESS",
        };
        let key = status_key(&check.name);
        let url = check.details_url.clone().unwrap_or_else(|| format!("https://bitbucket.org/{}", repo.full_name()));
        let body = json!({
            "key": key,
            "state": state,
            "name": check.name,
            "description": check.title.chars().take(255).collect::<String>(),
            "url": url,
        });
        let path = format!("{}/commit/{}/statuses/build", Self::repo_path(repo), crate::github::urlencode(&check.head_sha));
        let _: Value = self.json(Method::POST, &path, Some(&body)).await?;
        Ok(key)
    }

    /// Bitbucket has no reactions API: a no-op.
    async fn add_reaction(&self, _repo: &RepoRef, _target: &ReactionTarget, _content: &str) -> Result<()> {
        Ok(())
    }

    /// Bitbucket has no reactions API: always empty.
    async fn list_reactions(&self, _repo: &RepoRef, _target: &ReactionTarget) -> Result<Vec<Reaction>> {
        Ok(vec![])
    }

    /// Repositories the token can read (`role=member`).
    async fn list_installation_repos(&self) -> Result<Vec<InstallationRepo>> {
        let rs: Vec<BbRepo> = self.paginate("/repositories?role=member").await?;
        Ok(rs.into_iter().map(Self::to_repo).collect())
    }

    /// The user's explicit permission on the repository (`write` or `admin`).
    /// Needs a token with repository admin scope; without it, or when access
    /// comes only through a group, the answer is unknown.
    async fn user_can_write(&self, repo: &RepoRef, user_id: &str) -> Result<Option<bool>> {
        #[derive(Deserialize)]
        struct Perm {
            permission: String,
        }
        if user_id.is_empty() {
            return Ok(None);
        }
        let path = format!("{}/permissions-config/users/{}", Self::repo_path(repo), crate::github::urlencode(user_id));
        match self.json::<Perm>(Method::GET, &path, None).await {
            Ok(p) => Ok(Some(matches!(p.permission.as_str(), "write" | "admin"))),
            Err(MantisError::NotFound(_) | MantisError::Forbidden(_) | MantisError::Unauthorized(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn resolve_comment_threads(&self, repo: &RepoRef, number: u64, comment_ids: &[String]) -> Result<u64> {
        let mut n = 0;
        for id in comment_ids.iter().filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit())) {
            match self.json::<Value>(Method::POST, &format!("{}/comments/{id}/resolve", Self::pr(repo, number)), None).await {
                Ok(_) => n += 1,
                // Already resolved, or the comment is gone.
                Err(MantisError::Conflict(_) | MantisError::NotFound(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        let d = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-x\n+y\n\
                 diff --git a/old.txt b/old.txt\ndeleted file mode 100644\n--- a/old.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n";
        let parts = split_diff(d);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].0, "src/a.rs");
        assert!(parts[0].1.ends_with("+y\n"));
        assert_eq!(parts[1].0, "old.txt");
        assert_eq!(strip_userinfo("https://x-token-auth@bitbucket.org/ws/r.git"), "https://bitbucket.org/ws/r.git");
        assert_eq!(strip_userinfo("https://bitbucket.org/ws/r.git"), "https://bitbucket.org/ws/r.git");
        assert_eq!(status_key("MANTIS review"), "MANTIS-REVIEW");
        let p = BitbucketProvider::new("http://127.0.0.1:9/2.0/", "bb-secret").unwrap();
        assert_eq!(p.origin(), "http://127.0.0.1:9");
        assert!(!format!("{p:?}").contains("bb-secret"));
        assert!(BitbucketProvider::new("api.bitbucket.org", "t").is_err());
    }
}
