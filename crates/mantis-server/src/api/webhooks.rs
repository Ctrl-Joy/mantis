//! `POST /api/webhooks/github`: verify HMAC, record the delivery idempotently,
//! enqueue jobs, return 202 quickly. Heavy work happens in workers.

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
use mantis_db::{pulls::UpsertPullRequest, RepoRow};
use mantis_integrations::webhook::{self, MantisCommand, PullRequest, WebhookEvent};
use serde_json::{json, Value};

pub(super) fn header<'a>(h: &'a HeaderMap, k: &str) -> Option<&'a str> {
    h.get(k).and_then(|v| v.to_str().ok())
}

pub async fn github(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> ApiResult<(StatusCode, Json<Value>)> {
    let secret = state.cfg.github.webhook_secret.expose();
    if secret.is_empty() {
        return Err(ApiError::forbidden("GITHUB_WEBHOOK_SECRET is not configured"));
    }
    if !webhook::verify_signature(secret.as_bytes(), &body, header(&headers, "x-hub-signature-256")) {
        return Err(ApiError::unauthorized("invalid webhook signature"));
    }
    let delivery = header(&headers, "x-github-delivery").ok_or_else(|| ApiError::invalid("missing X-GitHub-Delivery"))?.to_string();
    let event_name = header(&headers, "x-github-event").ok_or_else(|| ApiError::invalid("missing X-GitHub-Event"))?.to_string();
    let payload: Value = serde_json::from_slice(&body).map_err(|e| ApiError::invalid(format!("invalid JSON: {e}")))?;
    let action = payload.get("action").and_then(|a| a.as_str());
    let repo_name = payload.pointer("/repository/full_name").and_then(|a| a.as_str());
    if !state.db.record_webhook_delivery(&delivery, "github", &event_name, action, repo_name, &payload).await? {
        return Ok((StatusCode::OK, Json(json!({"status": "duplicate", "delivery": delivery}))));
    }
    let (status, detail, code) = match WebhookEvent::parse(&event_name, &body) {
        Ok(ev) => match jobs::for_delivery(&delivery, handle(&state, ev)).await {
            Ok((s, d)) => (s, d, StatusCode::ACCEPTED),
            Err(e) => {
                tracing::error!(delivery, error = %e.0, "webhook handling failed");
                // 5xx shows as failed in GitHub, and "Redeliver" reclaims the delivery id.
                ("failed", e.0.to_string(), StatusCode::SERVICE_UNAVAILABLE)
            }
        },
        Err(e) => ("failed", e.to_string(), StatusCode::ACCEPTED),
    };
    state.db.set_webhook_status(&delivery, status, Some(&detail)).await?;
    Ok((code, Json(json!({"status": status, "detail": detail, "delivery": delivery}))))
}

async fn github_repo(state: &AppState, full_name: &str) -> ApiResult<Option<RepoRow>> {
    let Some((o, n)) = full_name.split_once('/') else { return Ok(None) };
    Ok(state.db.find_repo("github", o, n).await?.filter(|r| r.status != "disabled"))
}

fn upsert_from(repo: &RepoRow, p: &PullRequest) -> UpsertPullRequest {
    let merged = p.merged.unwrap_or(false) || p.merged_at.is_some();
    UpsertPullRequest {
        repo_id: repo.id,
        number: Some(p.number as i32),
        title: p.title.clone(),
        body: p.body.clone().unwrap_or_default(),
        author: p.user.login.clone(),
        base_ref: p.base.ref_name.clone(),
        head_ref: p.head.ref_name.clone(),
        base_sha: p.base.sha.clone(),
        head_sha: p.head.sha.clone(),
        state: if merged {
            "merged".into()
        } else if p.state == "closed" {
            "closed".into()
        } else {
            "open".into()
        },
        draft: p.draft,
        url: p.html_url.clone(),
        labels: p.labels.iter().map(|l| l.name.clone()).collect(),
        additions: p.additions.unwrap_or(0) as i32,
        deletions: p.deletions.unwrap_or(0) as i32,
        changed_files: p.changed_files.unwrap_or(0) as i32,
        merged_at: p.merged_at,
        closed_at: p.closed_at,
    }
}

async fn handle(state: &AppState, ev: WebhookEvent) -> ApiResult<(&'static str, String)> {
    match ev {
        WebhookEvent::Ping => Ok(("processed", "pong".into())),
        WebhookEvent::Installation(e) => {
            let ext = e.installation.id.to_string();
            match e.action.as_str() {
                "deleted" | "suspend" => {
                    if let Some(i) = state.db.get_integration_by_external("github", &ext).await? {
                        state.db.set_integration_status(i.id, if e.action == "deleted" { "deleted" } else { "suspended" }).await?;
                        for r in state.db.list_integration_repos(i.id).await? {
                            state.db.set_repo_status(r.id, "disabled").await?;
                        }
                    }
                    Ok(("processed", format!("installation {}", e.action)))
                }
                _ => {
                    let org_id = installation_org(state, e.sender.id, &e.installation.account.login).await?;
                    let i = state
                        .db
                        .upsert_integration(org_id, "github", &ext, Some(&e.installation.account.login), "active", &json!({}))
                        .await?;
                    jobs::enqueue_sync_installation(state, i.id).await?;
                    Ok(("processed", format!("installation {} → sync queued", e.action)))
                }
            }
        }
        WebhookEvent::InstallationRepositories(e) => {
            let ext = e.installation.id.to_string();
            let Some(i) = state.db.get_integration_by_external("github", &ext).await? else {
                return Ok(("ignored", "unknown installation".into()));
            };
            for r in &e.repositories_removed {
                if let Some(row) = github_repo(state, &r.full_name).await? {
                    state.db.set_repo_status(row.id, "disabled").await?;
                }
            }
            jobs::enqueue_sync_installation(state, i.id).await?;
            Ok(("processed", "sync queued".into()))
        }
        WebhookEvent::PullRequest(e) => {
            let Some(repo) = github_repo(state, &e.repository.full_name).await? else {
                return Ok(("ignored", "repository not connected".into()));
            };
            let pr = state.db.upsert_pull_request(&upsert_from(&repo, &e.pull_request)).await?;
            let org = state.db.get_org(repo.org_id).await?;
            let cfg = review_config::effective(&[&org.settings, &repo.settings])?;
            let trigger = match e.action.as_str() {
                "opened" | "reopened" | "ready_for_review" => Some("opened"),
                "synchronize" if cfg.trigger_on_updates => Some("pushed"),
                _ => None,
            };
            match trigger {
                Some(_) if !cfg.auto_review => Ok(("ignored", "auto review disabled".into())),
                Some(_) if pr.draft && !cfg.review_drafts => Ok(("ignored", "draft pull request".into())),
                Some(_) if pr.state != "open" => Ok(("ignored", "pull request not open".into())),
                Some(t) => {
                    let (review, _, inserted) = jobs::enqueue_review(state, Some(org.id), &pr, t).await?;
                    Ok(("processed", format!("review {} {}", review.id, if inserted { "queued" } else { "already queued" })))
                }
                None => Ok(("processed", format!("pull request {} updated", e.action))),
            }
        }
        WebhookEvent::IssueComment(e) => {
            if e.action != "created" || e.issue.pull_request.is_none() {
                return Ok(("ignored", "not a new PR comment".into()));
            }
            if e.comment.user.login.ends_with("[bot]") {
                return Ok(("ignored", "bot comment".into()));
            }
            let Some(cmd) = webhook::parse_command(&e.comment.body, &state.cfg.bot_handle) else {
                return Ok(("ignored", "no command".into()));
            };
            let Some(repo) = github_repo(state, &e.repository.full_name).await? else {
                return Ok(("ignored", "repository not connected".into()));
            };
            let number = e.issue.number as i32;
            match cmd {
                MantisCommand::Review | MantisCommand::ReReview => {
                    let force = cmd == MantisCommand::ReReview;
                    jobs::enqueue_review_by_number(state, repo.id, number, "mention", force).await?;
                    jobs::enqueue_reply(
                        state,
                        jobs::ReplyPayload { repo_id: repo.id, pr_number: number, comment_id: Some(e.comment.id), body: String::new() },
                    )
                    .await?;
                    Ok(("processed", "review requested".into()))
                }
                MantisCommand::Remember(_) if !e.comment.author_is_maintainer() => {
                    let body = format!(
                        "Only repository owners, members and collaborators can add team rules with `@{} remember`.",
                        state.cfg.bot_handle.trim_start_matches('@')
                    );
                    jobs::enqueue_reply(
                        state,
                        jobs::ReplyPayload { repo_id: repo.id, pr_number: number, comment_id: Some(e.comment.id), body },
                    )
                    .await?;
                    Ok(("ignored", "remember: author is not a maintainer".into()))
                }
                MantisCommand::Remember(text) => {
                    let body = remember(state, &repo, &text).await?;
                    jobs::enqueue_reply(
                        state,
                        jobs::ReplyPayload { repo_id: repo.id, pr_number: number, comment_id: Some(e.comment.id), body },
                    )
                    .await?;
                    Ok(("processed", "rule remembered".into()))
                }
                MantisCommand::Help | MantisCommand::Unknown(_) => {
                    let body = webhook::help_text(&state.cfg.bot_handle);
                    jobs::enqueue_reply(
                        state,
                        jobs::ReplyPayload { repo_id: repo.id, pr_number: number, comment_id: Some(e.comment.id), body },
                    )
                    .await?;
                    Ok(("processed", "help reply queued".into()))
                }
            }
        }
        WebhookEvent::PullRequestReviewComment(e) => {
            // Replies to our inline comments are recorded as feedback.
            let (Some(parent), "created") = (e.comment.in_reply_to_id, e.action.as_str()) else {
                return Ok(("ignored", "not a reply".into()));
            };
            let Some(repo) = github_repo(state, &e.repository.full_name).await? else {
                return Ok(("ignored", "repository not connected".into()));
            };
            let parent = parent.to_string();
            let hit = state.db.posted_findings(repo.id, 1000).await?.into_iter().find(|f| f.posted_comment_id.as_deref() == Some(&parent));
            match hit {
                Some(f) => {
                    state.db.add_feedback(f.id, None, Some(&e.comment.user.login), "reply", Some(&e.comment.body)).await?;
                    Ok(("processed", "reply recorded".into()))
                }
                None => Ok(("ignored", "reply to a non-MANTIS comment".into())),
            }
        }
        WebhookEvent::Push(e) => {
            let Some(repo) = github_repo(state, &e.repository.full_name).await? else {
                return Ok(("ignored", "repository not connected".into()));
            };
            if e.branch() == Some(repo.default_branch.as_str()) {
                jobs::enqueue_index(state, repo.id, Some("incremental")).await?;
                Ok(("processed", "incremental index queued".into()))
            } else {
                Ok(("ignored", "push to non-default branch".into()))
            }
        }
        WebhookEvent::Other(name) => Ok(("ignored", format!("event '{name}' not handled"))),
    }
}

/// Which org owns a new installation: the installer's org if they are a known
/// user, else the first org on this server, else a new org named after the account.
async fn installation_org(state: &AppState, sender_github_id: i64, account: &str) -> ApiResult<uuid::Uuid> {
    let users: Option<uuid::Uuid> = sqlx_free_lookup(state, sender_github_id).await?;
    if let Some(uid) = users {
        if let Some((o, _)) = state.db.user_orgs(uid).await?.into_iter().next() {
            return Ok(o.id);
        }
    }
    if let Some(o) = state.db.get_org_by_slug("local").await? {
        return Ok(o.id);
    }
    let slug = account.to_ascii_lowercase();
    Ok(match state.db.get_org_by_slug(&slug).await? {
        Some(o) => o.id,
        None => state.db.create_org(account, &slug).await?.id,
    })
}

async fn sqlx_free_lookup(state: &AppState, github_id: i64) -> ApiResult<Option<uuid::Uuid>> {
    Ok(state.db.get_user_by_github_id(github_id).await?.map(|u| u.id))
}

/// `@mantis remember <rule>`: store a learned repository rule (Bugbot-style
/// "remember"); it is applied to every later review of the repository.
pub(super) async fn remember(state: &AppState, repo: &mantis_db::RepoRow, text: &str) -> mantis_core::Result<String> {
    let rule = state
        .db
        .create_rule(&mantis_db::rules::NewRule {
            org_id: repo.org_id,
            repo_id: Some(repo.id),
            text: text.to_string(),
            scope: vec![],
            severity: mantis_core::Severity::Medium,
            enabled: true,
            origin: "learned".into(),
            created_by: None,
        })
        .await?;
    Ok(format!(
        "Got it — I'll remember this for future reviews of this repository:\n\n> {}\n\n<sub>Rule `{}` · manage rules in MANTIS settings.</sub>",
        text.replace('\n', "\n> "),
        rule.id
    ))
}
