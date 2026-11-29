//! "Ask MANTIS" threads and messages.

use crate::{db_err, Db};
use chrono::{DateTime, Utc};
use mantis_core::{MantisError, Result};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ChatThreadRow {
    pub id: Uuid,
    pub org_id: Uuid,
    pub repo_id: Uuid,
    pub pr_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub origin: String,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ChatMessageRow {
    pub id: Uuid,
    pub thread_id: Uuid,
    pub role: String,
    pub content: String,
    pub sources: Value,
    pub providers: Vec<String>,
    pub status: String,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
}

impl Db {
    pub async fn create_chat_thread(
        &self,
        org_id: Uuid,
        repo_id: Uuid,
        pr_id: Option<Uuid>,
        user_id: Option<Uuid>,
        origin: &str,
        title: &str,
    ) -> Result<ChatThreadRow> {
        sqlx::query_as::<_, ChatThreadRow>(
            "INSERT INTO chat_threads (id, org_id, repo_id, pr_id, user_id, origin, title) VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(org_id)
        .bind(repo_id)
        .bind(pr_id)
        .bind(user_id)
        .bind(origin)
        .bind(title.chars().take(200).collect::<String>())
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn get_chat_thread(&self, id: Uuid) -> Result<ChatThreadRow> {
        sqlx::query_as::<_, ChatThreadRow>("SELECT * FROM chat_threads WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MantisError::NotFound(format!("chat thread {id}")))
    }

    /// Threads of a repository, newest first; `pr_id` narrows to one pull request.
    pub async fn list_chat_threads(&self, repo_id: Uuid, pr_id: Option<Uuid>, limit: i64) -> Result<Vec<ChatThreadRow>> {
        sqlx::query_as::<_, ChatThreadRow>(
            "SELECT * FROM chat_threads WHERE repo_id=$1 AND ($2::uuid IS NULL OR pr_id=$2) ORDER BY updated_at DESC LIMIT $3",
        )
        .bind(repo_id)
        .bind(pr_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn delete_chat_thread(&self, id: Uuid) -> Result<()> {
        sqlx::query("DELETE FROM chat_threads WHERE id=$1").bind(id).execute(&self.pool).await.map_err(db_err)?;
        Ok(())
    }

    pub async fn add_chat_message(&self, thread_id: Uuid, role: &str, content: &str, status: &str) -> Result<ChatMessageRow> {
        let row = sqlx::query_as::<_, ChatMessageRow>(
            "INSERT INTO chat_messages (id, thread_id, role, content, status) VALUES ($1,$2,$3,$4,$5) RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(thread_id)
        .bind(role)
        .bind(content)
        .bind(status)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        sqlx::query("UPDATE chat_threads SET updated_at=now() WHERE id=$1").bind(thread_id).execute(&self.pool).await.map_err(db_err)?;
        Ok(row)
    }

    /// Fill in a pending assistant message (`status` 'done' or 'failed').
    pub async fn finish_chat_message(
        &self,
        id: Uuid,
        status: &str,
        content: &str,
        sources: &Value,
        providers: &[String],
        error: Option<&str>,
    ) -> Result<()> {
        sqlx::query("UPDATE chat_messages SET status=$2, content=$3, sources=$4, providers=$5, error=$6 WHERE id=$1")
            .bind(id)
            .bind(status)
            .bind(content)
            .bind(sources)
            .bind(providers)
            .bind(error)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    pub async fn chat_messages(&self, thread_id: Uuid) -> Result<Vec<ChatMessageRow>> {
        sqlx::query_as::<_, ChatMessageRow>("SELECT * FROM chat_messages WHERE thread_id=$1 ORDER BY created_at, id")
            .bind(thread_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }

    /// Answers (assistant messages, any status) since `since`, for one MANTIS
    /// organization or the whole server.
    pub async fn count_chat_answers(&self, since: DateTime<Utc>, org_id: Option<Uuid>) -> Result<i64> {
        sqlx::query_scalar(
            "SELECT count(*) FROM chat_messages m JOIN chat_threads t ON t.id = m.thread_id
             WHERE m.role='assistant' AND m.created_at >= $1 AND ($2::uuid IS NULL OR t.org_id = $2)",
        )
        .bind(since)
        .bind(org_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Answers still pending after `older_than` (e.g. the server restarted mid-answer).
    pub async fn fail_stale_chat_answers(&self, older_than: DateTime<Utc>) -> Result<u64> {
        Ok(sqlx::query(
            "UPDATE chat_messages SET status='failed', error='the answer was interrupted; ask again'
             WHERE role='assistant' AND status='pending' AND created_at < $1",
        )
        .bind(older_than)
        .execute(&self.pool)
        .await
        .map_err(db_err)?
        .rows_affected())
    }
}
