use super::{pr_for, repo_for, review_for};
use crate::{
    auth::{Auth, Role},
    error::{ApiError, ApiResult, JsonBody, Q},
    jobs, pipeline, repo_access,
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use mantis_core::{FindingStatus, Severity};
use mantis_db::{
    analytics::Scope,
    findings::FindingFilter,
    pulls::PullFilter,
    rules::{NewRule, RulePatch},
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Deserialize)]
pub struct PullsQuery {
    repo: Option<Uuid>,
    state: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

pub async fn list_pulls(State(state): State<AppState>, auth: Auth, Q(q): Q<PullsQuery>) -> ApiResult<Json<Value>> {
    let rows = state
        .db
        .list_pull_requests(&PullFilter {
            org_id: Some(auth.org_id()),
            repo_id: q.repo,
            state: q.state.filter(|s| s != "all"),
            limit: q.limit.unwrap_or(50),
            offset: q.offset.unwrap_or(0),
        })
        .await?;
    Ok(Json(json!({"pulls": rows})))
}

pub async fn get_pull(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let (pr, repo) = pr_for(&state, &auth, id).await?;
    let reviews = state.db.list_reviews_for_pr(id).await?;
    let latest = reviews.first().cloned();
    Ok(Json(json!({"pull_request": pr, "repo": repo, "latest_review": latest, "review_count": reviews.len()})))
}

pub async fn pull_diff(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let (pr, repo) = pr_for(&state, &auth, id).await?;
    let git = repo_access::open_repo(&state, &repo)?;
    let (b, h) = (pr.base_sha.clone(), pr.head_sha.clone());
    let cs = tokio::task::spawn_blocking(move || pipeline::review::change_set(&git, &b, &h, &[]))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;
    Ok(Json(json!({"diff": cs})))
}

pub async fn list_pull_reviews(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    pr_for(&state, &auth, id).await?;
    Ok(Json(json!({"reviews": state.db.list_reviews_for_pr(id).await?})))
}

pub async fn create_review(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Role::Member)?;
    let (pr, repo) = pr_for(&state, &auth, id).await?;
    // Local PRs: pick up new commits on the head branch before re-reviewing.
    let pr = if repo.provider == "local" {
        let git = repo_access::open_repo(&state, &repo)?;
        let head = pipeline::resolve_branch(&git, &pr.head_ref).unwrap_or(pr.head_sha.clone());
        let base = pipeline::resolve_branch(&git, &pr.base_ref).unwrap_or(pr.base_sha.clone());
        if head != pr.head_sha || base != pr.base_sha {
            let mut u = mantis_db::pulls::UpsertPullRequest {
                repo_id: pr.repo_id,
                number: Some(pr.number),
                title: pr.title.clone(),
                body: pr.body.clone(),
                author: pr.author.clone(),
                base_ref: pr.base_ref.clone(),
                head_ref: pr.head_ref.clone(),
                base_sha: base,
                head_sha: head,
                state: pr.state.clone(),
                ..Default::default()
            };
            u.labels = pr.labels.clone();
            state.db.upsert_pull_request(&u).await?
        } else {
            pr
        }
    } else {
        pr
    };
    let (review, job, inserted) = jobs::enqueue_review(&state, Some(auth.org_id()), &pr, "manual").await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"review": review, "job": job.id, "already_queued": !inserted}))))
}

pub async fn get_review(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let (review, repo) = review_for(&state, &auth, id).await?;
    let pr = state.db.get_pull_request(review.pr_id).await?;
    let all = state.db.review_findings(id).await?;
    let (rejected, findings): (Vec<_>, Vec<_>) = all.into_iter().partition(|f| f.status == "rejected");
    let tasks = state.db.list_agent_tasks(id).await?;
    let test_runs = state.db.list_test_runs(id).await?;
    let is_mock = review.is_mock();
    Ok(Json(json!({
        "review": review, "pull_request": pr, "repo": repo, "findings": findings, "rejected": rejected,
        "tasks": tasks, "test_runs": test_runs, "is_mock": is_mock,
        "mock_label": if is_mock { Some("Mock AI — not real model analysis") } else { None },
    })))
}

pub async fn cancel_review(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    auth.require(Role::Member)?;
    review_for(&state, &auth, id).await?;
    let cancelled = state.db.cancel_review(id).await?;
    let jobs_cancelled = state.db.cancel_jobs_for(jobs::REVIEW_PR, "review_id", &id.to_string()).await?;
    Ok(Json(json!({"cancelled": cancelled, "jobs_cancelled": jobs_cancelled})))
}

pub async fn post_review(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Role::Member)?;
    let (review, repo) = review_for(&state, &auth, id).await?;
    if repo.provider != "github" {
        return Err(ApiError::invalid("posting is only available for GitHub repositories"));
    }
    if review.status != "succeeded" {
        return Err(ApiError::conflict("review has not finished successfully"));
    }
    let (job, _) = jobs::enqueue_post(&state, id).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"job": job.id}))))
}

pub async fn task_events(State(state): State<AppState>, auth: Auth, Path((id, task_id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<Value>> {
    review_for(&state, &auth, id).await?;
    Ok(Json(json!({"events": state.db.list_agent_events(id, task_id).await?})))
}

pub async fn test_runs(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    review_for(&state, &auth, id).await?;
    Ok(Json(json!({"test_runs": state.db.list_test_runs(id).await?})))
}

pub async fn get_test_run(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let tr = state.db.get_test_run(id).await?;
    repo_for(&state, &auth, tr.repo_id).await.map_err(|_| ApiError::not_found(format!("test run {id}")))?;
    Ok(Json(json!({"test_run": tr})))
}

#[derive(Deserialize)]
pub struct FindingsQuery {
    repo: Option<Uuid>,
    pr: Option<Uuid>,
    review: Option<Uuid>,
    severity: Option<String>,
    status: Option<String>,
    category: Option<String>,
    source: Option<String>,
    q: Option<String>,
    include_superseded: Option<bool>,
    limit: Option<i64>,
    offset: Option<i64>,
}

pub async fn list_findings(State(state): State<AppState>, auth: Auth, Q(q): Q<FindingsQuery>) -> ApiResult<Json<Value>> {
    let rows = state
        .db
        .list_findings(&FindingFilter {
            org_id: Some(auth.org_id()),
            repo_id: q.repo,
            pr_id: q.pr,
            review_id: q.review,
            severity: q.severity,
            status: q.status,
            category: q.category,
            source: q.source,
            q: q.q,
            include_superseded: q.include_superseded.unwrap_or(false),
            limit: q.limit.unwrap_or(100),
            offset: q.offset.unwrap_or(0),
        })
        .await?;
    Ok(Json(json!({"findings": rows})))
}

async fn finding_in_org(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<mantis_db::FindingRow> {
    let f = state.db.get_finding(id).await?;
    repo_for(state, auth, f.repo_id).await.map_err(|_| ApiError::not_found(format!("finding {id}")))?;
    Ok(f)
}

#[derive(Deserialize)]
pub struct FindingPatch {
    status: FindingStatus,
}

pub async fn patch_finding(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>, JsonBody(b): JsonBody<FindingPatch>) -> ApiResult<Json<Value>> {
    auth.require(Role::Member)?;
    finding_in_org(&state, &auth, id).await?;
    Ok(Json(json!({"finding": state.db.update_finding_status(id, b.status).await?})))
}

#[derive(Deserialize)]
pub struct FeedbackBody {
    kind: String,
    comment: Option<String>,
}

pub async fn finding_feedback(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>, JsonBody(b): JsonBody<FeedbackBody>) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Role::Member)?;
    finding_in_org(&state, &auth, id).await?;
    let fb = state.db.add_feedback(id, Some(auth.user.id), None, &b.kind, b.comment.as_deref()).await?;
    Ok((StatusCode::CREATED, Json(json!({"feedback": fb, "finding": state.db.get_finding(id).await?}))))
}

#[derive(Deserialize)]
pub struct RulesQuery {
    repo: Option<Uuid>,
}

pub async fn list_rules(State(state): State<AppState>, auth: Auth, Q(q): Q<RulesQuery>) -> ApiResult<Json<Value>> {
    if let Some(r) = q.repo {
        repo_for(&state, &auth, r).await?;
    }
    Ok(Json(json!({"rules": state.db.list_rules(auth.org_id(), q.repo).await?})))
}

#[derive(Deserialize)]
pub struct CreateRuleBody {
    text: String,
    repo_id: Option<Uuid>,
    #[serde(default)]
    scope: Vec<String>,
    severity: Option<Severity>,
    enabled: Option<bool>,
}

pub async fn create_rule(State(state): State<AppState>, auth: Auth, JsonBody(b): JsonBody<CreateRuleBody>) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Role::Member)?;
    if let Some(r) = b.repo_id {
        repo_for(&state, &auth, r).await?;
    }
    let rule = state
        .db
        .create_rule(&NewRule {
            org_id: auth.org_id(),
            repo_id: b.repo_id,
            text: b.text,
            scope: b.scope,
            severity: b.severity.unwrap_or(Severity::Medium),
            enabled: b.enabled.unwrap_or(true),
            origin: "user".into(),
            created_by: Some(auth.user.id),
        })
        .await?;
    Ok((StatusCode::CREATED, Json(json!({"rule": rule}))))
}

async fn rule_in_org(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<()> {
    if state.db.get_rule(id).await?.org_id != auth.org_id() {
        return Err(ApiError::not_found(format!("rule {id}")));
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct RulePatchBody {
    text: Option<String>,
    scope: Option<Vec<String>>,
    severity: Option<Severity>,
    enabled: Option<bool>,
}

pub async fn patch_rule(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>, JsonBody(b): JsonBody<RulePatchBody>) -> ApiResult<Json<Value>> {
    auth.require(Role::Member)?;
    rule_in_org(&state, &auth, id).await?;
    let rule = state.db.update_rule(id, &RulePatch { text: b.text, scope: b.scope, severity: b.severity, enabled: b.enabled }).await?;
    Ok(Json(json!({"rule": rule})))
}

pub async fn delete_rule(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    auth.require(Role::Member)?;
    rule_in_org(&state, &auth, id).await?;
    state.db.delete_rule(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct AnalyticsQuery {
    repo: Option<Uuid>,
    days: Option<i32>,
    metric: Option<String>,
}

async fn scope(state: &AppState, auth: &Auth, q: &AnalyticsQuery) -> ApiResult<Scope> {
    if let Some(r) = q.repo {
        repo_for(state, auth, r).await?;
    }
    Ok(Scope { org_id: auth.org_id(), repo_id: q.repo, days: q.days.unwrap_or(30).clamp(1, 365) })
}

pub async fn analytics_overview(State(state): State<AppState>, auth: Auth, Q(q): Q<AnalyticsQuery>) -> ApiResult<Json<Value>> {
    let s = scope(&state, &auth, &q).await?;
    Ok(Json(json!({
        "overview": state.db.analytics_overview(s).await?,
        "by_category": state.db.findings_breakdown(s, "category").await?,
        "by_source": state.db.findings_breakdown(s, "source").await?,
        "by_status": state.db.findings_breakdown(s, "status").await?,
        "by_repo": state.db.repo_breakdown(s).await?,
        "ratings": state.db.comment_ratings(s).await?,
    })))
}

pub async fn analytics_timeseries(State(state): State<AppState>, auth: Auth, Q(q): Q<AnalyticsQuery>) -> ApiResult<Json<Value>> {
    let s = scope(&state, &auth, &q).await?;
    let metric = q.metric.clone().unwrap_or_else(|| "reviews".into());
    Ok(Json(json!({"metric": metric, "points": state.db.analytics_timeseries(s, &metric).await?})))
}
