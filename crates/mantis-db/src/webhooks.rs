//! Webhook deliveries (idempotent on the provider's delivery id).

use crate::{db_err, models::*, Db};
use mantis_core::Result;
use serde_json::Value;

/// What to do with a webhook delivery (see [`Db::claim_webhook_delivery`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryClaim {
    /// New, failed or stale: handle it now.
    Process,
    /// An earlier attempt is `received` and not yet stale: ask the sender to retry later.
    InProgress,
    /// Already processed or ignored: a duplicate.
    Done,
}

/// How long a delivery may stay `received` before a redelivery reclaims it.
/// Handlers only enqueue jobs and finish in well under a second.
pub const STALE_DELIVERY: &str = "10 minutes";

impl Db {
    /// `true` if this delivery should be processed now (see [`Db::claim_webhook_delivery`]).
    #[allow(clippy::too_many_arguments)]
    pub async fn record_webhook_delivery(
        &self,
        delivery_id: &str,
        provider: &str,
        event: &str,
        action: Option<&str>,
        repo_full_name: Option<&str>,
        payload: &Value,
    ) -> Result<bool> {
        Ok(self.claim_webhook_delivery(delivery_id, provider, event, action, repo_full_name, payload).await? == DeliveryClaim::Process)
    }

    /// Record a delivery and decide what to do with it: process it if it is
    /// new, if an earlier attempt failed, or if an earlier attempt has been
    /// `received` for longer than [`STALE_DELIVERY`] (its final status write
    /// never happened). A delivery still `received` within that time may be
    /// mid-flight, or may have lost both its handler and its status write:
    /// [`DeliveryClaim::InProgress`] tells the caller to ask the sender to retry
    /// later, so a redelivery is never mistaken for finished work. Processed and
    /// ignored deliveries are [`DeliveryClaim::Done`]. Jobs a reclaimed delivery
    /// already enqueued are not enqueued again (see [`Db::enqueue_for_delivery`]).
    pub async fn claim_webhook_delivery(
        &self,
        delivery_id: &str,
        provider: &str,
        event: &str,
        action: Option<&str>,
        repo_full_name: Option<&str>,
        payload: &Value,
    ) -> Result<DeliveryClaim> {
        let r = sqlx::query(
            "INSERT INTO webhook_deliveries (delivery_id, provider, event, action, repo_full_name, payload)
             VALUES ($1,$2,$3,$4,$5,$6)
             ON CONFLICT (delivery_id) DO UPDATE SET
               status = 'received', detail = NULL, payload = EXCLUDED.payload, received_at = now()
             WHERE webhook_deliveries.status = 'failed'
                OR (webhook_deliveries.status = 'received' AND webhook_deliveries.received_at < now() - $7::interval)",
        )
        .bind(delivery_id)
        .bind(provider)
        .bind(event)
        .bind(action)
        .bind(repo_full_name)
        .bind(payload)
        .bind(STALE_DELIVERY)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if r.rows_affected() == 1 {
            return Ok(DeliveryClaim::Process);
        }
        let status: Option<String> = sqlx::query_scalar("SELECT status FROM webhook_deliveries WHERE delivery_id=$1")
            .bind(delivery_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(match status.as_deref() {
            Some("received") => DeliveryClaim::InProgress,
            _ => DeliveryClaim::Done,
        })
    }

    pub async fn set_webhook_status(&self, delivery_id: &str, status: &str, detail: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE webhook_deliveries SET status=$2, detail=$3 WHERE delivery_id=$1")
            .bind(delivery_id)
            .bind(status)
            .bind(detail)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    pub async fn get_webhook_delivery(&self, delivery_id: &str) -> Result<Option<WebhookDeliveryRow>> {
        sqlx::query_as::<_, WebhookDeliveryRow>("SELECT * FROM webhook_deliveries WHERE delivery_id=$1")
            .bind(delivery_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn list_webhook_deliveries(&self, limit: i64) -> Result<Vec<WebhookDeliveryRow>> {
        sqlx::query_as::<_, WebhookDeliveryRow>("SELECT * FROM webhook_deliveries ORDER BY received_at DESC LIMIT $1")
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }

    /// Enqueue `j` as effect `effect` of webhook delivery `delivery_id`, once:
    /// if that delivery already enqueued this effect (an earlier attempt that
    /// failed later on), returns that job and `false` instead. The job and the
    /// effect record are written in one transaction.
    pub async fn enqueue_for_delivery(&self, delivery_id: &str, effect: &str, j: &crate::jobs::NewJob) -> Result<(crate::jobs::Job, bool)> {
        use crate::jobs::Job;
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let done: Option<uuid::Uuid> =
            sqlx::query_scalar("SELECT job_id FROM webhook_effects WHERE delivery_id=$1 AND effect=$2 FOR UPDATE")
                .bind(delivery_id)
                .bind(effect)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?;
        if let Some(id) = done {
            let job = sqlx::query_as::<_, Job>("SELECT * FROM jobs WHERE id=$1").bind(id).fetch_optional(&mut *tx).await.map_err(db_err)?;
            tx.commit().await.map_err(db_err)?;
            if let Some(job) = job {
                return Ok((job, false));
            }
            // The job row is gone (pruned): treat the effect as done.
            return Err(mantis_core::MantisError::Conflict(format!("effect {effect} of delivery {delivery_id} already ran")));
        }
        let inserted = sqlx::query_as::<_, Job>(
            "INSERT INTO jobs (id, kind, payload, status, priority, max_attempts, run_at, dedupe_key)
             VALUES ($1,$2,$3,'queued',$4,$5,COALESCE($6, now()),$7)
             ON CONFLICT (dedupe_key) WHERE dedupe_key IS NOT NULL AND status IN ('queued','running')
             DO NOTHING
             RETURNING *",
        )
        .bind(uuid::Uuid::new_v4())
        .bind(&j.kind)
        .bind(&j.payload)
        .bind(j.priority)
        .bind(j.max_attempts.max(1))
        .bind(j.run_at)
        .bind(&j.dedupe_key)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let (job, fresh) = match inserted {
            Some(job) => (job, true),
            None => {
                let existing =
                    sqlx::query_as::<_, Job>("SELECT * FROM jobs WHERE dedupe_key=$1 AND status IN ('queued','running') LIMIT 1")
                        .bind(&j.dedupe_key)
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db_err)?
                        .ok_or_else(|| mantis_core::MantisError::Conflict("enqueue raced on dedupe key".into()))?;
                (existing, false)
            }
        };
        sqlx::query("INSERT INTO webhook_effects (delivery_id, effect, job_id) VALUES ($1,$2,$3)")
            .bind(delivery_id)
            .bind(effect)
            .bind(job.id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok((job, fresh))
    }
}
