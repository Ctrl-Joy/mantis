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
    pub external_key: Option<String>,
    /// For an answer: the question it answers.
    pub answer_to: Option<Uuid>,
    /// For an answer: the indexed commit it was answered from.
    pub source_sha: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Outcome of [`Db::admit_question`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Admitted,
    DailyLimit,
    MonthlyLimit,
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

    /// Delete a thread only while it holds no messages. Returns whether it was deleted.
    /// Used to clean up after a refused question without touching a conversation
    /// another request has written to in the meantime.
    pub async fn delete_empty_chat_thread(&self, id: Uuid) -> Result<bool> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        // Take the admission lock first, so an admission in flight commits before the
        // emptiness check below takes its snapshot.
        sqlx::query("SELECT pg_advisory_xact_lock(7340811)").execute(&mut *tx).await.map_err(db_err)?;
        let r =
            sqlx::query("DELETE FROM chat_threads t WHERE t.id=$1 AND NOT EXISTS (SELECT 1 FROM chat_messages m WHERE m.thread_id=t.id)")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn add_chat_message(&self, thread_id: Uuid, role: &str, content: &str, status: &str) -> Result<ChatMessageRow> {
        let row = sqlx::query_as::<_, ChatMessageRow>(
            "INSERT INTO chat_messages (id, thread_id, role, content, status, created_at) VALUES ($1,$2,$3,$4,$5, clock_timestamp()) RETURNING *",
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
    #[allow(clippy::too_many_arguments)]
    pub async fn finish_chat_message(
        &self,
        id: Uuid,
        status: &str,
        content: &str,
        sources: &Value,
        providers: &[String],
        error: Option<&str>,
        source_sha: Option<&str>,
    ) -> Result<()> {
        sqlx::query("UPDATE chat_messages SET status=$2, content=$3, sources=$4, providers=$5, error=$6, source_sha=$7 WHERE id=$1")
            .bind(id)
            .bind(status)
            .bind(content)
            .bind(sources)
            .bind(providers)
            .bind(error)
            .bind(source_sha)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    pub async fn chat_messages(&self, thread_id: Uuid) -> Result<Vec<ChatMessageRow>> {
        sqlx::query_as::<_, ChatMessageRow>(
            "SELECT * FROM chat_messages WHERE thread_id=$1 ORDER BY created_at, CASE role WHEN 'user' THEN 0 ELSE 1 END, id",
        )
        .bind(thread_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Admit one question and store it with its pending answer, in one
    /// transaction under a server-wide advisory lock: the limit counts, the
    /// usage row, the question (with `key`, if any) and the answer linked to it
    /// are all committed together or not at all. `0` = unlimited. A refused
    /// question leaves nothing behind.
    #[allow(clippy::too_many_arguments)]
    pub async fn admit_and_ask(
        &self,
        org_id: Uuid,
        thread_id: Uuid,
        question: &str,
        key: Option<&str>,
        day_start: DateTime<Utc>,
        daily_limit: i64,
        month_start: DateTime<Utc>,
        monthly_limit: i64,
    ) -> Result<std::result::Result<(ChatMessageRow, ChatMessageRow), Admission>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("SELECT pg_advisory_xact_lock(7340811)").execute(&mut *tx).await.map_err(db_err)?;
        if monthly_limit > 0 {
            let n: i64 = sqlx::query_scalar("SELECT count(*) FROM chat_usage WHERE created_at >= $1")
                .bind(month_start)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_err)?;
            if n >= monthly_limit {
                return Ok(Err(Admission::MonthlyLimit));
            }
        }
        if daily_limit > 0 {
            let n: i64 = sqlx::query_scalar("SELECT count(*) FROM chat_usage WHERE org_id = $1 AND created_at >= $2")
                .bind(org_id)
                .bind(day_start)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_err)?;
            if n >= daily_limit {
                return Ok(Err(Admission::DailyLimit));
            }
        }
        sqlx::query("INSERT INTO chat_usage (id, org_id) VALUES ($1, $2)")
            .bind(Uuid::new_v4())
            .bind(org_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let q = sqlx::query_as::<_, ChatMessageRow>(
            "INSERT INTO chat_messages (id, thread_id, role, content, status, external_key, created_at)
             VALUES ($1,$2,'user',$3,'done',$4, clock_timestamp()) RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(thread_id)
        .bind(question)
        .bind(key)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        let a = sqlx::query_as::<_, ChatMessageRow>(
            "INSERT INTO chat_messages (id, thread_id, role, content, status, answer_to, created_at)
             VALUES ($1,$2,'assistant','','pending',$3, clock_timestamp()) RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(thread_id)
        .bind(q.id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        sqlx::query("UPDATE chat_threads SET updated_at=now() WHERE id=$1").bind(thread_id).execute(&mut *tx).await.map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(Ok((q, a)))
    }

    /// The answer stored for `question_id`, if any.
    pub async fn chat_answer_for(&self, question_id: Uuid) -> Result<Option<ChatMessageRow>> {
        sqlx::query_as::<_, ChatMessageRow>("SELECT * FROM chat_messages WHERE answer_to = $1")
            .bind(question_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)
    }

    /// Start a new pending answer for `question_id` (a retry whose earlier answer is missing).
    pub async fn add_chat_answer(&self, thread_id: Uuid, question_id: Uuid) -> Result<ChatMessageRow> {
        sqlx::query_as::<_, ChatMessageRow>(
            "INSERT INTO chat_messages (id, thread_id, role, content, status, answer_to, created_at)
             VALUES ($1,$2,'assistant','','pending',$3, clock_timestamp())
             ON CONFLICT (answer_to) WHERE answer_to IS NOT NULL DO UPDATE SET status = chat_messages.status RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(thread_id)
        .bind(question_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Questions admitted since `since` (for one organization, or the server).
    pub async fn count_chat_usage(&self, since: DateTime<Utc>, org_id: Option<Uuid>) -> Result<i64> {
        sqlx::query_scalar("SELECT count(*) FROM chat_usage WHERE created_at >= $1 AND ($2::uuid IS NULL OR org_id = $2)")
            .bind(since)
            .bind(org_id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)
    }

    /// A question stored with `external_key` (e.g. the PR comment it came from).
    pub async fn chat_message_by_key(&self, key: &str) -> Result<Option<ChatMessageRow>> {
        sqlx::query_as::<_, ChatMessageRow>("SELECT * FROM chat_messages WHERE external_key = $1")
            .bind(key)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn set_chat_message_key(&self, id: Uuid, key: &str) -> Result<()> {
        sqlx::query("UPDATE chat_messages SET external_key = $2 WHERE id = $1")
            .bind(id)
            .bind(key)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    /// The newest conversation of a pull request started from `origin` (e.g. its
    /// `@mantis ask` thread on GitHub), so follow-ups keep their context.
    pub async fn latest_pr_thread(&self, pr_id: Uuid, origin: &str) -> Result<Option<ChatThreadRow>> {
        sqlx::query_as::<_, ChatThreadRow>("SELECT * FROM chat_threads WHERE pr_id = $1 AND origin = $2 ORDER BY updated_at DESC LIMIT 1")
            .bind(pr_id)
            .bind(origin)
            .fetch_optional(&self.pool)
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
