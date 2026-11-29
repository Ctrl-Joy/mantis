//! `POST /api/webhooks/gitlab` and `POST /api/webhooks/bitbucket`: verify the
//! delivery, record it idempotently, enqueue the same jobs as GitHub
//! (`review_pr` by number, command replies), return 202 quickly.
//!
//! Reviews are queued *by number*: the worker re-reads the MR/PR (head, base,
//! draft, state) from the provider's API with the repository's stored token,
//! so webhook payloads are only trusted for "which repository, which PR, which
//! comment" — GitLab MR hooks don't carry the base sha anyway.

use super::webhooks::header;
use crate::{
    error::{ApiError, ApiResult},
    jobs, review_config,
    state::AppState,
};
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use mantis_db::RepoRow;
use mantis_integrations::{
    bitbucket::webhook::{self as bb, BitbucketEvent},
    gitlab::webhook::{self as gl, GitLabEvent},
    webhook::{self, MantisCommand},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// Appended to MANTIS replies so the bot never answers its own comments
/// (GitLab / Bitbucket have no `[bot]` login suffix to rely on).
pub const REPLY_MARKER: &str = "<!-- mantis:reply -->";

/// Provider-scoped delivery id: the provider's delivery header, else a hash of the body.
fn delivery_id(provider: &str, h: Option<&str>, body: &[u8]) -> String {
    match h.map(str::trim).filter(|s| !s.is_empty() && s.len() <= 200) {
        Some(id) => format!("{provider}:{id}"),
        None => format!("{provider}:sha256:{}", hex::encode(Sha256::digest(body))),
    }
}

async fn connected_repo(state: &AppState, provider: &str, owner: &str, name: &str) -> ApiResult<Option<RepoRow>> {
    Ok(state.db.find_repo(provider, owner, name).await?.filter(|r| r.status != "disabled"))
}

/// One received delivery, as recorded in `webhook_deliveries`.
struct Delivery<'a> {
    provider: &'static str,
    id: String,
    event: &'a str,
    action: Option<&'a str>,
    repo_name: Option<&'a str>,
    payload: &'a Value,
}

/// Record the delivery, run `handle`, store its outcome; the response mirrors GitHub's.
async fn process<F, Fut>(state: &AppState, d: Delivery<'_>, handle: F) -> ApiResult<axum::response::Response>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = ApiResult<(&'static str, String)>>,
{
    let (provider, delivery) = (d.provider, d.id);
    use axum::response::IntoResponse;
    match state.db.claim_webhook_delivery(&delivery, provider, d.event, d.action, d.repo_name, d.payload).await? {
        mantis_db::webhooks::DeliveryClaim::Process => {}
        mantis_db::webhooks::DeliveryClaim::InProgress => return Ok(super::webhooks::retry_later(&delivery)),
        mantis_db::webhooks::DeliveryClaim::Done => {
            return Ok((StatusCode::OK, Json(json!({"status": "duplicate", "delivery": delivery}))).into_response())
        }
    }
    let (status, detail, code) = match jobs::for_delivery(&delivery, handle()).await {
        Ok((s, d)) => (s, d, StatusCode::ACCEPTED),
        Err(e) => {
            tracing::error!(provider, delivery, error = %e.0, "webhook handling failed");
            // 5xx: the provider retries the delivery, and a failed delivery id is reclaimable.
            ("failed", e.0.to_string(), StatusCode::SERVICE_UNAVAILABLE)
        }
    };
    super::webhooks::store_status(state, &delivery, status, &detail).await;
    Ok((code, Json(json!({"status": status, "detail": detail, "delivery": delivery}))).into_response())
}

/// Review trigger for a PR lifecycle event, applying the same gates as GitHub.
async fn lifecycle(
    state: &AppState,
    repo: &RepoRow,
    number: u64,
    draft: bool,
    open: bool,
    trigger: Option<&'static str>,
) -> ApiResult<(&'static str, String)> {
    let org = state.db.get_org(repo.org_id).await?;
    let cfg = review_config::effective(&[&org.settings, &repo.settings])?;
    let trigger = match trigger {
        Some("pushed") if !cfg.trigger_on_updates => None,
        t => t,
    };
    match trigger {
        Some(_) if !cfg.auto_review => Ok(("ignored", "auto review disabled".into())),
        Some(_) if draft && !cfg.review_drafts => Ok(("ignored", "draft pull request".into())),
        Some(_) if !open => Ok(("ignored", "pull request not open".into())),
        Some(t) => {
            let (job, inserted) = jobs::enqueue_review_by_number(state, repo.id, number as i32, t, false).await?;
            Ok(("processed", format!("review job {} {}", job.id, if inserted { "queued" } else { "already queued" })))
        }
        None => Ok(("processed", "pull request updated".into())),
    }
}

/// A PR closed or merged at the provider: mirror the state if we know the PR.
async fn closed(state: &AppState, repo: &RepoRow, number: u64, merged: bool) -> ApiResult<(&'static str, String)> {
    let Some(pr) = state.db.find_pull_request(repo.id, number as i32).await? else {
        return Ok(("ignored", "pull request not tracked".into()));
    };
    let now = Some(chrono::Utc::now());
    state.db.set_pr_state(pr.id, if merged { "merged" } else { "closed" }, if merged { now } else { None }, now).await?;
    Ok(("processed", format!("pull request {}", if merged { "merged" } else { "closed" })))
}

/// Whether the comment author may add team rules (`@mantis remember`): write
/// access at the provider. Unknown counts as no.
/// Whether the comment author has write access, asked from the provider (GitHub:
/// the collaborator-permission API by login; GitLab: member access level;
/// Bitbucket: repository permission). Any failure counts as "no".
pub(crate) async fn author_can_write(state: &AppState, repo: &RepoRow, author_id: Option<&str>) -> bool {
    let Some(id) = author_id.filter(|s| !s.is_empty()) else { return false };
    let provider = match crate::repo_access::scm_provider(state, repo).await {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(error = %e, "no provider client to check the author's access");
            return false;
        }
    };
    match provider.user_can_write(&mantis_integrations::RepoRef::new(&repo.owner, &repo.name), id).await {
        Ok(v) => v.unwrap_or(false),
        Err(e) => {
            tracing::warn!(error = %e, "could not check the author's access");
            false
        }
    }
}

/// `@mantis` commands in a PR comment. `author_id` is the provider's user id
/// (GitLab numeric id, Bitbucket account id), used to authorize `remember`.
async fn command(
    state: &AppState,
    repo: &RepoRow,
    number: u64,
    comment_id: i64,
    body: &str,
    author_id: Option<&str>,
) -> ApiResult<(&'static str, String)> {
    if body.contains("<!-- mantis:") {
        return Ok(("ignored", "MANTIS comment".into()));
    }
    let Some(cmd) = webhook::parse_command(body, &state.cfg.bot_handle) else {
        return Ok(("ignored", "no command".into()));
    };
    let pr_number = number as i32;
    match cmd {
        MantisCommand::Review | MantisCommand::ReReview => {
            let force = cmd == MantisCommand::ReReview;
            jobs::enqueue_review_by_number(state, repo.id, pr_number, "mention", force).await?;
            jobs::enqueue_reply(
                state,
                jobs::ReplyPayload { repo_id: repo.id, pr_number, comment_id: Some(comment_id), body: String::new() },
            )
            .await?;
            Ok(("processed", "review requested".into()))
        }
        MantisCommand::Remember(_) if !author_can_write(state, repo, author_id).await => {
            let body = format!(
                "Only people with write access to this repository can add team rules with `@{} remember` \
                 (MANTIS could not confirm yours). Add the rule in the MANTIS web app instead.\n\n{REPLY_MARKER}",
                state.cfg.bot_handle.trim_start_matches('@')
            );
            jobs::enqueue_reply(state, jobs::ReplyPayload { repo_id: repo.id, pr_number, comment_id: Some(comment_id), body }).await?;
            Ok(("ignored", "remember: author write access not confirmed".into()))
        }
        MantisCommand::Remember(text) => {
            let body = format!(
                "{}

{REPLY_MARKER}",
                super::webhooks::remember(state, repo, &text).await?
            );
            jobs::enqueue_reply(state, jobs::ReplyPayload { repo_id: repo.id, pr_number, comment_id: Some(comment_id), body }).await?;
            Ok(("processed", "rule remembered".into()))
        }
        MantisCommand::Fix { .. } => {
            let body = format!(
                "Autofix is GitHub-only for now. Use the *Fix in Cursor* or *Fix with your agent* link on a MANTIS comment instead.\n\n{REPLY_MARKER}"
            );
            jobs::enqueue_reply(state, jobs::ReplyPayload { repo_id: repo.id, pr_number, comment_id: Some(comment_id), body }).await?;
            Ok(("ignored", "autofix is GitHub-only".into()))
        }
        MantisCommand::Ask(_) if !author_can_write(state, repo, author_id).await => {
            let body = format!(
                "Only people with write access to this repository can ask MANTIS questions with `@{} ask` \
                 (MANTIS could not confirm yours). Ask from the MANTIS dashboard instead.\n\n{REPLY_MARKER}",
                state.cfg.bot_handle.trim_start_matches('@')
            );
            jobs::enqueue_reply(state, jobs::ReplyPayload { repo_id: repo.id, pr_number, comment_id: Some(comment_id), body }).await?;
            Ok(("ignored", "ask: author write access not confirmed".into()))
        }
        MantisCommand::Ask(question) => {
            jobs::enqueue_answer(state, jobs::AskPayload { repo_id: repo.id, pr_number, comment_id, question, asker: None }).await?;
            Ok(("processed", "question queued".into()))
        }
        MantisCommand::Help | MantisCommand::Unknown(_) => {
            let body = format!("{}\n\n{REPLY_MARKER}", webhook::help_text(&state.cfg.bot_handle));
            jobs::enqueue_reply(state, jobs::ReplyPayload { repo_id: repo.id, pr_number, comment_id: Some(comment_id), body }).await?;
            Ok(("processed", "help reply queued".into()))
        }
    }
}

// ───── GitLab ─────

pub async fn gitlab(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> ApiResult<axum::response::Response> {
    let secret = state.cfg.gitlab.webhook_secret.expose();
    if secret.is_empty() {
        return Err(ApiError::forbidden("GITLAB_WEBHOOK_SECRET is not configured"));
    }
    if !gl::verify_token(secret, header(&headers, "x-gitlab-token")) {
        return Err(ApiError::unauthorized("invalid webhook token"));
    }
    let event = header(&headers, "x-gitlab-event").ok_or_else(|| ApiError::invalid("missing X-Gitlab-Event"))?.to_string();
    let delivery = delivery_id("gitlab", header(&headers, "x-gitlab-event-uuid"), &body);
    let payload: Value = serde_json::from_slice(&body).map_err(|e| ApiError::invalid(format!("invalid JSON: {e}")))?;
    let action = payload.pointer("/object_attributes/action").and_then(|a| a.as_str());
    let repo_name = payload.pointer("/project/path_with_namespace").and_then(|a| a.as_str());
    let d = Delivery { provider: "gitlab", id: delivery, event: &event, action, repo_name, payload: &payload };
    process(&state, d, || async {
        match GitLabEvent::parse(&event, &body) {
            Ok(ev) => handle_gitlab(&state, ev).await,
            Err(e) => Ok(("failed", e.to_string())),
        }
    })
    .await
}

async fn handle_gitlab(state: &AppState, ev: GitLabEvent) -> ApiResult<(&'static str, String)> {
    let project = match &ev {
        GitLabEvent::MergeRequest(e) => &e.project,
        GitLabEvent::Note(e) => &e.project,
        GitLabEvent::Other(name) => return Ok(("ignored", format!("event '{name}' not handled"))),
    };
    let Some((owner, name)) = project.owner_and_name() else { return Ok(("ignored", "no project path".into())) };
    let Some(repo) = connected_repo(state, "gitlab", owner, name).await? else {
        return Ok(("ignored", "repository not connected".into()));
    };
    match ev {
        GitLabEvent::MergeRequest(e) => {
            let mr = &e.object_attributes;
            let trigger = match mr.action.as_deref() {
                Some("open" | "reopen") => Some("opened"),
                Some("update") if e.became_ready() => Some("opened"),
                Some("update") if mr.oldrev.is_some() => Some("pushed"),
                Some("close") => return closed(state, &repo, mr.iid, false).await,
                Some("merge") => return closed(state, &repo, mr.iid, true).await,
                _ => None,
            };
            lifecycle(state, &repo, mr.iid, mr.is_draft(), mr.state == "opened", trigger).await
        }
        GitLabEvent::Note(e) => {
            let n = &e.object_attributes;
            if n.noteable_type != "MergeRequest" || n.system == Some(true) || n.action.as_deref().is_some_and(|a| a != "create") {
                return Ok(("ignored", "not a new merge request comment".into()));
            }
            let Some(mr) = &e.merge_request else { return Ok(("ignored", "note without merge request".into())) };
            let author = e.user.id.map(|id| id.to_string());
            command(state, &repo, mr.iid, n.id, &n.note, author.as_deref()).await
        }
        GitLabEvent::Other(_) => unreachable!("handled above"),
    }
}

// ───── Bitbucket ─────

pub async fn bitbucket(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> ApiResult<axum::response::Response> {
    let secret = state.cfg.bitbucket.webhook_secret.expose();
    if secret.is_empty() {
        return Err(ApiError::forbidden("BITBUCKET_WEBHOOK_SECRET is not configured"));
    }
    if !bb::verify_signature(secret.as_bytes(), &body, header(&headers, "x-hub-signature")) {
        return Err(ApiError::unauthorized("invalid webhook signature"));
    }
    let event = header(&headers, "x-event-key").ok_or_else(|| ApiError::invalid("missing X-Event-Key"))?.to_string();
    let delivery = delivery_id("bitbucket", header(&headers, "x-request-uuid"), &body);
    let payload: Value = serde_json::from_slice(&body).map_err(|e| ApiError::invalid(format!("invalid JSON: {e}")))?;
    let repo_name = payload.pointer("/repository/full_name").and_then(|a| a.as_str());
    let d = Delivery { provider: "bitbucket", id: delivery, event: &event, action: None, repo_name, payload: &payload };
    process(&state, d, || async {
        match BitbucketEvent::parse(&event, &body) {
            Ok(ev) => handle_bitbucket(&state, ev).await,
            Err(e) => Ok(("failed", e.to_string())),
        }
    })
    .await
}

async fn handle_bitbucket(state: &AppState, ev: BitbucketEvent) -> ApiResult<(&'static str, String)> {
    let Some(full) = ev.repo_full_name() else {
        let BitbucketEvent::Other(name) = &ev else { unreachable!("every typed event has a repository") };
        return Ok(("ignored", format!("event '{name}' not handled")));
    };
    let Some((owner, name)) = full.split_once('/') else { return Ok(("ignored", "no repository name".into())) };
    let Some(repo) = connected_repo(state, "bitbucket", owner, name).await? else {
        return Ok(("ignored", "repository not connected".into()));
    };
    match ev {
        BitbucketEvent::PullRequestCreated(e) => {
            let p = &e.pullrequest;
            lifecycle(state, &repo, p.id, p.draft, p.state == "OPEN", Some("opened")).await
        }
        BitbucketEvent::PullRequestUpdated(e) => {
            let p = &e.pullrequest;
            lifecycle(state, &repo, p.id, p.draft, p.state == "OPEN", Some("pushed")).await
        }
        BitbucketEvent::PullRequestClosed(e) => closed(state, &repo, e.pullrequest.id, e.pullrequest.state == "MERGED").await,
        BitbucketEvent::CommentCreated(e) => {
            // Replies to our inline comments are recorded as feedback.
            if let Some(parent) = &e.comment.parent {
                let parent = parent.id.to_string();
                let hit =
                    state.db.posted_findings(repo.id, 1000).await?.into_iter().find(|f| f.posted_comment_id.as_deref() == Some(&parent));
                if let Some(f) = hit {
                    if !e.comment.content.raw.contains("<!-- mantis:") {
                        state.db.add_feedback(f.id, None, Some(&e.actor.login()), "reply", Some(&e.comment.content.raw)).await?;
                    }
                    // A reply can also carry a command (`@mantis re-review`): run it too.
                    if webhook::parse_command(&e.comment.content.raw, &state.cfg.bot_handle).is_none() {
                        return Ok(("processed", "reply recorded".into()));
                    }
                }
            }
            let author = e.actor.account_id.clone().or_else(|| e.actor.uuid.clone());
            command(state, &repo, e.pullrequest.id, e.comment.id, &e.comment.content.raw, author.as_deref()).await
        }
        BitbucketEvent::Other(_) => unreachable!("handled above"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delivery_ids_are_provider_scoped() {
        assert_eq!(delivery_id("gitlab", Some(" abc "), b"x"), "gitlab:abc");
        let a = delivery_id("bitbucket", None, b"x");
        assert!(a.starts_with("bitbucket:sha256:") && a != delivery_id("bitbucket", None, b"y"));
        assert_eq!(a, delivery_id("bitbucket", Some(""), b"x"));
    }
}
