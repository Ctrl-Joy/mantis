use super::{http_client, net_err, GitHubApp, API_VERSION};
use crate::*;
use mantis_core::MantisError;
use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Clone)]
enum Auth {
    Installation {
        app: Arc<GitHubApp>,
        installation_id: i64,
    },
    /// Static token (personal access token / tests).
    Token(String),
    /// No credentials: public data only, at GitHub's anonymous rate limit.
    Anonymous,
}

/// GitHub REST implementation of [`ScmProvider`].
#[derive(Clone)]
pub struct GitHubProvider {
    api_base: String,
    http: reqwest::Client,
    auth: Auth,
    retry: super::RetryPolicy,
}

impl std::fmt::Debug for GitHubProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitHubProvider").field("api_base", &self.api_base).finish()
    }
}

const MAX_PAGES: u32 = 30;

/// A pull request's branch and the base repository's default branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullHead {
    /// `owner/name` the branch lives in (empty if the fork was deleted).
    pub head_repo: String,
    pub head_ref: String,
    pub head_sha: String,
    pub base_repo: String,
    pub default_branch: String,
}

/// One file to write in [`GitHubProvider::commit_files`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileWrite {
    pub path: String,
    /// Git file mode, `100644` or `100755`.
    pub mode: String,
    pub content: Vec<u8>,
}

impl GitHubProvider {
    pub fn for_installation(app: Arc<GitHubApp>, installation_id: i64) -> Self {
        let api_base = app.config().api_base.clone();
        let http = http_client(app.config().timeout_secs).expect("http client");
        let retry = app.config().retry;
        Self { api_base, http, auth: Auth::Installation { app, installation_id }, retry }
    }

    pub fn with_token(api_base: impl Into<String>, token: impl Into<String>) -> Result<Self> {
        Ok(Self { api_base: api_base.into(), http: http_client(30)?, auth: Auth::Token(token.into()), retry: Default::default() })
    }

    /// Read-only client for public repositories that have no installation:
    /// `token` (e.g. an operator's fine-grained PAT, for a higher rate limit) or anonymous.
    pub fn public_reader(api_base: impl Into<String>, token: Option<String>) -> Result<Self> {
        let auth = match token.filter(|t| !t.is_empty()) {
            Some(t) => Auth::Token(t),
            None => Auth::Anonymous,
        };
        Ok(Self { api_base: api_base.into(), http: http_client(30)?, auth, retry: Default::default() })
    }

    /// `GET path` as JSON (for API calls without a typed helper).
    pub async fn get_value(&self, path: &str) -> Result<Value> {
        self.json(Method::GET, path, None).await
    }

    /// Override rate-limit waits / retries / write spacing.
    pub fn with_retry_policy(mut self, retry: super::RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// Write-spacing key: one per installation (or token).
    fn gate_key(&self) -> String {
        match &self.auth {
            Auth::Installation { installation_id, .. } => format!("{}#installation:{installation_id}", self.api_base),
            Auth::Token(t) => {
                use sha2::{Digest, Sha256};
                format!("{}#token:{}", self.api_base, hex::encode(&Sha256::digest(t.as_bytes())[..6]))
            }
            Auth::Anonymous => format!("{}#anonymous", self.api_base),
        }
    }

    async fn token(&self) -> Result<Option<String>> {
        match &self.auth {
            Auth::Installation { app, installation_id } => app.installation_token(*installation_id).await.map(Some),
            Auth::Token(t) => Ok(Some(t.clone())),
            Auth::Anonymous => Ok(None),
        }
    }

    async fn send(&self, method: Method, path: &str, body: Option<&Value>, accept: &str) -> Result<reqwest::Response> {
        let url = if path.starts_with("http") { path.to_string() } else { format!("{}{}", self.api_base, path) };
        let mut req = self.http.request(method.clone(), url).header("Accept", accept).header("X-GitHub-Api-Version", API_VERSION);
        if let Some(t) = self.token().await? {
            req = req.bearer_auth(t);
        }
        if let Some(b) = body {
            req = req.json(b);
        }
        match super::ratelimit::send(req, &method, &self.gate_key(), &self.retry).await {
            Err(MantisError::Unauthorized(m)) => {
                if let Auth::Installation { app, installation_id } = &self.auth {
                    app.invalidate(*installation_id).await;
                }
                Err(MantisError::Unauthorized(m))
            }
            other => other,
        }
    }

    /// GraphQL endpoint for `api_base` (`https://api.github.com/graphql`, or
    /// `https://<ghes>/api/graphql` for GitHub Enterprise Server).
    pub fn graphql_url(&self) -> String {
        match self.api_base.trim_end_matches('/').strip_suffix("/api/v3") {
            Some(host) => format!("{host}/api/graphql"),
            None => format!("{}/graphql", self.api_base.trim_end_matches('/')),
        }
    }

    /// Run a GraphQL query/mutation; GraphQL-level `errors` become an error.
    pub async fn graphql(&self, query: &str, variables: Value) -> Result<Value> {
        let body = serde_json::json!({ "query": query, "variables": variables });
        let v: Value = self
            .send(Method::POST, &self.graphql_url(), Some(&body), "application/vnd.github+json")
            .await?
            .json()
            .await
            .map_err(net_err)?;
        if let Some(errors) = v.get("errors").and_then(Value::as_array).filter(|e| !e.is_empty()) {
            let msg: Vec<&str> = errors.iter().filter_map(|e| e["message"].as_str()).collect();
            return Err(MantisError::Integration(format!("github graphql: {}", msg.join("; "))));
        }
        Ok(v["data"].clone())
    }

    /// All review threads of a PR: `(thread node id, resolved?, REST ids of its comments)`.
    pub async fn review_threads(&self, repo: &RepoRef, number: u64) -> Result<Vec<ReviewThread>> {
        const Q: &str = "query($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      reviewThreads(first: 100, after: $after) {
        pageInfo { hasNextPage endCursor }
        nodes { id isResolved comments(first: 1) { nodes { databaseId } } }
      }
    }
  }
}";
        let mut out = Vec::new();
        let mut after: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let data =
                self.graphql(Q, serde_json::json!({"owner": repo.owner, "name": repo.name, "number": number, "after": after})).await?;
            let threads = &data["repository"]["pullRequest"]["reviewThreads"];
            for n in threads["nodes"].as_array().into_iter().flatten() {
                out.push(ReviewThread {
                    id: n["id"].as_str().unwrap_or_default().to_string(),
                    is_resolved: n["isResolved"].as_bool().unwrap_or(false),
                    first_comment_id: n["comments"]["nodes"][0]["databaseId"].as_i64().map(|i| i.to_string()),
                });
            }
            if threads["pageInfo"]["hasNextPage"].as_bool() != Some(true) {
                break;
            }
            after = threads["pageInfo"]["endCursor"].as_str().map(str::to_string);
        }
        Ok(out)
    }

    pub async fn resolve_review_thread(&self, thread_id: &str) -> Result<()> {
        const M: &str = "mutation($id: ID!) { resolveReviewThread(input: {threadId: $id}) { thread { id isResolved } } }";
        self.graphql(M, serde_json::json!({"id": thread_id})).await?;
        Ok(())
    }

    async fn json<T: serde::de::DeserializeOwned>(&self, method: Method, path: &str, body: Option<&Value>) -> Result<T> {
        self.send(method, path, body, "application/vnd.github+json").await?.json().await.map_err(net_err)
    }

    async fn paginate<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<Vec<T>> {
        let sep = if path.contains('?') { '&' } else { '?' };
        let mut out = Vec::new();
        for page in 1..=MAX_PAGES {
            let items: Vec<T> = self.json(Method::GET, &format!("{path}{sep}per_page=100&page={page}"), None).await?;
            let n = items.len();
            out.extend(items);
            if n < 100 {
                break;
            }
        }
        Ok(out)
    }

    /// Open pull requests: `(number, head sha, draft)`.
    pub async fn list_open_pulls(&self, repo: &RepoRef) -> Result<Vec<OpenPull>> {
        #[derive(Deserialize)]
        struct P {
            number: u64,
            draft: Option<bool>,
            head: H,
        }
        #[derive(Deserialize)]
        struct H {
            sha: String,
        }
        let items: Vec<P> = self.paginate(&format!("{}/pulls?state=open", Self::repo_path(repo))).await?;
        Ok(items.into_iter().map(|p| OpenPull { number: p.number, head_sha: p.head.sha, draft: p.draft.unwrap_or(false) }).collect())
    }

    /// Where a pull request's branch lives and the base repository's default
    /// branch, for deciding whether MANTIS may push to it.
    pub async fn pull_head(&self, repo: &RepoRef, number: u64) -> Result<PullHead> {
        #[derive(Deserialize)]
        struct R {
            full_name: String,
            #[serde(default)]
            default_branch: String,
        }
        #[derive(Deserialize)]
        struct End {
            #[serde(rename = "ref")]
            ref_name: String,
            sha: String,
            /// `null` when the fork was deleted.
            repo: Option<R>,
        }
        #[derive(Deserialize)]
        struct P {
            head: End,
            base: End,
        }
        let p: P = self.json(Method::GET, &format!("{}/pulls/{number}", Self::repo_path(repo)), None).await?;
        Ok(PullHead {
            head_repo: p.head.repo.map(|r| r.full_name).unwrap_or_default(),
            head_ref: p.head.ref_name,
            head_sha: p.head.sha,
            base_repo: p.base.repo.as_ref().map(|r| r.full_name.clone()).unwrap_or_else(|| repo.full_name()),
            default_branch: p.base.repo.map(|r| r.default_branch).unwrap_or_default(),
        })
    }

    /// Commit `files` on top of `parent` and move `branch` to it, without
    /// force: if the branch has moved since `parent`, GitHub refuses (422,
    /// `Invalid`) and nothing changes. Uses the Git Data API (blobs, tree,
    /// commit, ref), so it needs the *Contents: write* permission; without it
    /// GitHub answers 403/404 (`Forbidden` / `NotFound`). Returns the new sha.
    pub async fn commit_files(&self, repo: &RepoRef, branch: &str, parent: &str, files: &[FileWrite], message: &str) -> Result<String> {
        use base64::Engine;
        #[derive(Deserialize)]
        struct Sha {
            sha: String,
        }
        #[derive(Deserialize)]
        struct Commit {
            tree: Sha,
        }
        let base = Self::repo_path(repo);
        let parent_commit: Commit = self.json(Method::GET, &format!("{base}/git/commits/{parent}"), None).await?;
        let mut entries = Vec::new();
        for f in files {
            let blob: Sha = self
                .json(
                    Method::POST,
                    &format!("{base}/git/blobs"),
                    Some(&json!({"content": base64::engine::general_purpose::STANDARD.encode(&f.content), "encoding": "base64"})),
                )
                .await?;
            entries.push(json!({"path": f.path, "mode": f.mode, "type": "blob", "sha": blob.sha}));
        }
        let tree: Sha = self
            .json(Method::POST, &format!("{base}/git/trees"), Some(&json!({"base_tree": parent_commit.tree.sha, "tree": entries})))
            .await?;
        let commit: Sha = self
            .json(Method::POST, &format!("{base}/git/commits"), Some(&json!({"message": message, "tree": tree.sha, "parents": [parent]})))
            .await?;
        let _: Value = self
            .json(
                Method::PATCH,
                &format!("{base}/git/refs/heads/{}", branch.split('/').map(super::urlencode).collect::<Vec<_>>().join("/")),
                Some(&json!({"sha": commit.sha, "force": false})),
            )
            .await?;
        Ok(commit.sha)
    }

    fn repo_path(repo: &RepoRef) -> String {
        format!("/repos/{}/{}", super::urlencode(&repo.owner), super::urlencode(&repo.name))
    }

    async fn map_comment_ids(&self, repo: &RepoRef, number: u64, review_id: &str) -> Result<Vec<(String, String)>> {
        #[derive(Deserialize)]
        struct C {
            id: i64,
            body: String,
        }
        let comments: Vec<C> = self.paginate(&format!("{}/pulls/{number}/reviews/{review_id}/comments", Self::repo_path(repo))).await?;
        Ok(comments.into_iter().filter_map(|c| extract_fingerprint(&c.body).map(|fp| (fp, c.id.to_string()))).collect())
    }
}

/// Pull the fingerprint out of `<!-- mantis:finding:<fp> -->`.
/// An open pull request (catch-up reconciliation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPull {
    pub number: u64,
    pub head_sha: String,
    pub draft: bool,
}

/// A pull-request review thread (GraphQL).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewThread {
    pub id: String,
    pub is_resolved: bool,
    /// REST id of the comment that opened the thread.
    pub first_comment_id: Option<String>,
}

pub fn extract_fingerprint(body: &str) -> Option<String> {
    let start = body.find("<!-- mantis:finding:")? + "<!-- mantis:finding:".len();
    let end = body[start..].find(" -->")? + start;
    Some(body[start..end].to_string())
}

#[derive(Deserialize)]
struct GhUser {
    login: String,
}
#[derive(Deserialize)]
struct GhRef {
    #[serde(rename = "ref")]
    ref_name: String,
    sha: String,
}
#[derive(Deserialize)]
struct GhLabel {
    name: String,
}
#[derive(Deserialize)]
struct GhPull {
    number: u64,
    title: String,
    body: Option<String>,
    user: GhUser,
    state: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    merged: bool,
    base: GhRef,
    head: GhRef,
    html_url: String,
    #[serde(default)]
    labels: Vec<GhLabel>,
    #[serde(default)]
    additions: u32,
    #[serde(default)]
    deletions: u32,
    #[serde(default)]
    changed_files: u32,
    created_at: Option<chrono::DateTime<chrono::Utc>>,
    merged_at: Option<chrono::DateTime<chrono::Utc>>,
    closed_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[async_trait]
impl ScmProvider for GitHubProvider {
    fn name(&self) -> &'static str {
        "github"
    }

    async fn get_pull_request(&self, repo: &RepoRef, number: u64) -> Result<PrMetadata> {
        let p: GhPull = self.json(Method::GET, &format!("{}/pulls/{number}", Self::repo_path(repo)), None).await?;
        Ok(PrMetadata {
            number: p.number,
            title: p.title,
            body: p.body.unwrap_or_default(),
            author: p.user.login,
            state: if p.merged || p.merged_at.is_some() { "merged".into() } else { p.state },
            draft: p.draft,
            merged: p.merged || p.merged_at.is_some(),
            base_ref: p.base.ref_name,
            base_sha: p.base.sha,
            head_repo: None,
            head_ref: p.head.ref_name,
            head_sha: p.head.sha,
            url: p.html_url,
            labels: p.labels.into_iter().map(|l| l.name).collect(),
            additions: p.additions,
            deletions: p.deletions,
            changed_files: p.changed_files,
            created_at: p.created_at,
            merged_at: p.merged_at,
            closed_at: p.closed_at,
        })
    }

    async fn list_pr_files(&self, repo: &RepoRef, number: u64) -> Result<Vec<PrFile>> {
        #[derive(Deserialize)]
        struct F {
            filename: String,
            previous_filename: Option<String>,
            status: String,
            additions: u32,
            deletions: u32,
            patch: Option<String>,
        }
        let files: Vec<F> = self.paginate(&format!("{}/pulls/{number}/files", Self::repo_path(repo))).await?;
        Ok(files
            .into_iter()
            .map(|f| PrFile {
                path: f.filename,
                previous_path: f.previous_filename,
                status: f.status,
                additions: f.additions,
                deletions: f.deletions,
                patch: f.patch,
            })
            .collect())
    }

    async fn get_pr_diff(&self, repo: &RepoRef, number: u64) -> Result<String> {
        self.send(Method::GET, &format!("{}/pulls/{number}", Self::repo_path(repo)), None, "application/vnd.github.v3.diff")
            .await?
            .text()
            .await
            .map_err(net_err)
    }

    async fn post_review(&self, repo: &RepoRef, number: u64, review: &ReviewPost) -> Result<PostedReview> {
        #[derive(Deserialize)]
        struct R {
            id: i64,
        }
        let comments: Vec<Value> = review
            .comments
            .iter()
            .map(|c| {
                let mut v = json!({"path": c.path, "line": c.line, "side": "RIGHT", "body": c.body});
                if let Some(s) = c.start_line {
                    v["start_line"] = json!(s);
                    v["start_side"] = json!("RIGHT");
                }
                v
            })
            .collect();
        let path = format!("{}/pulls/{number}/reviews", Self::repo_path(repo));
        let body = json!({"commit_id": review.commit_sha, "body": review.body, "event": "COMMENT", "comments": comments});
        let posted: R = match self.json(Method::POST, &path, Some(&body)).await {
            Ok(r) => r,
            // GitHub rejects the whole review when any anchor is invalid (stale diff):
            // fall back to a body-only review that lists the comments.
            Err(MantisError::Invalid(msg)) if !review.comments.is_empty() => {
                tracing::warn!(%msg, "github rejected inline comments; posting body-only review");
                let mut text = review.body.clone();
                text.push_str("\n\n<details><summary>Inline comments (could not be anchored to the current diff)</summary>\n\n");
                for c in &review.comments {
                    text.push_str(&format!("#### `{}:{}`\n\n{}\n\n", c.path, c.line, c.body));
                }
                text.push_str("</details>");
                let body = json!({"commit_id": review.commit_sha, "body": text, "event": "COMMENT"});
                let r: R = self.json(Method::POST, &path, Some(&body)).await?;
                return Ok(PostedReview { review_id: r.id.to_string(), comment_ids: vec![] });
            }
            Err(e) => return Err(e),
        };
        let review_id = posted.id.to_string();
        let comment_ids = if review.comments.is_empty() {
            vec![]
        } else {
            self.map_comment_ids(repo, number, &review_id).await.unwrap_or_else(|e| {
                tracing::warn!(error = %e, "could not map posted review comment ids");
                vec![]
            })
        };
        Ok(PostedReview { review_id, comment_ids })
    }

    async fn upsert_issue_comment(&self, repo: &RepoRef, number: u64, existing_id: Option<&str>, body: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct C {
            id: i64,
        }
        let payload = json!({"body": body});
        if let Some(id) = existing_id {
            match self.json::<C>(Method::PATCH, &format!("{}/issues/comments/{id}", Self::repo_path(repo)), Some(&payload)).await {
                Ok(c) => return Ok(c.id.to_string()),
                Err(MantisError::NotFound(_)) => {} // deleted by a user: recreate
                Err(e) => return Err(e),
            }
        }
        let c: C = self.json(Method::POST, &format!("{}/issues/{number}/comments", Self::repo_path(repo)), Some(&payload)).await?;
        Ok(c.id.to_string())
    }

    async fn find_issue_comment(&self, repo: &RepoRef, number: u64, marker: &str) -> Result<Option<String>> {
        #[derive(Deserialize)]
        struct C {
            id: i64,
            body: Option<String>,
        }
        let comments: Vec<C> = self.paginate(&format!("{}/issues/{number}/comments", Self::repo_path(repo))).await?;
        Ok(comments.into_iter().find(|c| c.body.as_deref().is_some_and(|b| b.contains(marker))).map(|c| c.id.to_string()))
    }

    async fn upsert_check_run(&self, repo: &RepoRef, check: &CheckRun) -> Result<String> {
        #[derive(Deserialize)]
        struct C {
            id: i64,
        }
        let mut body = json!({
            "name": check.name,
            "status": check.status,
            "output": {"title": check.title, "summary": truncate_utf8(&check.summary, 65_000)},
        });
        if let Some(c) = &check.conclusion {
            body["conclusion"] = json!(c);
        }
        if let Some(u) = &check.details_url {
            body["details_url"] = json!(u);
        }
        let c: C = match &check.id {
            Some(id) => self.json(Method::PATCH, &format!("{}/check-runs/{id}", Self::repo_path(repo)), Some(&body)).await?,
            None => {
                body["head_sha"] = json!(check.head_sha);
                self.json(Method::POST, &format!("{}/check-runs", Self::repo_path(repo)), Some(&body)).await?
            }
        };
        Ok(c.id.to_string())
    }

    async fn add_reaction(&self, repo: &RepoRef, target: &ReactionTarget, content: &str) -> Result<()> {
        let path = reaction_path(repo, target);
        let _: Value = self.json(Method::POST, &path, Some(&json!({"content": content}))).await?;
        Ok(())
    }

    async fn list_reactions(&self, repo: &RepoRef, target: &ReactionTarget) -> Result<Vec<Reaction>> {
        #[derive(Deserialize)]
        struct R {
            user: GhUser,
            content: String,
        }
        let rs: Vec<R> = self.paginate(&reaction_path(repo, target)).await?;
        Ok(rs.into_iter().map(|r| Reaction { user: r.user.login, content: r.content }).collect())
    }

    /// Thread resolution exists only in GitHub's GraphQL API.
    /// `user_id` is the GitHub login. Asks the collaborator-permission API:
    /// `author_association` says MEMBER/COLLABORATOR for read- and triage-only
    /// users too, so it cannot authorize changes. Write, maintain and admin
    /// (or a custom role based on them) count; read, triage and none do not.
    async fn user_can_write(&self, repo: &RepoRef, user_id: &str) -> Result<Option<bool>> {
        #[derive(Deserialize)]
        struct Perm {
            #[serde(default)]
            permission: String,
            #[serde(default)]
            role_name: Option<String>,
        }
        let login = user_id.trim();
        if login.is_empty() || !login.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '[' || c == ']') {
            return Ok(None);
        }
        let path = format!("{}/collaborators/{}/permission", Self::repo_path(repo), super::urlencode(login));
        match self.json::<Perm>(Method::GET, &path, None).await {
            // `role_name` is the precise role (`write`, `maintain`, `triage`...); older
            // servers only send `permission`, where maintain shows as `write`.
            Ok(p) => Ok(Some(match p.role_name.as_deref().filter(|r| !r.is_empty()) {
                Some(role) => matches!(role, "admin" | "maintain" | "write"),
                None => matches!(p.permission.as_str(), "admin" | "write"),
            })),
            Err(MantisError::NotFound(_)) => Ok(Some(false)),
            Err(MantisError::Forbidden(_) | MantisError::Unauthorized(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn resolve_comment_threads(&self, repo: &RepoRef, number: u64, comment_ids: &[String]) -> Result<u64> {
        if comment_ids.is_empty() {
            return Ok(0);
        }
        let mut n = 0;
        for t in self.review_threads(repo, number).await? {
            if !t.is_resolved && t.first_comment_id.as_ref().is_some_and(|c| comment_ids.contains(c)) {
                self.resolve_review_thread(&t.id).await?;
                n += 1;
            }
        }
        Ok(n)
    }

    async fn list_installation_repos(&self) -> Result<Vec<InstallationRepo>> {
        #[derive(Deserialize)]
        struct Owner {
            login: String,
        }
        #[derive(Deserialize)]
        struct Repo {
            id: i64,
            name: String,
            owner: Owner,
            private: bool,
            default_branch: Option<String>,
            clone_url: String,
        }
        #[derive(Deserialize)]
        struct Page {
            repositories: Vec<Repo>,
        }
        let mut out = Vec::new();
        for page in 1..=MAX_PAGES {
            let p: Page = self.json(Method::GET, &format!("/installation/repositories?per_page=100&page={page}"), None).await?;
            let n = p.repositories.len();
            out.extend(p.repositories.into_iter().map(|r| InstallationRepo {
                external_id: r.id.to_string(),
                owner: r.owner.login,
                name: r.name,
                private: r.private,
                default_branch: r.default_branch.unwrap_or_else(|| "main".into()),
                clone_url: r.clone_url,
            }));
            if n < 100 {
                break;
            }
        }
        Ok(out)
    }
}

fn reaction_path(repo: &RepoRef, target: &ReactionTarget) -> String {
    let base = GitHubProvider::repo_path(repo);
    match target {
        ReactionTarget::Issue(n) => format!("{base}/issues/{n}/reactions"),
        ReactionTarget::IssueComment(id) => format!("{base}/issues/comments/{id}/reactions"),
        ReactionTarget::ReviewComment(id) => format!("{base}/pulls/comments/{id}/reactions"),
    }
}

fn truncate_utf8(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}
