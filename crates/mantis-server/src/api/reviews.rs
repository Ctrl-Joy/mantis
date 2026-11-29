use super::{
    dto::{self, to_value, with},
    pr_for, repo_for, review_for,
};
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
use validator::Validate;

#[derive(Deserialize, Validate)]
pub struct PullsQuery {
    repo: Option<Uuid>,
    #[validate(length(max = 32))]
    state: Option<String>,
    #[validate(range(min = 1, max = 1000))]
    limit: Option<i64>,
    #[validate(range(min = 0))]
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
    let repos: std::collections::HashMap<Uuid, mantis_db::RepoRow> =
        state.db.list_repos(auth.org_id()).await?.into_iter().map(|r| (r.id, r)).collect();
    let mut latest = Vec::new();
    for r in &rows {
        if let Some(id) = r.latest_review_id {
            latest.push(state.db.get_review(id).await?);
        }
    }
    let briefs = dto::review_briefs(&state, &latest).await?;
    let out: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let brief = r.latest_review_id.and_then(|id| briefs.get(&id).cloned());
            let repo = repos.get(&r.pr.repo_id).map(dto::repo_ref);
            with(
                to_value(&r.pr),
                json!({"repo": repo, "latest_review": brief, "open_findings": r.open_findings, "review_count": r.review_count}),
            )
        })
        .collect();
    Ok(Json(Value::Array(out)))
}

pub async fn get_pull(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let (pr, repo) = pr_for(&state, &auth, id).await?;
    Ok(Json(dto::pull_request(&state, &pr, &repo).await?))
}

pub async fn pull_diff(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let (pr, repo) = pr_for(&state, &auth, id).await?;
    let git = repo_access::open_repo(&state, &repo)?;
    let (b, h) = (pr.base_sha.clone(), pr.head_sha.clone());
    let cs = tokio::task::spawn_blocking(move || pipeline::review::change_set(&git, &b, &h, &[]))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;
    Ok(Json(to_value(&cs)))
}

pub async fn list_pull_reviews(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    pr_for(&state, &auth, id).await?;
    Ok(Json(to_value(&state.db.list_reviews_for_pr(id).await?)))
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
    Ok((StatusCode::ACCEPTED, Json(with(to_value(&review), json!({"job": job.id, "already_queued": !inserted})))))
}

pub async fn get_review(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let (review, repo) = review_for(&state, &auth, id).await?;
    let pr = state.db.get_pull_request(review.pr_id).await?;
    let all = dto::finding_records(&state, state.db.review_findings(id).await?, Some(auth.user.id)).await?;
    let rejected: Vec<&Value> = all.iter().filter(|f| f["status"] == "rejected").collect();
    let tasks = state.db.list_agent_tasks(id).await?;
    let test_runs = state.db.list_test_runs(id).await?;
    let is_mock = review.is_mock();
    Ok(Json(with(
        to_value(&review),
        json!({
            "pull_request": pr, "repo": dto::repo_ref(&repo), "findings": all, "rejected": rejected,
            "tasks": tasks, "test_runs": test_runs, "is_mock": is_mock,
            "mock_label": if is_mock { Some("Mock AI — not real model analysis") } else { None },
        }),
    )))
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
    if !matches!(repo.provider.as_str(), "github" | "gitlab" | "bitbucket") {
        return Err(ApiError::invalid("posting is only available for GitHub, GitLab and Bitbucket repositories"));
    }
    if review.status != "succeeded" {
        return Err(ApiError::conflict("review has not finished successfully"));
    }
    if !crate::repo_access::can_post(&state, &repo) {
        return Err(ApiError::invalid(
            "this repository is read-only in MANTIS (the GitHub App is not installed on it), so reviews stay in the dashboard",
        ));
    }
    let (job, _) = jobs::enqueue_post(&state, id).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"job": job.id}))))
}

pub async fn task_events(State(state): State<AppState>, auth: Auth, Path((id, task_id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<Value>> {
    review_for(&state, &auth, id).await?;
    Ok(Json(to_value(&state.db.list_agent_events(id, task_id).await?)))
}

pub async fn test_runs(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    review_for(&state, &auth, id).await?;
    Ok(Json(to_value(&state.db.list_test_runs(id).await?)))
}

pub async fn get_test_run(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let tr = state.db.get_test_run(id).await?;
    repo_for(&state, &auth, tr.repo_id).await.map_err(|_| ApiError::not_found(format!("test run {id}")))?;
    Ok(Json(to_value(&tr)))
}

#[derive(Deserialize, Validate)]
pub struct FindingsQuery {
    repo: Option<Uuid>,
    pr: Option<Uuid>,
    review: Option<Uuid>,
    severity: Option<String>,
    status: Option<String>,
    category: Option<String>,
    source: Option<String>,
    #[validate(length(max = 500))]
    q: Option<String>,
    include_superseded: Option<bool>,
    #[validate(range(min = 1, max = 1000))]
    limit: Option<i64>,
    #[validate(range(min = 0))]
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
    let ids: Vec<Uuid> = rows.iter().map(|r| r.finding.id).collect();
    let mine: std::collections::HashMap<Uuid, Option<String>> =
        state.db.vote_counts(&ids, Some(auth.user.id)).await?.into_iter().map(|v| (v.finding_id, v.mine)).collect();
    let out: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let votes = mantis_db::findings::VoteCounts {
                finding_id: r.finding.id,
                upvotes: r.upvotes,
                downvotes: r.downvotes,
                mine: mine.get(&r.finding.id).cloned().flatten(),
            };
            let extra = json!({
                "pr": {"id": r.finding.pr_id, "number": r.pr_number, "title": r.pr_title},
                "repo": {"id": r.finding.repo_id, "provider": r.repo_provider, "owner": r.repo_owner, "name": r.repo_name},
            });
            with(dto::finding_record(r.finding, Some(&votes)), extra)
        })
        .collect();
    Ok(Json(Value::Array(out)))
}

async fn finding_in_org(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<mantis_db::FindingRow> {
    let f = state.db.get_finding(id).await?;
    repo_for(state, auth, f.repo_id).await.map_err(|_| ApiError::not_found(format!("finding {id}")))?;
    Ok(f)
}

#[derive(Deserialize, Validate)]
pub struct FindingPatch {
    status: FindingStatus,
}

pub async fn patch_finding(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    JsonBody(b): JsonBody<FindingPatch>,
) -> ApiResult<Json<Value>> {
    auth.require(Role::Member)?;
    finding_in_org(&state, &auth, id).await?;
    let row = state.db.update_finding_status(id, b.status).await?;
    Ok(Json(dto::finding_records(&state, vec![row], Some(auth.user.id)).await?.remove(0)))
}

#[derive(Deserialize, Validate)]
pub struct FeedbackBody {
    #[validate(custom(function = "crate::validation::feedback_kind"))]
    kind: String,
    #[validate(length(max = 4000))]
    comment: Option<String>,
}

pub async fn finding_feedback(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    JsonBody(b): JsonBody<FeedbackBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Role::Member)?;
    finding_in_org(&state, &auth, id).await?;
    let fb = state.db.add_feedback(id, Some(auth.user.id), None, &b.kind, b.comment.as_deref()).await?;
    let rec = dto::finding_records(&state, vec![state.db.get_finding(id).await?], Some(auth.user.id)).await?.remove(0);
    Ok((StatusCode::CREATED, Json(with(rec, json!({"feedback_record": fb})))))
}

/// One-click fix hand-off (Cursor Bugbot / Greptile style): an agent-ready
/// prompt, Cursor prompt deeplinks, a Claude Code command and — when the
/// finding carries a concrete replacement — a `git apply`-able patch against
/// the reviewed head revision.
pub async fn finding_fix(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    use mantis_core::fix;
    let row = finding_in_org(&state, &auth, id).await?;
    let repo = state.db.get_repo(row.repo_id).await?;
    let pr = state.db.get_pull_request(row.pr_id).await?;
    let review = state.db.get_review(row.review_id).await?;
    let f = row.into_finding()?;
    let ctx = mantis_core::FixContext {
        repo: format!("{}/{}", repo.owner, repo.name),
        branch: Some(pr.head_ref.clone()),
        head_sha: Some(review.head_sha.clone()),
    };
    let prompt = fix::fix_prompt(&f, &ctx);
    let patch = match f.suggested_fix.as_ref().and_then(|x| x.replacement.as_ref().map(|r| (x, r))) {
        Some((x, replacement)) => {
            let git = repo_access::open_repo(&state, &repo)?;
            let path = x.location.path.clone();
            let head = review.head_sha.clone();
            let original =
                tokio::task::spawn_blocking(move || git.read_file(&head, &path)).await.map_err(|e| ApiError::internal(e.to_string()))??;
            original.and_then(|bytes| {
                fix::unified_patch(
                    &x.location.path,
                    &String::from_utf8_lossy(&bytes),
                    x.location.lines.start,
                    x.location.lines.end,
                    replacement,
                )
            })
        }
        None => None,
    };
    Ok(Json(json!({
        "finding_id": id,
        "prompt": prompt,
        "cursor_url": fix::cursor_app_link(&prompt),
        "cursor_web_url": fix::cursor_web_link(&prompt),
        "claude_code_command": fix::claude_code_command(&prompt),
        "patch": patch,
        "patch_filename": format!("mantis-fix-{}.patch", &id.simple().to_string()[..8]),
        "branch": pr.head_ref,
        "head_sha": review.head_sha,
    })))
}

#[derive(Deserialize, Validate)]
pub struct RulesQuery {
    repo: Option<Uuid>,
}

pub async fn list_rules(State(state): State<AppState>, auth: Auth, Q(q): Q<RulesQuery>) -> ApiResult<Json<Value>> {
    if let Some(r) = q.repo {
        repo_for(&state, &auth, r).await?;
    }
    Ok(Json(to_value(&state.db.list_rules(auth.org_id(), q.repo).await?)))
}

#[derive(Deserialize, Validate)]
pub struct CreateRuleBody {
    #[validate(length(min = 1, max = 2000))]
    text: String,
    repo_id: Option<Uuid>,
    #[serde(default)]
    #[validate(length(max = 50))]
    scope: Vec<String>,
    severity: Option<Severity>,
    enabled: Option<bool>,
}

pub async fn create_rule(
    State(state): State<AppState>,
    auth: Auth,
    JsonBody(b): JsonBody<CreateRuleBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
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
    Ok((StatusCode::CREATED, Json(to_value(&rule))))
}

async fn rule_in_org(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<()> {
    if state.db.get_rule(id).await?.org_id != auth.org_id() {
        return Err(ApiError::not_found(format!("rule {id}")));
    }
    Ok(())
}

#[derive(Deserialize, Validate)]
pub struct RulePatchBody {
    #[validate(length(min = 1, max = 2000))]
    text: Option<String>,
    #[validate(length(max = 50))]
    scope: Option<Vec<String>>,
    severity: Option<Severity>,
    enabled: Option<bool>,
}

pub async fn patch_rule(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    JsonBody(b): JsonBody<RulePatchBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Role::Member)?;
    rule_in_org(&state, &auth, id).await?;
    let rule = state.db.update_rule(id, &RulePatch { text: b.text, scope: b.scope, severity: b.severity, enabled: b.enabled }).await?;
    Ok(Json(to_value(&rule)))
}

pub async fn delete_rule(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    auth.require(Role::Member)?;
    rule_in_org(&state, &auth, id).await?;
    state.db.delete_rule(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, Validate)]
pub struct AnalyticsQuery {
    repo: Option<Uuid>,
    #[validate(range(min = 1, max = 365))]
    days: Option<i32>,
    #[validate(length(max = 32))]
    metric: Option<String>,
}

async fn scope(state: &AppState, auth: &Auth, q: &AnalyticsQuery) -> ApiResult<Scope> {
    if let Some(r) = q.repo {
        repo_for(state, auth, r).await?;
    }
    Ok(Scope { org_id: auth.org_id(), repo_id: q.repo, days: q.days.unwrap_or(30).clamp(1, 365) })
}

fn bucket_map(b: Vec<mantis_db::analytics::Bucket>) -> serde_json::Map<String, Value> {
    b.into_iter().map(|b| (b.key, json!(b.count))).collect()
}

pub async fn analytics_overview(State(state): State<AppState>, auth: Auth, Q(q): Q<AnalyticsQuery>) -> ApiResult<Json<Value>> {
    let s = scope(&state, &auth, &q).await?;
    let o = state.db.analytics_overview(s).await?;
    let top: Vec<Value> = state
        .db
        .repo_breakdown(s)
        .await?
        .into_iter()
        .map(|r| {
            let rate = if r.findings > 0 { Some(r.addressed as f64 / r.findings as f64) } else { None };
            json!({"repo_id": r.repo_id, "full_name": r.repo_full_name, "reviews": r.reviews, "findings": r.findings,
                   "critical_high": r.critical_high, "addressed_rate": rate})
        })
        .collect();
    Ok(Json(json!({
        "days": o.days,
        "reviews": o.reviews,
        "reviews_failed": o.reviews_failed,
        "mock_reviews": o.mock_reviews,
        "prs_reviewed": o.prs_reviewed,
        "findings_total": o.findings_total,
        "findings_by_severity": bucket_map(o.findings_by_severity),
        "findings_by_category": bucket_map(state.db.findings_breakdown(s, "category").await?),
        "findings_by_source": bucket_map(state.db.findings_breakdown(s, "source").await?),
        "addressed_rate": o.addressed_rate,
        "upvote_ratio": o.upvote_ratio,
        "avg_time_to_merge_hours": o.avg_time_to_merge_hours,
        "runtime_reproduced": o.runtime_reproduced,
        "upvotes": o.upvotes,
        "downvotes": o.downvotes,
        "top_repos": top,
        "ratings": state.db.comment_ratings(s).await?,
    })))
}

/// `metric`: reviews | findings (keyed by severity) | addressed_rate | feedback (upvotes/downvotes),
/// plus prs_merged / critical_high. Zero-filled per day.
pub async fn analytics_timeseries(State(state): State<AppState>, auth: Auth, Q(q): Q<AnalyticsQuery>) -> ApiResult<Json<Value>> {
    let s = scope(&state, &auth, &q).await?;
    let metric = q.metric.clone().unwrap_or_else(|| "reviews".into());
    let today = chrono::Utc::now().date_naive();
    let days: Vec<chrono::NaiveDate> = (0..s.days).rev().map(|i| today - chrono::Duration::days(i as i64)).collect();
    let (series, mut points): (Vec<String>, Vec<serde_json::Map<String, Value>>) = match metric.as_str() {
        "findings" | "feedback" | "addressed_rate" => {
            let series: Vec<String> = match metric.as_str() {
                "findings" => ["critical", "high", "medium", "low", "info"].map(String::from).to_vec(),
                "feedback" => vec!["upvotes".into(), "downvotes".into()],
                _ => vec!["value".into()],
            };
            let rows = state.db.analytics_daily_keyed(s, &metric).await?;
            let zero = if metric == "addressed_rate" { Value::Null } else { json!(0) };
            let pts = days
                .iter()
                .map(|d| {
                    let mut m = serde_json::Map::new();
                    for k in &series {
                        let v = rows.iter().find(|r| r.day == *d && &r.key == k).map(|r| json!(r.value)).unwrap_or(zero.clone());
                        m.insert(k.clone(), v);
                    }
                    m
                })
                .collect();
            (series, pts)
        }
        _ => {
            let rows = state.db.analytics_timeseries(s, &metric).await?;
            let pts = days
                .iter()
                .map(|d| {
                    let mut m = serde_json::Map::new();
                    m.insert("value".into(), json!(rows.iter().find(|r| r.day == *d).map(|r| r.value).unwrap_or(0.0)));
                    m
                })
                .collect();
            (vec!["value".into()], pts)
        }
    };
    for (p, d) in points.iter_mut().zip(&days) {
        p.insert("date".into(), json!(d.to_string()));
    }
    Ok(Json(json!({"metric": metric, "series": series, "points": points})))
}
