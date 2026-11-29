//! Job kinds, payloads and enqueue helpers shared by the API, webhooks and workers.

use crate::{events, state::AppState};
use mantis_core::{ProgressEvent, Result};
use mantis_db::{Job, NewJob, PullRequestRow, ReviewRow};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

pub const INDEX_REPO: &str = "index_repo";
pub const REVIEW_PR: &str = "review_pr";
pub const POST_REVIEW: &str = "post_review";
pub const SYNC_INSTALLATION: &str = "sync_installation";
pub const REBUILD_KNOWLEDGE: &str = "rebuild_knowledge";
pub const POLL_REACTIONS: &str = "poll_reactions";
pub const REPLY_COMMAND: &str = "reply_command";
/// `@mantis fix` / `@mantis fix all`: commit fixes to the PR branch.
pub const AUTOFIX: &str = "autofix";
/// `@mantis ask <question>`: answer in a reply on the pull request.
pub const ANSWER_QUESTION: &str = "answer_question";
/// Reconcile open PRs with reviews (catches webhooks missed while asleep/down).
pub const CATCH_UP: &str = "catch_up_reviews";

/// Every kind a worker claims. A kind missing here is enqueued but never run.
pub const ALL_KINDS: [&str; 10] = [
    INDEX_REPO,
    REVIEW_PR,
    POST_REVIEW,
    SYNC_INSTALLATION,
    REBUILD_KNOWLEDGE,
    POLL_REACTIONS,
    REPLY_COMMAND,
    AUTOFIX,
    ANSWER_QUESTION,
    CATCH_UP,
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexPayload {
    pub repo_id: Uuid,
    /// "full" | "incremental" (default: incremental when a previous index exists).
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewPayload {
    pub review_id: Uuid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewByNumberPayload {
    pub repo_id: Uuid,
    pub pr_number: i32,
    pub trigger: String,
    /// Re-review even if this head sha already has a successful review.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PostPayload {
    pub review_id: Uuid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncInstallationPayload {
    pub integration_id: Uuid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoPayload {
    pub repo_id: Uuid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplyPayload {
    pub repo_id: Uuid,
    pub pr_number: i32,
    pub comment_id: Option<i64>,
    pub body: String,
}

/// `@mantis ask`: the question and the comment it came from.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AskPayload {
    pub repo_id: Uuid,
    pub pr_number: i32,
    pub comment_id: i64,
    pub question: String,
    /// Login of the person who asked, so the answer can address them.
    #[serde(default)]
    pub asker: Option<String>,
}

pub async fn enqueue_answer(state: &AppState, p: AskPayload) -> Result<(Job, bool)> {
    let key = format!("ask:{}:{}", p.repo_id, p.comment_id);
    enqueue(state, &NewJob::new(ANSWER_QUESTION, serde_json::to_value(p).expect("json")).dedupe(key).priority(7).max_attempts(2)).await
}

/// `@mantis fix`: which findings to fix and who asked.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutofixPayload {
    pub repo_id: Uuid,
    pub pr_number: i32,
    /// The finding whose comment the request replied to; `None` = `fix all`.
    pub finding_id: Option<Uuid>,
    /// Login of the requester (the commit's co-author).
    pub requester: String,
    /// The requester may change the repository (checked when the command arrived).
    pub requester_can_write: bool,
}

/// Redis channel workers listen on to pick up new jobs immediately (polling
/// remains the fallback, so a lost wake-up only costs `MANTIS_JOB_POLL_MS`).
pub const WAKE_CHANNEL: &str = "mantis:jobs:wake";

/// The webhook delivery a handler is running for. Each job it enqueues is
/// recorded as that delivery's n-th effect, so a redelivery (after a failure
/// half-way) skips the jobs already enqueued and only does the rest.
pub struct DeliveryScope {
    id: String,
    next: std::sync::atomic::AtomicU32,
}

tokio::task_local! {
    static DELIVERY: DeliveryScope;
}

/// Run a webhook handler with its delivery id in scope (see [`DeliveryScope`]).
pub async fn for_delivery<F: std::future::Future>(delivery_id: &str, f: F) -> F::Output {
    DELIVERY.scope(DeliveryScope { id: delivery_id.to_string(), next: Default::default() }, f).await
}

/// Inside [`for_delivery`], claim the next delivery step for a non-job effect
/// (e.g. a rule): returns the delivery id and the effect key `<n>:<kind>`.
/// Outside a delivery, `None`.
pub fn delivery_step(kind: &str) -> Option<(String, String)> {
    DELIVERY.try_with(|d| (d.id.clone(), format!("{}:{kind}", d.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst)))).ok()
}

/// Persist a job (Postgres is the queue of record) and wake idle workers.
/// Inside [`for_delivery`], the job is enqueued at most once per delivery step.
pub async fn enqueue(state: &AppState, job: &NewJob) -> Result<(Job, bool)> {
    let scoped = DELIVERY.try_with(|d| (d.id.clone(), d.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst))).ok();
    let out = match scoped {
        Some((delivery, n)) => state.db.enqueue_for_delivery(&delivery, &format!("{n}:{}", job.kind), job).await?,
        None => state.db.enqueue(job).await?,
    };
    state.events.publish_raw(WAKE_CHANNEL, &serde_json::json!({"kind": out.0.kind, "id": out.0.id})).await;
    Ok(out)
}

pub async fn enqueue_index(state: &AppState, repo_id: Uuid, mode: Option<&str>) -> Result<(Job, bool)> {
    let payload = serde_json::to_value(IndexPayload { repo_id, mode: mode.map(str::to_string) }).expect("json");
    enqueue(state, &NewJob::new(INDEX_REPO, payload).dedupe(format!("index:{repo_id}")).priority(5)).await
}

pub async fn enqueue_knowledge(state: &AppState, repo_id: Uuid) -> Result<(Job, bool)> {
    enqueue(state, &NewJob::new(REBUILD_KNOWLEDGE, json!({"repo_id": repo_id})).dedupe(format!("knowledge:{repo_id}"))).await
}

/// Create a queued review for the PR's current head and enqueue it. If a review of
/// the same head is already queued/running, returns that one instead.
pub async fn enqueue_review(state: &AppState, org_id: Option<Uuid>, pr: &PullRequestRow, trigger: &str) -> Result<(ReviewRow, Job, bool)> {
    let review = state.db.create_review(pr.id, pr.repo_id, &pr.head_sha, &pr.base_sha, trigger).await?;
    let payload = serde_json::to_value(ReviewPayload { review_id: review.id }).expect("json");
    let (job, inserted) =
        enqueue(state, &NewJob::new(REVIEW_PR, payload).dedupe(format!("review:{}:{}", pr.id, pr.head_sha)).priority(10)).await?;
    if !inserted {
        state.db.delete_review(review.id).await?;
        let existing_id: Uuid = serde_json::from_value(job.payload["review_id"].clone())
            .map_err(|_| mantis_core::MantisError::Internal("job payload missing review_id".into()))?;
        let existing = state.db.get_review(existing_id).await?;
        return Ok((existing, job, false));
    }
    let ev = ProgressEvent::Stage { stage: "queued".into(), message: format!("Review queued ({trigger})") };
    state.events.publish(&events::review_channel(review.id), org_id, "review", review.id, &ev).await;
    Ok((review, job, true))
}

pub async fn enqueue_review_by_number(state: &AppState, repo_id: Uuid, pr_number: i32, trigger: &str, force: bool) -> Result<(Job, bool)> {
    let payload = serde_json::to_value(ReviewByNumberPayload { repo_id, pr_number, trigger: trigger.into(), force }).expect("json");
    enqueue(state, &NewJob::new(REVIEW_PR, payload).dedupe(format!("review-num:{repo_id}:{pr_number}")).priority(10)).await
}

pub async fn enqueue_post(state: &AppState, review_id: Uuid) -> Result<(Job, bool)> {
    enqueue(state, &NewJob::new(POST_REVIEW, json!({"review_id": review_id})).dedupe(format!("post:{review_id}")).priority(8)).await
}

pub async fn enqueue_sync_installation(state: &AppState, integration_id: Uuid) -> Result<(Job, bool)> {
    enqueue(
        state,
        &NewJob::new(SYNC_INSTALLATION, json!({"integration_id": integration_id})).dedupe(format!("sync:{integration_id}")).priority(6),
    )
    .await
}

/// One autofix per PR at a time: a second request while one runs gets the running job.
pub async fn enqueue_autofix(state: &AppState, p: AutofixPayload) -> Result<(Job, bool)> {
    let key = format!("autofix:{}:{}", p.repo_id, p.pr_number);
    enqueue(state, &NewJob::new(AUTOFIX, serde_json::to_value(p).expect("json")).dedupe(key).priority(7).max_attempts(1)).await
}

pub async fn enqueue_reply(state: &AppState, p: ReplyPayload) -> Result<(Job, bool)> {
    enqueue(state, &NewJob::new(REPLY_COMMAND, serde_json::to_value(p).expect("json")).priority(7)).await
}

#[cfg(test)]
mod kind_tests {
    use super::*;

    #[test]
    fn workers_claim_every_job_kind() {
        for k in
            [INDEX_REPO, REVIEW_PR, POST_REVIEW, SYNC_INSTALLATION, REBUILD_KNOWLEDGE, POLL_REACTIONS, REPLY_COMMAND, AUTOFIX, CATCH_UP]
        {
            assert!(ALL_KINDS.contains(&k), "{k} is not claimed by workers");
        }
    }
}
