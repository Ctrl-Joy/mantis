//! HTTP API (architecture §7), all under `/api`.

mod chat;
mod code;
mod core;
mod dto;
mod reviews;
mod scm_webhooks;
mod sse;
mod webhooks;

pub use scm_webhooks::REPLY_MARKER;

use crate::{auth, auth::Auth, error::ApiResult, state::AppState};
use axum::{
    routing::{delete, get, patch, post},
    Router,
};
use mantis_db::{PullRequestRow, RepoRow, ReviewRow};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/health", get(core::health))
        // auth
        .route("/auth/me", get(auth::me))
        .route("/auth/dev-login", post(auth::dev_login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/github/login", get(auth::github_login))
        .route("/auth/github/callback", get(auth::github_callback))
        // org & team
        .route("/org", get(core::get_org).patch(core::patch_org))
        .route("/org/members", get(core::list_members).post(core::add_member))
        .route("/org/members/{user_id}", patch(core::update_member).delete(core::remove_member))
        .route("/org/api-tokens", get(core::list_api_tokens).post(core::create_api_token))
        .route("/org/api-tokens/{id}", delete(core::revoke_api_token))
        // repositories & code
        .route("/repos", get(code::list_repos).post(code::create_repo))
        .route("/repos/{id}", get(code::get_repo).delete(code::delete_repo))
        .route("/repos/{id}/settings", patch(code::patch_repo_settings))
        .route("/repos/{id}/learning", delete(code::reset_learning))
        .route("/repos/{id}/index", post(code::start_index))
        .route("/repos/{id}/index-runs", get(code::index_runs))
        .route("/repos/{id}/index/stream", get(sse::index_stream))
        .route("/repos/{id}/tree", get(code::tree))
        .route("/repos/{id}/file", get(code::file))
        .route("/repos/{id}/symbols", get(code::symbols))
        .route("/repos/{id}/graph", get(code::graph))
        .route("/repos/{id}/search", get(code::search))
        .route("/repos/{id}/branches", get(code::branches))
        .route("/repos/{id}/pulls/local", post(code::create_local_pull))
        .route("/repos/{id}/github-pulls", get(code::github_pulls))
        .route("/repos/{id}/pulls/review", post(code::review_pull_number))
        .route("/github/repos", get(code::github_repos))
        .route("/repos/{id}/chat", post(chat::ask))
        .route("/repos/{id}/chat/threads", get(chat::list_threads))
        .route("/chat/threads/{id}", get(chat::get_thread).delete(chat::delete_thread))
        .route("/repos/{id}/knowledge", get(code::list_knowledge))
        .route("/repos/{id}/knowledge/rebuild", post(code::rebuild_knowledge))
        .route("/repos/{id}/knowledge/{slug}", get(code::get_knowledge).put(code::put_knowledge))
        // pulls & reviews
        .route("/pulls", get(reviews::list_pulls))
        .route("/pulls/{id}", get(reviews::get_pull))
        .route("/pulls/{id}/diff", get(reviews::pull_diff))
        .route("/pulls/{id}/reviews", get(reviews::list_pull_reviews).post(reviews::create_review))
        .route("/reviews/{id}", get(reviews::get_review))
        .route("/reviews/{id}/stream", get(sse::review_stream))
        .route("/reviews/{id}/cancel", post(reviews::cancel_review))
        .route("/reviews/{id}/post", post(reviews::post_review))
        .route("/reviews/{id}/tasks/{task_id}/events", get(reviews::task_events))
        .route("/reviews/{id}/test-runs", get(reviews::test_runs))
        .route("/test-runs/{id}", get(reviews::get_test_run))
        // findings & rules
        .route("/findings", get(reviews::list_findings))
        .route("/findings/{id}", patch(reviews::patch_finding))
        .route("/findings/{id}/feedback", post(reviews::finding_feedback))
        .route("/findings/{id}/fix", get(reviews::finding_fix))
        .route("/rules", get(reviews::list_rules).post(reviews::create_rule))
        .route("/rules/{id}", patch(reviews::patch_rule).delete(reviews::delete_rule))
        // analytics
        .route("/analytics/overview", get(reviews::analytics_overview))
        .route("/analytics/timeseries", get(reviews::analytics_timeseries))
        // settings, integrations, jobs, events
        .route("/integrations", get(core::integrations))
        .route("/settings", get(core::get_settings).patch(core::patch_settings))
        .route("/settings/ai", get(core::settings_ai))
        .route("/jobs", get(core::list_jobs))
        .route("/events", get(sse::org_events))
        .route("/webhooks/github", post(webhooks::github))
        .route("/webhooks/gitlab", post(scm_webhooks::gitlab))
        .route("/webhooks/bitbucket", post(scm_webhooks::bitbucket))
}

// ───── access helpers (every resource is checked against the caller's org) ─────

pub(crate) async fn repo_for(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<RepoRow> {
    Ok(state.db.get_org_repo(auth.org_id(), id).await?)
}

pub(crate) async fn pr_for(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<(PullRequestRow, RepoRow)> {
    let pr = state.db.get_pull_request(id).await?;
    let repo = state
        .db
        .get_org_repo(auth.org_id(), pr.repo_id)
        .await
        .map_err(|_| crate::error::ApiError::not_found(format!("pull request {id}")))?;
    Ok((pr, repo))
}

pub(crate) async fn review_for(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<(ReviewRow, RepoRow)> {
    let r = state.db.get_review(id).await?;
    let repo =
        state.db.get_org_repo(auth.org_id(), r.repo_id).await.map_err(|_| crate::error::ApiError::not_found(format!("review {id}")))?;
    Ok((r, repo))
}
