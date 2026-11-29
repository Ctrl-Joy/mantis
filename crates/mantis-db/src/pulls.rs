//! Pull requests, reviews, agent tasks and agent events.

use crate::{db_err, enum_str, models::*, to_json, Db};
use chrono::{DateTime, Utc};
use mantis_core::{AgentEvent, AgentResult, AgentTask, MantisError, Result, ReviewOutcome};
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Default)]
pub struct UpsertPullRequest {
    pub repo_id: Uuid,
    /// None = allocate the next number for the repo (local PRs).
    pub number: Option<i32>,
    pub title: String,
    pub body: String,
    pub author: String,
    pub base_ref: String,
    pub head_ref: String,
    pub base_sha: String,
    pub head_sha: String,
    pub state: String,
    pub draft: bool,
    pub url: Option<String>,
    pub labels: Vec<String>,
    pub additions: i32,
    pub deletions: i32,
    pub changed_files: i32,
    pub merged_at: Option<DateTime<Utc>>,
    pub closed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default)]
pub struct PullFilter {
    pub org_id: Option<Uuid>,
    pub repo_id: Option<Uuid>,
    pub state: Option<String>,
    pub limit: i64,
    pub offset: i64,
}

/// PR listing row with its latest review summary.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct PullListRow {
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub pr: PullRequestRow,
    pub repo_full_name: String,
    pub latest_review_id: Option<Uuid>,
    pub latest_review_status: Option<String>,
    pub latest_merge_score: Option<i16>,
    pub open_findings: i64,
    pub review_count: i64,
}

impl Db {
    // ───── pull requests ─────
    pub async fn upsert_pull_request(&self, p: &UpsertPullRequest) -> Result<PullRequestRow> {
        const COLS: &str = "repo_id, title, body, author, base_ref, head_ref, base_sha, head_sha, state, draft,
                            url, labels, additions, deletions, changed_files, merged_at, closed_at";
        const CONFLICT: &str = "ON CONFLICT (repo_id, number) DO UPDATE SET
               title=EXCLUDED.title, body=EXCLUDED.body, base_ref=EXCLUDED.base_ref, head_ref=EXCLUDED.head_ref,
               base_sha=EXCLUDED.base_sha, head_sha=EXCLUDED.head_sha, state=EXCLUDED.state, draft=EXCLUDED.draft,
               url=COALESCE(EXCLUDED.url, pull_requests.url), labels=EXCLUDED.labels, additions=EXCLUDED.additions,
               deletions=EXCLUDED.deletions, changed_files=EXCLUDED.changed_files,
               merged_at=COALESCE(EXCLUDED.merged_at, pull_requests.merged_at),
               closed_at=EXCLUDED.closed_at, updated_at=now()
             RETURNING *";
        // Local PRs: allocate MAX(number)+1, retrying on a concurrent conflict.
        for _ in 0..5 {
            let sql = match p.number {
                Some(_) => format!(
                    "INSERT INTO pull_requests (id, number, {COLS})
                     VALUES ($1, $2, $3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19) {CONFLICT}"
                ),
                None => format!(
                    "INSERT INTO pull_requests (id, number, {COLS})
                     SELECT $1, COALESCE((SELECT MAX(number) FROM pull_requests WHERE repo_id=$3), 0) + 1 + 0*COALESCE($2,0),
                            $3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19
                     RETURNING *"
                ),
            };
            let res = sqlx::query_as::<_, PullRequestRow>(&sql)
                .bind(Uuid::new_v4())
                .bind(p.number)
                .bind(p.repo_id)
                .bind(&p.title)
                .bind(&p.body)
                .bind(&p.author)
                .bind(&p.base_ref)
                .bind(&p.head_ref)
                .bind(&p.base_sha)
                .bind(&p.head_sha)
                .bind(&p.state)
                .bind(p.draft)
                .bind(&p.url)
                .bind(&p.labels)
                .bind(p.additions)
                .bind(p.deletions)
                .bind(p.changed_files)
                .bind(p.merged_at)
                .bind(p.closed_at)
                .fetch_one(&self.pool)
                .await
                .map_err(db_err);
            match res {
                Err(MantisError::Conflict(_)) if p.number.is_none() => continue,
                other => return other,
            }
        }
        Err(MantisError::Conflict("could not allocate pull request number".into()))
    }

    pub async fn get_pull_request(&self, id: Uuid) -> Result<PullRequestRow> {
        sqlx::query_as::<_, PullRequestRow>("SELECT * FROM pull_requests WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MantisError::NotFound(format!("pull request {id}")))
    }

    pub async fn find_pull_request(&self, repo_id: Uuid, number: i32) -> Result<Option<PullRequestRow>> {
        sqlx::query_as::<_, PullRequestRow>("SELECT * FROM pull_requests WHERE repo_id=$1 AND number=$2")
            .bind(repo_id)
            .bind(number)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn list_pull_requests(&self, f: &PullFilter) -> Result<Vec<PullListRow>> {
        sqlx::query_as::<_, PullListRow>(
            "SELECT p.*, r.owner || '/' || r.name AS repo_full_name,
                    lr.id AS latest_review_id, lr.status AS latest_review_status, lr.merge_score AS latest_merge_score,
                    (SELECT count(*) FROM findings f WHERE f.pr_id = p.id AND f.status='open') AS open_findings,
                    (SELECT count(*) FROM reviews rv WHERE rv.pr_id = p.id) AS review_count
             FROM pull_requests p
             JOIN repositories r ON r.id = p.repo_id
             LEFT JOIN LATERAL (SELECT id, status, merge_score FROM reviews WHERE pr_id = p.id
                                ORDER BY created_at DESC LIMIT 1) lr ON true
             WHERE ($1::uuid IS NULL OR r.org_id = $1)
               AND ($2::uuid IS NULL OR p.repo_id = $2)
               AND ($3::text IS NULL OR p.state = $3)
             ORDER BY p.updated_at DESC
             LIMIT $4 OFFSET $5",
        )
        .bind(f.org_id)
        .bind(f.repo_id)
        .bind(&f.state)
        .bind(if f.limit <= 0 { 50 } else { f.limit.min(500) })
        .bind(f.offset.max(0))
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn set_pr_state(
        &self,
        id: Uuid,
        state: &str,
        merged_at: Option<DateTime<Utc>>,
        closed_at: Option<DateTime<Utc>>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE pull_requests SET state=$2, merged_at=COALESCE($3, merged_at), closed_at=$4, updated_at=now()
             WHERE id=$1",
        )
        .bind(id)
        .bind(state)
        .bind(merged_at)
        .bind(closed_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn set_pr_diff_stats(&self, id: Uuid, additions: i32, deletions: i32, changed_files: i32) -> Result<()> {
        sqlx::query("UPDATE pull_requests SET additions=$2, deletions=$3, changed_files=$4 WHERE id=$1")
            .bind(id)
            .bind(additions)
            .bind(deletions)
            .bind(changed_files)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    pub async fn set_summary_comment_id(&self, pr_id: Uuid, comment_id: &str) -> Result<()> {
        sqlx::query("UPDATE pull_requests SET summary_comment_id=$2 WHERE id=$1")
            .bind(pr_id)
            .bind(comment_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    // ───── reviews ─────
    pub async fn create_review(&self, pr_id: Uuid, repo_id: Uuid, head_sha: &str, base_sha: &str, trigger: &str) -> Result<ReviewRow> {
        sqlx::query_as::<_, ReviewRow>(
            "INSERT INTO reviews (id, pr_id, repo_id, head_sha, base_sha, trigger, status)
             VALUES ($1,$2,$3,$4,$5,$6,'queued') RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(pr_id)
        .bind(repo_id)
        .bind(head_sha)
        .bind(base_sha)
        .bind(trigger)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn get_review(&self, id: Uuid) -> Result<ReviewRow> {
        sqlx::query_as::<_, ReviewRow>("SELECT * FROM reviews WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MantisError::NotFound(format!("review {id}")))
    }

    pub async fn list_reviews_for_pr(&self, pr_id: Uuid) -> Result<Vec<ReviewRow>> {
        sqlx::query_as::<_, ReviewRow>("SELECT * FROM reviews WHERE pr_id=$1 ORDER BY created_at DESC")
            .bind(pr_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn count_reviews_for_pr(&self, pr_id: Uuid) -> Result<i64> {
        sqlx::query_scalar("SELECT count(*) FROM reviews WHERE pr_id=$1 AND status='succeeded'")
            .bind(pr_id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn mark_review_running(&self, id: Uuid) -> Result<bool> {
        Ok(sqlx::query(
            "UPDATE reviews SET status='running', started_at=COALESCE(started_at, now()), error=NULL
             WHERE id=$1 AND status IN ('queued','running')",
        )
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?
        .rows_affected()
            == 1)
    }

    pub async fn set_review_status(&self, id: Uuid, status: &str, error: Option<&str>) -> Result<()> {
        sqlx::query(
            "UPDATE reviews SET status=$2, error=$3,
               finished_at = CASE WHEN $2 IN ('succeeded','failed','cancelled') THEN now() ELSE finished_at END
             WHERE id=$1",
        )
        .bind(id)
        .bind(status)
        .bind(error)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    /// Request cancellation of a queued/running review. Returns false if already terminal.
    pub async fn cancel_review(&self, id: Uuid) -> Result<bool> {
        Ok(sqlx::query(
            "UPDATE reviews SET status='cancelled', finished_at=now()
             WHERE id=$1 AND status IN ('queued','running')",
        )
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?
        .rows_affected()
            == 1)
    }

    pub async fn review_status(&self, id: Uuid) -> Result<String> {
        sqlx::query_scalar("SELECT status FROM reviews WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MantisError::NotFound(format!("review {id}")))
    }

    /// Reviews that may have used a model since `since` (queued/cancelled and
    /// `skipped:*` reviews do not count), optionally only for repositories owned
    /// by `owner` (case-insensitive). `exclude` is the review being checked.
    pub async fn count_model_reviews(&self, since: chrono::DateTime<chrono::Utc>, owner: Option<&str>, exclude: Uuid) -> Result<i64> {
        sqlx::query_scalar(
            "SELECT count(*) FROM reviews r JOIN repositories p ON p.id = r.repo_id
             WHERE r.created_at >= $1 AND r.id <> $2
               AND r.status IN ('running','succeeded','failed')
               AND NOT EXISTS (SELECT 1 FROM unnest(r.providers) x WHERE x LIKE 'skipped:%')
               AND ($3::text IS NULL OR lower(p.owner) = lower($3))",
        )
        .bind(since)
        .bind(exclude)
        .bind(owner)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Store the outcome fields on the review row and mark it succeeded.
    pub async fn complete_review(&self, id: Uuid, outcome: &ReviewOutcome, providers: &[String]) -> Result<()> {
        sqlx::query(
            "UPDATE reviews SET status='succeeded', summary=$2, file_summaries=$3, merge_score=$4,
               diagram=$5, stats=$6, providers=$7, error=NULL, finished_at=now()
             WHERE id=$1",
        )
        .bind(id)
        .bind(&outcome.summary)
        .bind(to_json(&outcome.file_summaries)?)
        .bind(outcome.merge_score.0 as i16)
        .bind(&outcome.diagram)
        .bind(to_json(&outcome.stats)?)
        .bind(providers)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn set_review_size(&self, id: Uuid, report: &mantis_core::PrSizeReport) -> Result<()> {
        sqlx::query("UPDATE reviews SET size_report=$2 WHERE id=$1")
            .bind(id)
            .bind(to_json(report)?)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    /// Findings of a review hidden by feedback learning (rejected by the
    /// `suppressed_category` or `feedback_memory` validation check).
    pub async fn count_hidden_by_feedback(&self, review_id: Uuid) -> Result<i64> {
        sqlx::query_scalar(
            "SELECT count(*) FROM findings
             WHERE review_id = $1 AND status = 'rejected'
               AND EXISTS (SELECT 1 FROM jsonb_array_elements(COALESCE(validation->'checks', '[]'::jsonb)) c
                           WHERE c->>'name' IN ('suppressed_category', 'feedback_memory') AND (c->>'passed')::boolean = false)",
        )
        .bind(review_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn mark_review_posted(&self, id: Uuid) -> Result<()> {
        sqlx::query("UPDATE reviews SET posted=true WHERE id=$1").bind(id).execute(&self.pool).await.map_err(db_err)?;
        Ok(())
    }

    // ───── agent tasks & events ─────
    pub async fn insert_agent_task(&self, review_id: Uuid, t: &AgentTask) -> Result<()> {
        sqlx::query(
            "INSERT INTO agent_tasks (id, review_id, agent, scope, objective, depends_on, status, attempt)
             VALUES ($1,$2,$3,$4,$5,$6,'pending',$7)
             ON CONFLICT (id) DO UPDATE SET attempt = EXCLUDED.attempt",
        )
        .bind(t.id.0)
        .bind(review_id)
        .bind(t.agent.as_str())
        .bind(to_json(&t.scope)?)
        .bind(&t.objective)
        .bind(t.depends_on.iter().map(|d| d.0).collect::<Vec<_>>())
        .bind(t.attempt.max(1) as i32)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn mark_agent_task_started(&self, review_id: Uuid, t: &AgentTask) -> Result<()> {
        // Insert if the planner callback was skipped.
        self.insert_agent_task(review_id, t).await?;
        sqlx::query("UPDATE agent_tasks SET status='running', started_at=now(), attempt=$2 WHERE id=$1")
            .bind(t.id.0)
            .bind(t.attempt.max(1) as i32)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    pub async fn finish_agent_task(&self, r: &AgentResult) -> Result<()> {
        sqlx::query(
            "UPDATE agent_tasks SET status=$2, findings=$3, notes=$4, error=$5, finished_at=now(), duration_ms=$6
             WHERE id=$1",
        )
        .bind(r.task_id.0)
        .bind(enum_str(&r.status))
        .bind(r.findings.len() as i32)
        .bind(to_json(&r.notes)?)
        .bind(&r.error)
        .bind(r.duration_ms as i64)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn insert_agent_event(&self, e: &AgentEvent) -> Result<()> {
        sqlx::query("INSERT INTO agent_events (task_id, at, step) VALUES ($1,$2,$3)")
            .bind(e.task_id.0)
            .bind(e.at)
            .bind(to_json(&e.step)?)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    pub async fn list_agent_tasks(&self, review_id: Uuid) -> Result<Vec<AgentTaskRow>> {
        sqlx::query_as::<_, AgentTaskRow>("SELECT * FROM agent_tasks WHERE review_id=$1 ORDER BY started_at NULLS LAST, agent")
            .bind(review_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn list_agent_events(&self, review_id: Uuid, task_id: Uuid) -> Result<Vec<AgentEventRow>> {
        sqlx::query_as::<_, AgentEventRow>(
            "SELECT e.* FROM agent_events e JOIN agent_tasks t ON t.id = e.task_id
             WHERE t.review_id=$1 AND e.task_id=$2 ORDER BY e.id",
        )
        .bind(review_id)
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Review row as JSON-ready value with counts (used by polling fallback).
    pub async fn review_progress(&self, review_id: Uuid) -> Result<Value> {
        let row: (String, i64, i64) = sqlx::query_as(
            "SELECT r.status,
                    (SELECT count(*) FROM agent_tasks t WHERE t.review_id=r.id),
                    (SELECT count(*) FROM agent_tasks t WHERE t.review_id=r.id
                       AND t.status NOT IN ('pending','running'))
             FROM reviews r WHERE r.id=$1",
        )
        .bind(review_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| MantisError::NotFound(format!("review {review_id}")))?;
        Ok(serde_json::json!({"status": row.0, "total": row.1, "done": row.2}))
    }
}

impl Db {
    /// Remove a review that never ran (e.g. lost an enqueue dedupe race).
    pub async fn delete_review(&self, id: Uuid) -> Result<()> {
        sqlx::query("DELETE FROM reviews WHERE id=$1 AND status='queued'").bind(id).execute(&self.pool).await.map_err(db_err)?;
        Ok(())
    }

    /// Fingerprints on a PR that already have a posted SCM comment.
    pub async fn posted_fingerprints(&self, pr_id: Uuid) -> Result<Vec<String>> {
        sqlx::query_scalar("SELECT DISTINCT fingerprint FROM findings WHERE pr_id=$1 AND posted_comment_id IS NOT NULL")
            .bind(pr_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }
}
