//! GitLab (gitlab.com and self-managed), REST API v4.
//!
//! * Auth: a personal, project or group access token in `PRIVATE-TOKEN`.
//! * Merge requests map onto [`ScmProvider`]'s pull requests by `iid`.
//! * The summary is an MR note (found by [`crate::render::SUMMARY_MARKER`] and
//!   updated in place); inline comments are discussions with a text
//!   `position` built from the MR diff version (`base_sha`/`start_sha`/`head_sha`).
//! * Check runs become commit statuses; reactions are award emoji.
//!
//! GitLab's award-emoji endpoints are scoped to a merge request, so comment
//! ids returned by this provider (and accepted in [`ReactionTarget`]) are
//! note references `"<mr_iid>:<note_id>"` (see [`note_ref`]).

pub mod webhook;

use crate::ratelimit::{self, RetryPolicy, Vendor};
use crate::*;
use mantis_core::MantisError;
use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Value};

pub const DEFAULT_URL: &str = "https://gitlab.com";
const MAX_PAGES: u32 = 50;
const PER_PAGE: usize = 100;

/// GitLab access level of the Developer role (push access).
const DEVELOPER_ACCESS: u32 = 30;

fn error_from_parts(status: u16, text: &str) -> MantisError {
    ratelimit::map_status("gitlab", status, text)
}

fn net_err(e: reqwest::Error) -> MantisError {
    if e.is_timeout() {
        MantisError::Timeout(format!("gitlab request: {e}"))
    } else {
        MantisError::Integration(format!("gitlab request: {e}"))
    }
}

const VENDOR: Vendor = Vendor { name: "gitlab", error_from_parts, net_err };

/// `"<mr_iid>:<note_id>"`: how this provider names a note.
pub fn note_ref(iid: u64, note_id: i64) -> String {
    format!("{iid}:{note_id}")
}

/// Parse [`note_ref`]; a bare note id is accepted when `iid` is known.
pub fn parse_note_ref(s: &str, iid: Option<u64>) -> Option<(u64, i64)> {
    match s.split_once(':') {
        Some((i, n)) => Some((i.trim().parse().ok()?, n.trim().parse().ok()?)),
        None => Some((iid?, s.trim().parse().ok()?)),
    }
}

/// GitLab REST implementation of [`ScmProvider`].
#[derive(Clone)]
pub struct GitLabProvider {
    /// Web base, e.g. `https://gitlab.com` (clone URLs are derived from it).
    base: String,
    /// `<base>/api/v4`.
    api: String,
    http: reqwest::Client,
    token: String,
    retry: RetryPolicy,
    /// The token's own user id (`GET /user`), looked up once: only notes it wrote
    /// are trusted as MANTIS's own when a post is retried.
    bot: std::sync::Arc<tokio::sync::OnceCell<Option<String>>>,
}

impl std::fmt::Debug for GitLabProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitLabProvider").field("base", &self.base).field("token", &"<redacted>").finish()
    }
}

#[derive(Deserialize)]
struct GlUser {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    username: String,
}

#[derive(Deserialize, Default)]
struct DiffRefs {
    base_sha: Option<String>,
    head_sha: Option<String>,
    start_sha: Option<String>,
}

#[derive(Deserialize)]
struct GlMr {
    iid: u64,
    title: String,
    description: Option<String>,
    author: GlUser,
    /// opened | closed | locked | merged
    state: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    work_in_progress: bool,
    source_branch: String,
    target_branch: String,
    sha: Option<String>,
    #[serde(default)]
    diff_refs: Option<DiffRefs>,
    web_url: String,
    #[serde(default)]
    labels: Vec<String>,
    /// A string ("12", or "1000+").
    changes_count: Option<String>,
    created_at: Option<chrono::DateTime<chrono::Utc>>,
    merged_at: Option<chrono::DateTime<chrono::Utc>>,
    closed_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Deserialize)]
struct GlDiff {
    old_path: String,
    new_path: String,
    #[serde(default)]
    diff: String,
    #[serde(default)]
    new_file: bool,
    #[serde(default)]
    renamed_file: bool,
    #[serde(default)]
    deleted_file: bool,
}

#[derive(Deserialize)]
struct GlNote {
    id: i64,
    #[serde(default)]
    body: String,
    #[serde(default)]
    system: bool,
    #[serde(default)]
    author: Option<GlUser>,
}

#[derive(Deserialize)]
struct GlDiscussionNote {
    id: i64,
    #[serde(default)]
    resolvable: bool,
    #[serde(default)]
    resolved: bool,
}

#[derive(Deserialize)]
struct GlDiscussion {
    id: String,
    #[serde(default)]
    notes: Vec<GlDiscussionNote>,
}

#[derive(Deserialize)]
struct GlVersion {
    head_commit_sha: String,
    base_commit_sha: String,
    start_commit_sha: String,
}

#[derive(Deserialize)]
struct GlNamespace {
    full_path: String,
}

#[derive(Deserialize)]
struct GlProject {
    id: i64,
    path: String,
    namespace: GlNamespace,
    #[serde(default)]
    visibility: Option<String>,
    default_branch: Option<String>,
}

/// Count `+`/`-` lines of a unified diff body (headers excluded).
pub(crate) fn count_lines(diff: &str) -> (u32, u32) {
    let (mut a, mut d) = (0, 0);
    for l in diff.lines() {
        if l.starts_with("+++") || l.starts_with("---") {
            continue;
        }
        if l.starts_with('+') {
            a += 1;
        } else if l.starts_with('-') {
            d += 1;
        }
    }
    (a, d)
}

fn truncate_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

impl GitLabProvider {
    /// `base_url` is the instance root (`https://gitlab.com`, `https://gitlab.example.com`);
    /// a trailing `/api/v4` is accepted too.
    pub fn new(base_url: impl AsRef<str>, token: impl Into<String>) -> Result<Self> {
        let base = base_url.as_ref().trim().trim_end_matches('/');
        let base = base.strip_suffix("/api/v4").unwrap_or(base).to_string();
        crate::require_secure_url(&base, "GitLab URL")?;
        let token = token.into();
        if token.trim().is_empty() {
            return Err(MantisError::Invalid("GitLab access token is empty".into()));
        }
        // The token travels in a custom header, which reqwest would keep on a
        // cross-origin redirect: never follow redirects with it.
        let http = reqwest::Client::builder()
            .user_agent(crate::github::USER_AGENT)
            .timeout(std::time::Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| MantisError::Integration(format!("http client: {e}")))?;
        Ok(Self { api: format!("{base}/api/v4"), base, http, token, retry: RetryPolicy::default(), bot: Default::default() })
    }

    /// Override rate-limit waits / retries / write spacing.
    pub fn with_retry_policy(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    pub fn base_url(&self) -> &str {
        &self.base
    }

    /// HTTPS clone URL on the configured instance (credential-free).
    pub fn clone_url(&self, repo: &RepoRef) -> String {
        format!("{}/{}/{}.git", self.base, repo.owner, repo.name)
    }

    /// `/projects/<url-encoded namespace/path>` (nested groups allowed in `owner`).
    fn project(repo: &RepoRef) -> String {
        format!("/projects/{}", crate::github::urlencode(&repo.full_name()))
    }

    fn mr(repo: &RepoRef, iid: u64) -> String {
        format!("{}/merge_requests/{iid}", Self::project(repo))
    }

    async fn send(&self, method: Method, path: &str, body: Option<&Value>, accept: &str) -> Result<reqwest::Response> {
        let url = format!("{}{}", self.api, path);
        let mut req = self.http.request(method.clone(), url).header("PRIVATE-TOKEN", &self.token).header("Accept", accept);
        if let Some(b) = body {
            req = req.json(b);
        }
        ratelimit::send(req, &method, &ratelimit::token_gate_key(&self.api, &self.token), &self.retry, &VENDOR).await
    }

    async fn json<T: serde::de::DeserializeOwned>(&self, method: Method, path: &str, body: Option<&Value>) -> Result<T> {
        self.send(method, path, body, "application/json").await?.json().await.map_err(net_err)
    }

    /// Offset pagination: follows `X-Next-Page`, falling back to "a short page ends it".
    /// The token's user id, or `None` if it cannot be read (then no earlier
    /// note is trusted, and a retry may post a duplicate rather than skip).
    async fn bot_id(&self) -> Option<String> {
        self.bot
            .get_or_init(|| async {
                match self.json::<GlUser>(Method::GET, "/user", None).await {
                    Ok(u) if u.id > 0 => Some(u.id.to_string()),
                    Ok(_) => None,
                    Err(e) => {
                        tracing::warn!(error = %e, "gitlab: cannot read the token's user; earlier notes will not be reused");
                        None
                    }
                }
            })
            .await
            .clone()
    }

    async fn paginate<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<Vec<T>> {
        let sep = if path.contains('?') { '&' } else { '?' };
        let mut out = Vec::new();
        let mut page = 1u32;
        for _ in 0..MAX_PAGES {
            let resp = self.send(Method::GET, &format!("{path}{sep}per_page={PER_PAGE}&page={page}"), None, "application/json").await?;
            let next = resp.headers().get("x-next-page").and_then(|v| v.to_str().ok()).map(|s| s.trim().to_string());
            let items: Vec<T> = resp.json().await.map_err(net_err)?;
            let n = items.len();
            out.extend(items);
            match next {
                Some(s) if s.is_empty() => break,
                Some(s) => match s.parse::<u32>() {
                    Ok(p) if p > page => page = p,
                    _ => break,
                },
                None if n < PER_PAGE => break,
                None => page += 1,
            }
        }
        Ok(out)
    }

    /// Project metadata, as an [`InstallationRepo`] (validates token access).
    pub async fn get_repository(&self, repo: &RepoRef) -> Result<InstallationRepo> {
        let p: GlProject = self.json(Method::GET, &Self::project(repo), None).await?;
        Ok(self.project_to_repo(p))
    }

    fn project_to_repo(&self, p: GlProject) -> InstallationRepo {
        let r = RepoRef::new(p.namespace.full_path, p.path);
        InstallationRepo {
            external_id: p.id.to_string(),
            clone_url: self.clone_url(&r),
            owner: r.owner,
            name: r.name,
            private: p.visibility.as_deref() != Some("public"),
            default_branch: p.default_branch.unwrap_or_else(|| "main".into()),
        }
    }

    /// (base, start, head) for positions on `head_sha`: the MR diff version
    /// whose head matches, else the MR's current `diff_refs`.
    async fn diff_refs_for(&self, repo: &RepoRef, iid: u64, head_sha: &str) -> Result<(String, String, String)> {
        if let Ok(versions) = self.paginate::<GlVersion>(&format!("{}/versions", Self::mr(repo, iid))).await {
            if let Some(v) = versions.into_iter().find(|v| v.head_commit_sha == head_sha) {
                return Ok((v.base_commit_sha, v.start_commit_sha, v.head_commit_sha));
            }
        }
        let mr: GlMr = self.json(Method::GET, &Self::mr(repo, iid), None).await?;
        let d = mr.diff_refs.unwrap_or_default();
        match (d.base_sha, d.start_sha, d.head_sha) {
            // Positions on another head would put old line numbers on new code.
            (Some(b), Some(s), Some(h)) if h == head_sha => Ok((b, s, h)),
            (Some(_), Some(_), Some(h)) => {
                Err(MantisError::Invalid(format!("gitlab: merge request !{iid} moved to {h}; reviewed {head_sha} has no diff version")))
            }
            _ => Err(MantisError::Invalid(format!("gitlab: merge request !{iid} has no diff refs yet"))),
        }
    }

    /// Discussion payload for one inline comment (exposed for tests and tooling).
    pub fn discussion_payload(c: &InlineComment, base_sha: &str, start_sha: &str, head_sha: &str) -> Value {
        json!({
            "body": c.body,
            "position": {
                "position_type": "text",
                "base_sha": base_sha,
                "start_sha": start_sha,
                "head_sha": head_sha,
                "old_path": c.path,
                "new_path": c.path,
                "new_line": c.line,
            }
        })
    }

    async fn create_note(&self, repo: &RepoRef, iid: u64, body: &str) -> Result<i64> {
        let n: GlNote = self.json(Method::POST, &format!("{}/notes", Self::mr(repo, iid)), Some(&json!({"body": body}))).await?;
        Ok(n.id)
    }

    /// Resolve (or unresolve) one MR discussion.
    pub async fn resolve_discussion(&self, repo: &RepoRef, iid: u64, discussion_id: &str, resolved: bool) -> Result<()> {
        let path = format!("{}/discussions/{}?resolved={resolved}", Self::mr(repo, iid), crate::github::urlencode(discussion_id));
        let _: Value = self.json(Method::PUT, &path, None).await?;
        Ok(())
    }

    fn award_path(repo: &RepoRef, target: &ReactionTarget) -> Result<String> {
        match target {
            ReactionTarget::Issue(n) => Ok(format!("{}/award_emoji", Self::mr(repo, *n))),
            ReactionTarget::IssueComment(id) | ReactionTarget::ReviewComment(id) => {
                let (iid, note) = parse_note_ref(id, None)
                    .ok_or_else(|| MantisError::Invalid(format!("gitlab comment ids are '<mr_iid>:<note_id>', got '{id}'")))?;
                Ok(format!("{}/notes/{note}/award_emoji", Self::mr(repo, iid)))
            }
        }
    }
}

/// GitHub reaction content ↔ GitLab award emoji name.
fn emoji_name(content: &str) -> &str {
    match content {
        "+1" => "thumbsup",
        "-1" => "thumbsdown",
        "laugh" => "laughing",
        "hooray" => "tada",
        other => other,
    }
}

fn reaction_content(name: &str) -> String {
    match name {
        "thumbsup" => "+1".into(),
        "thumbsdown" => "-1".into(),
        "laughing" => "laugh".into(),
        "tada" => "hooray".into(),
        other => other.into(),
    }
}

#[async_trait]
impl ScmProvider for GitLabProvider {
    fn name(&self) -> &'static str {
        "gitlab"
    }

    async fn get_pull_request(&self, repo: &RepoRef, number: u64) -> Result<PrMetadata> {
        let m: GlMr = self.json(Method::GET, &Self::mr(repo, number), None).await?;
        let d = m.diff_refs.unwrap_or_default();
        let merged = m.state == "merged";
        let state = match m.state.as_str() {
            "merged" => "merged",
            "closed" => "closed",
            _ => "open",
        };
        Ok(PrMetadata {
            number: m.iid,
            title: m.title,
            body: m.description.unwrap_or_default(),
            author: m.author.username,
            state: state.into(),
            draft: m.draft || m.work_in_progress,
            merged,
            base_ref: m.target_branch,
            base_sha: d.base_sha.unwrap_or_default(),
            head_repo: None,
            head_ref: m.source_branch,
            head_sha: d.head_sha.or(m.sha).unwrap_or_default(),
            url: m.web_url,
            labels: m.labels,
            additions: 0,
            deletions: 0,
            changed_files: m.changes_count.as_deref().and_then(|c| c.trim_end_matches('+').parse().ok()).unwrap_or(0),
            created_at: m.created_at,
            merged_at: m.merged_at,
            closed_at: m.closed_at,
        })
    }

    async fn list_pr_files(&self, repo: &RepoRef, number: u64) -> Result<Vec<PrFile>> {
        let diffs: Vec<GlDiff> = match self.paginate(&format!("{}/diffs", Self::mr(repo, number))).await {
            Ok(d) => d,
            // GitLab < 15.7: the (deprecated) /changes endpoint.
            Err(MantisError::NotFound(_)) => {
                #[derive(Deserialize)]
                struct Changes {
                    changes: Vec<GlDiff>,
                }
                let c: Changes = self.json(Method::GET, &format!("{}/changes", Self::mr(repo, number)), None).await?;
                c.changes
            }
            Err(e) => return Err(e),
        };
        Ok(diffs
            .into_iter()
            .map(|d| {
                let (additions, deletions) = count_lines(&d.diff);
                let status = if d.new_file {
                    "added"
                } else if d.deleted_file {
                    "removed"
                } else if d.renamed_file {
                    "renamed"
                } else {
                    "modified"
                };
                PrFile {
                    previous_path: d.renamed_file.then(|| d.old_path.clone()),
                    path: if d.deleted_file { d.old_path } else { d.new_path },
                    status: status.into(),
                    additions,
                    deletions,
                    patch: (!d.diff.is_empty()).then_some(d.diff),
                }
            })
            .collect())
    }

    async fn get_pr_diff(&self, repo: &RepoRef, number: u64) -> Result<String> {
        match self.send(Method::GET, &format!("{}/raw_diffs", Self::mr(repo, number)), None, "text/plain").await {
            Ok(r) => r.text().await.map_err(net_err),
            // Older GitLab: assemble a git-style diff from the per-file diffs.
            Err(MantisError::NotFound(_)) => {
                let mut out = String::new();
                for f in self.list_pr_files(repo, number).await? {
                    let old = f.previous_path.as_deref().unwrap_or(&f.path);
                    out.push_str(&format!("diff --git a/{old} b/{}\n", f.path));
                    let (a, b) = match f.status.as_str() {
                        "added" => ("/dev/null".to_string(), format!("b/{}", f.path)),
                        "removed" => (format!("a/{}", f.path), "/dev/null".to_string()),
                        _ => (format!("a/{old}"), format!("b/{}", f.path)),
                    };
                    out.push_str(&format!("--- {a}\n+++ {b}\n"));
                    if let Some(p) = f.patch {
                        out.push_str(&p);
                        if !p.ends_with('\n') {
                            out.push('\n');
                        }
                    }
                }
                Ok(out)
            }
            Err(e) => Err(e),
        }
    }

    async fn post_review(&self, repo: &RepoRef, number: u64, review: &ReviewPost) -> Result<PostedReview> {
        // A retry after a partial failure must not post the same note or comment twice:
        // find what an earlier attempt already created (by hidden markers).
        let notes: Vec<GlNote> = self.paginate(&format!("{}/notes", Self::mr(repo, number))).await?;
        let bot = self.bot_id().await;
        let authors: Vec<Option<String>> = notes.iter().map(|n| n.author.as_ref().filter(|a| a.id > 0).map(|a| a.id.to_string())).collect();
        let prior = crate::already_posted(
            notes.iter().zip(&authors).filter(|(n, _)| !n.system).map(|(n, a)| (note_ref(number, n.id), a.as_deref(), n.body.as_str())),
            bot.as_deref(),
            &review.commit_sha,
        );
        let mut review_id = prior.note.clone();
        if review_id.is_none() && !review.body.trim().is_empty() {
            let body = format!("{}\n\n{}", review.body, crate::review_note_marker(&review.commit_sha));
            review_id = Some(note_ref(number, self.create_note(repo, number, &body).await?));
        }
        let mut comment_ids = Vec::new();
        let mut unanchored: Vec<&InlineComment> = Vec::new();
        let mut todo = Vec::new();
        for c in &review.comments {
            match c.fingerprint.as_ref() {
                Some(fp) if prior.inline.contains_key(fp) => comment_ids.push((fp.clone(), prior.inline[fp].clone())),
                // Already listed in a fallback note: not posted again, and not a thread.
                Some(fp) if prior.rendered.contains(fp) => {}
                _ => todo.push(c),
            }
        }
        let refs = if todo.is_empty() { None } else { Some(self.diff_refs_for(repo, number, &review.commit_sha).await) };
        for c in todo {
            let (base, start, head) = match &refs {
                Some(Ok(r)) => r,
                _ => {
                    unanchored.push(c);
                    continue;
                }
            };
            let payload = Self::discussion_payload(c, base, start, head);
            match self.json::<GlDiscussion>(Method::POST, &format!("{}/discussions", Self::mr(repo, number)), Some(&payload)).await {
                Ok(d) => {
                    let first = d.notes.first().map(|n| note_ref(number, n.id));
                    if review_id.is_none() {
                        review_id = first.clone();
                    }
                    if let (Some(fp), Some(id)) = (&c.fingerprint, first) {
                        comment_ids.push((fp.clone(), id));
                    }
                }
                // Position not in the diff (stale anchor): list it in a fallback note instead.
                Err(MantisError::Invalid(msg)) => {
                    tracing::warn!(%msg, path = %c.path, line = c.line, "gitlab rejected inline position");
                    unanchored.push(c);
                }
                Err(e) => return Err(e),
            }
        }
        if !unanchored.is_empty() {
            let mut text = format!(
                "{}\n<details><summary>Inline comments (could not be anchored to the current diff)</summary>\n\n",
                crate::FALLBACK_NOTE_MARKER
            );
            for c in &unanchored {
                text.push_str(&format!("#### `{}:{}`\n\n{}\n\n", c.path, c.line, c.body));
            }
            text.push_str("</details>");
            let id = note_ref(number, self.create_note(repo, number, &text).await?);
            review_id.get_or_insert(id);
        }
        Ok(PostedReview { review_id: review_id.unwrap_or_default(), comment_ids })
    }

    async fn upsert_issue_comment(&self, repo: &RepoRef, number: u64, existing_id: Option<&str>, body: &str) -> Result<String> {
        if let Some((iid, note)) = existing_id.and_then(|id| parse_note_ref(id, Some(number))) {
            let path = format!("{}/notes/{note}", Self::mr(repo, iid));
            match self.json::<GlNote>(Method::PUT, &path, Some(&json!({"body": body}))).await {
                Ok(n) => return Ok(note_ref(iid, n.id)),
                Err(MantisError::NotFound(_)) => {} // deleted by a user: recreate
                Err(e) => return Err(e),
            }
        }
        Ok(note_ref(number, self.create_note(repo, number, body).await?))
    }

    async fn find_issue_comment(&self, repo: &RepoRef, number: u64, marker: &str) -> Result<Option<String>> {
        let notes: Vec<GlNote> = self.paginate(&format!("{}/notes?sort=asc&order_by=created_at", Self::mr(repo, number))).await?;
        Ok(notes.into_iter().find(|n| !n.system && n.body.contains(marker)).map(|n| note_ref(number, n.id)))
    }

    /// Commit status (`pending | running | success | failed | canceled`).
    /// Re-posting the same `name` for a sha updates it, so `check.id` is unused.
    async fn upsert_check_run(&self, repo: &RepoRef, check: &CheckRun) -> Result<String> {
        #[derive(Deserialize)]
        struct S {
            id: i64,
        }
        let state = match (check.status.as_str(), check.conclusion.as_deref()) {
            ("queued", _) => "pending",
            ("in_progress", _) => "running",
            (_, Some("success" | "neutral" | "skipped")) => "success",
            (_, Some("cancelled")) => "canceled",
            (_, Some(_)) => "failed",
            _ => "pending",
        };
        let mut body = json!({
            "state": state,
            "name": check.name,
            "description": truncate_chars(&check.title, 255),
        });
        if let Some(u) = &check.details_url {
            body["target_url"] = json!(u);
        }
        let path = format!("{}/statuses/{}", Self::project(repo), crate::github::urlencode(&check.head_sha));
        let s: S = self.json(Method::POST, &path, Some(&body)).await?;
        Ok(s.id.to_string())
    }

    async fn add_reaction(&self, repo: &RepoRef, target: &ReactionTarget, content: &str) -> Result<()> {
        let path = Self::award_path(repo, target)?;
        match self.json::<Value>(Method::POST, &path, Some(&json!({"name": emoji_name(content)}))).await {
            Ok(_) => Ok(()),
            // Awarding the same emoji twice is a 404/400 "already awarded" — treat as done.
            Err(MantisError::Invalid(m) | MantisError::NotFound(m)) if m.contains("already") => Ok(()),
            Err(e) => Err(e),
        }
    }

    async fn list_reactions(&self, repo: &RepoRef, target: &ReactionTarget) -> Result<Vec<Reaction>> {
        #[derive(Deserialize)]
        struct A {
            name: String,
            user: GlUser,
        }
        let rs: Vec<A> = self.paginate(&Self::award_path(repo, target)?).await?;
        Ok(rs.into_iter().map(|a| Reaction { user: a.user.username, content: reaction_content(&a.name) }).collect())
    }

    /// Projects the token is a member of.
    async fn list_installation_repos(&self) -> Result<Vec<InstallationRepo>> {
        let ps: Vec<GlProject> = self.paginate("/projects?membership=true&archived=false").await?;
        Ok(ps.into_iter().map(|p| self.project_to_repo(p)).collect())
    }

    /// Project membership (direct or inherited) with at least Developer access.
    async fn user_can_write(&self, repo: &RepoRef, user_id: &str) -> Result<Option<bool>> {
        #[derive(Deserialize)]
        struct Member {
            access_level: u32,
        }
        if user_id.is_empty() || !user_id.chars().all(|c| c.is_ascii_digit()) {
            return Ok(None);
        }
        match self.json::<Member>(Method::GET, &format!("{}/members/all/{user_id}", Self::project(repo)), None).await {
            Ok(m) => Ok(Some(m.access_level >= DEVELOPER_ACCESS)),
            Err(MantisError::NotFound(_)) => Ok(Some(false)),
            Err(MantisError::Forbidden(_) | MantisError::Unauthorized(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn resolve_comment_threads(&self, repo: &RepoRef, number: u64, comment_ids: &[String]) -> Result<u64> {
        let wanted: Vec<i64> = comment_ids.iter().filter_map(|c| parse_note_ref(c, Some(number))).map(|(_, n)| n).collect();
        if wanted.is_empty() {
            return Ok(0);
        }
        let mut n = 0;
        for d in self.paginate::<GlDiscussion>(&format!("{}/discussions", Self::mr(repo, number))).await? {
            let Some(first) = d.notes.first() else { continue };
            if first.resolvable && !first.resolved && wanted.contains(&first.id) {
                self.resolve_discussion(repo, number, &d.id, true).await?;
                n += 1;
            }
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_refs_and_config() {
        assert_eq!(note_ref(7, 123), "7:123");
        assert_eq!(parse_note_ref("7:123", None), Some((7, 123)));
        assert_eq!(parse_note_ref("123", Some(9)), Some((9, 123)));
        assert_eq!(parse_note_ref("123", None), None);
        assert_eq!(parse_note_ref("x:1", None), None);
        let p = GitLabProvider::new("https://gitlab.example.com/api/v4/", "glpat-secret").unwrap();
        assert_eq!(p.base_url(), "https://gitlab.example.com");
        assert_eq!(p.clone_url(&RepoRef::new("grp/sub", "app")), "https://gitlab.example.com/grp/sub/app.git");
        assert_eq!(GitLabProvider::project(&RepoRef::new("grp/sub", "app")), "/projects/grp%2Fsub%2Fapp");
        let dbg = format!("{p:?}");
        assert!(!dbg.contains("glpat-secret"), "{dbg}");
        assert!(GitLabProvider::new("ftp://x", "t").is_err());
        assert!(GitLabProvider::new("https://x", " ").is_err());
        assert_eq!(count_lines("@@ -1 +1,2 @@\n-a\n+b\n+c\n ctx\n"), (2, 1));
        assert_eq!((emoji_name("+1"), reaction_content("thumbsdown").as_str()), ("thumbsup", "-1"));
    }
}
