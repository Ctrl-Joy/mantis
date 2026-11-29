//! Webhook deliveries (idempotent on the provider's delivery id).

use crate::{db_err, models::*, Db};
use mantis_core::Result;
use serde_json::Value;

impl Db {
    /// Returns `true` if this delivery should be processed: it is new, or an
    /// earlier attempt with the same id failed (redeliveries of failed
    /// deliveries are reclaimed). `false` for a delivery that was already
    /// received, processed or ignored.
    pub async fn record_webhook_delivery(
        &self,
        delivery_id: &str,
        provider: &str,
        event: &str,
        action: Option<&str>,
        repo_full_name: Option<&str>,
        payload: &Value,
    ) -> Result<bool> {
        let r = sqlx::query(
            "INSERT INTO webhook_deliveries (delivery_id, provider, event, action, repo_full_name, payload)
             VALUES ($1,$2,$3,$4,$5,$6)
             ON CONFLICT (delivery_id) DO UPDATE SET
               status = 'received', detail = NULL, payload = EXCLUDED.payload, received_at = now()
             WHERE webhook_deliveries.status = 'failed'",
        )
        .bind(delivery_id)
        .bind(provider)
        .bind(event)
        .bind(action)
        .bind(repo_full_name)
        .bind(payload)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(r.rows_affected() == 1)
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
}
