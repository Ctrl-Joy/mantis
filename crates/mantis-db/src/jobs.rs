//! Durable Postgres job queue.
//!
//! * `enqueue` is idempotent on an *active* `dedupe_key` (queued/running): a
//!   duplicate returns the existing job (`inserted = false`).
//! * `claim` atomically locks up to `n` due jobs with `FOR UPDATE SKIP LOCKED`,
//!   so concurrent workers never claim the same job.
//! * `fail` retries with exponential backoff (`base * 2^(attempts-1)`, capped)
//!   until `max_attempts`, then marks the job failed.
//! * `reap_stale` returns jobs whose worker died (lock older than a threshold)
//!   to the queue (or fails them when out of attempts).

use crate::{db_err, Db};
use chrono::{DateTime, Utc};
use mantis_core::{JobId, MantisError, Result};
use serde::Serialize;
use serde_json::Value;
use sqlx::FromRow;
use std::time::Duration;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Job {
    pub id: Uuid,
    pub kind: String,
    pub payload: Value,
    pub status: String,
    pub priority: i16,
    pub attempts: i32,
    pub max_attempts: i32,
    pub run_at: DateTime<Utc>,
    pub locked_by: Option<String>,
    pub locked_at: Option<DateTime<Utc>>,
    pub dedupe_key: Option<String>,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

impl Job {
    pub fn job_id(&self) -> JobId {
        JobId(self.id)
    }
}

#[derive(Debug, Clone)]
pub struct NewJob {
    pub kind: String,
    pub payload: Value,
    pub dedupe_key: Option<String>,
    pub priority: i16,
    pub run_at: Option<DateTime<Utc>>,
    pub max_attempts: i32,
}

impl NewJob {
    pub fn new(kind: impl Into<String>, payload: Value) -> Self {
        Self { kind: kind.into(), payload, dedupe_key: None, priority: 0, run_at: None, max_attempts: 3 }
    }
    pub fn dedupe(mut self, key: impl Into<String>) -> Self {
        self.dedupe_key = Some(key.into());
        self
    }
    pub fn priority(mut self, p: i16) -> Self {
        self.priority = p;
        self
    }
    pub fn run_at(mut self, at: DateTime<Utc>) -> Self {
        self.run_at = Some(at);
        self
    }
    pub fn max_attempts(mut self, n: i32) -> Self {
        self.max_attempts = n.max(1);
        self
    }
}

/// Backoff policy for retries.
#[derive(Debug, Clone, Copy)]
pub struct Backoff {
    pub base: Duration,
    pub max: Duration,
}

impl Default for Backoff {
    fn default() -> Self {
        Self { base: Duration::from_secs(10), max: Duration::from_secs(3600) }
    }
}

impl Backoff {
    /// Delay before attempt `attempts + 1` (attempts already made ≥ 1).
    pub fn delay(&self, attempts: i32) -> Duration {
        let exp = (attempts.max(1) - 1).min(20) as u32;
        self.base.saturating_mul(2u32.saturating_pow(exp)).min(self.max)
    }
}

#[derive(Debug, Clone, Default, Serialize, FromRow)]
pub struct JobCounts {
    pub queued: i64,
    pub running: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub cancelled: i64,
}

impl Db {
    /// Enqueue a job. Returns `(job, inserted)`; with an active duplicate
    /// `dedupe_key`, returns the existing job and `false`.
    pub async fn enqueue(&self, j: &NewJob) -> Result<(Job, bool)> {
        for _ in 0..3 {
            let inserted = sqlx::query_as::<_, Job>(
                "INSERT INTO jobs (id, kind, payload, status, priority, max_attempts, run_at, dedupe_key)
                 VALUES ($1,$2,$3,'queued',$4,$5,COALESCE($6, now()),$7)
                 ON CONFLICT (dedupe_key) WHERE dedupe_key IS NOT NULL AND status IN ('queued','running')
                 DO NOTHING
                 RETURNING *",
            )
            .bind(Uuid::new_v4())
            .bind(&j.kind)
            .bind(&j.payload)
            .bind(j.priority)
            .bind(j.max_attempts.max(1))
            .bind(j.run_at)
            .bind(&j.dedupe_key)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if let Some(job) = inserted {
                return Ok((job, true));
            }
            let existing = sqlx::query_as::<_, Job>(
                "SELECT * FROM jobs WHERE dedupe_key=$1 AND status IN ('queued','running') LIMIT 1",
            )
            .bind(&j.dedupe_key)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if let Some(job) = existing {
                return Ok((job, false));
            }
            // The conflicting job finished between our two statements; retry the insert.
        }
        Err(MantisError::Conflict("enqueue raced repeatedly on dedupe key".into()))
    }

    /// Claim up to `n` due jobs of the given kinds (empty = any kind).
    pub async fn claim(&self, worker_id: &str, kinds: &[String], n: i64) -> Result<Vec<Job>> {
        sqlx::query_as::<_, Job>(
            "UPDATE jobs SET status='running', locked_by=$1, locked_at=now(), attempts=attempts+1
             WHERE id IN (
                SELECT id FROM jobs
                WHERE status='queued' AND run_at <= now()
                  AND (cardinality($2::text[]) = 0 OR kind = ANY($2))
                ORDER BY priority DESC, run_at, created_at
                LIMIT $3
                FOR UPDATE SKIP LOCKED)
             RETURNING *",
        )
        .bind(worker_id)
        .bind(kinds)
        .bind(n.max(1))
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Extend the lock of a long-running job so the reaper leaves it alone.
    /// Returns the job's current status (e.g. "cancelled" tells the worker to stop).
    pub async fn heartbeat(&self, id: Uuid, worker_id: &str) -> Result<String> {
        let status: Option<String> = sqlx::query_scalar(
            "UPDATE jobs SET locked_at = CASE WHEN status='running' AND locked_by=$2 THEN now() ELSE locked_at END
             WHERE id=$1 RETURNING status",
        )
        .bind(id)
        .bind(worker_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        status.ok_or_else(|| MantisError::NotFound(format!("job {id}")))
    }

    pub async fn complete(&self, id: Uuid) -> Result<()> {
        sqlx::query(
            "UPDATE jobs SET status='succeeded', finished_at=now(), locked_by=NULL, last_error=NULL
             WHERE id=$1 AND status='running'",
        )
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    /// Record a failure. Retries (with backoff) while `attempts < max_attempts` and
    /// `retryable`; otherwise marks failed. Returns the new status.
    pub async fn fail(&self, id: Uuid, error: &str, retryable: bool, backoff: Backoff) -> Result<String> {
        let job = self.get_job(id).await?;
        if job.status != "running" {
            return Ok(job.status);
        }
        let error = truncate(error, 4000);
        if retryable && job.attempts < job.max_attempts {
            let delay = backoff.delay(job.attempts);
            sqlx::query(
                "UPDATE jobs SET status='queued', locked_by=NULL, locked_at=NULL, last_error=$2,
                   run_at = now() + make_interval(secs => $3)
                 WHERE id=$1 AND status='running'",
            )
            .bind(id)
            .bind(&error)
            .bind(delay.as_secs_f64())
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            Ok("queued".into())
        } else {
            sqlx::query(
                "UPDATE jobs SET status='failed', locked_by=NULL, last_error=$2, finished_at=now()
                 WHERE id=$1 AND status='running'",
            )
            .bind(id)
            .bind(&error)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            Ok("failed".into())
        }
    }

    /// Requeue (or fail, if out of attempts) running jobs whose lock is older than `older_than`.
    pub async fn reap_stale(&self, older_than: Duration) -> Result<u64> {
        let r = sqlx::query(
            "UPDATE jobs SET
               status = CASE WHEN attempts < max_attempts THEN 'queued' ELSE 'failed' END,
               finished_at = CASE WHEN attempts < max_attempts THEN NULL ELSE now() END,
               last_error = 'worker lock expired (locked_by=' || COALESCE(locked_by,'?') || ')',
               locked_by = NULL, locked_at = NULL
             WHERE status='running' AND locked_at < now() - make_interval(secs => $1)",
        )
        .bind(older_than.as_secs_f64())
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(r.rows_affected())
    }

    /// Cancel a queued or running job. Running jobs observe it via `heartbeat`.
    pub async fn cancel(&self, id: Uuid) -> Result<bool> {
        Ok(sqlx::query(
            "UPDATE jobs SET status='cancelled', finished_at=now(), locked_by=NULL
             WHERE id=$1 AND status IN ('queued','running')",
        )
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?
        .rows_affected()
            == 1)
    }

    /// Cancel active jobs by dedupe key prefix / payload match (e.g. a review's job).
    pub async fn cancel_jobs_for(&self, kind: &str, payload_key: &str, value: &str) -> Result<u64> {
        Ok(sqlx::query(
            "UPDATE jobs SET status='cancelled', finished_at=now(), locked_by=NULL
             WHERE kind=$1 AND payload->>$2 = $3 AND status IN ('queued','running')",
        )
        .bind(kind)
        .bind(payload_key)
        .bind(value)
        .execute(&self.pool)
        .await
        .map_err(db_err)?
        .rows_affected())
    }

    pub async fn get_job(&self, id: Uuid) -> Result<Job> {
        sqlx::query_as::<_, Job>("SELECT * FROM jobs WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MantisError::NotFound(format!("job {id}")))
    }

    pub async fn list_jobs(&self, status: Option<&str>, limit: i64) -> Result<Vec<Job>> {
        sqlx::query_as::<_, Job>(
            "SELECT * FROM jobs WHERE ($1::text IS NULL OR status=$1) ORDER BY created_at DESC LIMIT $2",
        )
        .bind(status)
        .bind(limit.clamp(1, 1000))
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn job_counts(&self) -> Result<JobCounts> {
        sqlx::query_as::<_, JobCounts>(
            "SELECT count(*) FILTER (WHERE status='queued') AS queued,
                    count(*) FILTER (WHERE status='running') AS running,
                    count(*) FILTER (WHERE status='succeeded') AS succeeded,
                    count(*) FILTER (WHERE status='failed') AS failed,
                    count(*) FILTER (WHERE status='cancelled') AS cancelled
             FROM jobs",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backoff_grows_and_caps() {
        let b = Backoff { base: Duration::from_secs(10), max: Duration::from_secs(100) };
        assert_eq!(b.delay(1), Duration::from_secs(10));
        assert_eq!(b.delay(2), Duration::from_secs(20));
        assert_eq!(b.delay(3), Duration::from_secs(40));
        assert_eq!(b.delay(10), Duration::from_secs(100));
    }
}
