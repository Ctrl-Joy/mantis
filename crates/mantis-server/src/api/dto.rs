//! Response shapes matching `web/src/api/types.ts`.

use crate::error::ApiResult;
use crate::state::AppState;
use mantis_db::{findings::VoteCounts, FindingRow, PullRequestRow, RepoRow, ReviewRow};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use uuid::Uuid;

pub fn to_value<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// Shallow-merge `extra` into object `base`.
pub fn with(base: Value, extra: Value) -> Value {
    match (base, extra) {
        (Value::Object(mut a), Value::Object(b)) => {
            a.extend(b);
            Value::Object(a)
        }
        (a, _) => a,
    }
}

pub fn repo_ref(r: &RepoRow) -> Value {
    json!({"id": r.id, "provider": r.provider, "owner": r.owner, "name": r.name})
}

/// Core `Finding` + record fields + vote counts.
pub fn finding_record(row: FindingRow, votes: Option<&VoteCounts>) -> Value {
    let (review_id, pr_id, repo_id, created_at, resolved_at) = (row.review_id, row.pr_id, row.repo_id, row.created_at, row.resolved_at);
    let core = match row.into_finding() {
        Ok(f) => to_value(&f),
        Err(e) => json!({"error": e.to_string()}),
    };
    with(
        core,
        json!({
            "review_id": review_id, "pr_id": pr_id, "repo_id": repo_id, "created_at": created_at, "resolved_at": resolved_at,
            "feedback": {
                "upvotes": votes.map(|v| v.upvotes).unwrap_or(0),
                "downvotes": votes.map(|v| v.downvotes).unwrap_or(0),
                "mine": votes.and_then(|v| v.mine.clone()),
            }
        }),
    )
}

pub async fn finding_records(state: &AppState, rows: Vec<FindingRow>, user: Option<Uuid>) -> ApiResult<Vec<Value>> {
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let votes: HashMap<Uuid, VoteCounts> = state.db.vote_counts(&ids, user).await?.into_iter().map(|v| (v.finding_id, v)).collect();
    Ok(rows
        .into_iter()
        .map(|r| {
            let v = votes.get(&r.id).cloned();
            finding_record(r, v.as_ref())
        })
        .collect())
}

pub async fn review_briefs(state: &AppState, reviews: &[ReviewRow]) -> ApiResult<HashMap<Uuid, Value>> {
    let ids: Vec<Uuid> = reviews.iter().map(|r| r.id).collect();
    let mut counts: HashMap<Uuid, Map<String, Value>> = HashMap::new();
    for (rid, sev, n) in state.db.finding_counts(&ids).await? {
        counts.entry(rid).or_default().insert(sev, json!(n));
    }
    Ok(reviews
        .iter()
        .map(|r| {
            (
                r.id,
                json!({
                    "id": r.id, "status": r.status, "merge_score": r.merge_score,
                    "finding_counts": counts.remove(&r.id).unwrap_or_default(),
                    "providers": r.providers, "created_at": r.created_at, "finished_at": r.finished_at,
                    "size_report": r.size_report,
                }),
            )
        })
        .collect())
}

/// PullRequest with `repo` and `latest_review` brief.
pub async fn pull_request(state: &AppState, pr: &PullRequestRow, repo: &RepoRow) -> ApiResult<Value> {
    let reviews = state.db.list_reviews_for_pr(pr.id).await?;
    let latest = reviews.first().cloned();
    let brief = match &latest {
        Some(r) => review_briefs(state, std::slice::from_ref(r)).await?.remove(&r.id),
        None => None,
    };
    Ok(with(to_value(pr), json!({"repo": repo_ref(repo), "latest_review": brief, "review_count": reviews.len()})))
}

pub fn job_label(kind: &str, payload: &Value) -> String {
    match kind {
        "index_repo" => {
            format!("Index repository{}", payload.get("mode").and_then(|m| m.as_str()).map(|m| format!(" ({m})")).unwrap_or_default())
        }
        "review_pr" => match payload.get("pr_number") {
            Some(n) => format!("Review PR #{n}"),
            None => "Review pull request".into(),
        },
        "post_review" => "Post review to GitHub".into(),
        "sync_installation" => "Sync GitHub installation".into(),
        "rebuild_knowledge" => "Rebuild knowledge base".into(),
        "poll_reactions" => "Poll comment reactions".into(),
        "reply_command" => "Reply to PR command".into(),
        other => other.to_string(),
    }
}
