//! Knowledge-base documents per repository.

use crate::{db_err, models::*, Db};
use mantis_core::{MantisError, Result};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct NewKnowledgeDoc {
    pub slug: String,
    pub kind: String,
    pub title: String,
    pub content: String,
    pub generated_by: String,
    pub source_sha: Option<String>,
}

impl Db {
    pub async fn list_knowledge(&self, repo_id: Uuid) -> Result<Vec<KnowledgeDocRow>> {
        sqlx::query_as::<_, KnowledgeDocRow>(
            "SELECT * FROM knowledge_docs WHERE repo_id=$1
             ORDER BY CASE kind WHEN 'index' THEN 0 WHEN 'conventions' THEN 1 WHEN 'instructions' THEN 2 ELSE 3 END, slug",
        )
        .bind(repo_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn get_knowledge(&self, repo_id: Uuid, slug: &str) -> Result<KnowledgeDocRow> {
        sqlx::query_as::<_, KnowledgeDocRow>("SELECT * FROM knowledge_docs WHERE repo_id=$1 AND slug=$2")
            .bind(repo_id)
            .bind(slug)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MantisError::NotFound(format!("knowledge doc '{slug}'")))
    }

    /// Insert or replace one doc. User-edited docs (`generated_by='user'`) are
    /// preserved unless `overwrite_user_edits`.
    pub async fn upsert_knowledge(
        &self,
        repo_id: Uuid,
        d: &NewKnowledgeDoc,
        edited_by: Option<Uuid>,
        overwrite_user_edits: bool,
    ) -> Result<Option<KnowledgeDocRow>> {
        sqlx::query_as::<_, KnowledgeDocRow>(
            "INSERT INTO knowledge_docs (id, repo_id, slug, kind, title, content, generated_by, source_sha, edited_by)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)
             ON CONFLICT (repo_id, slug) DO UPDATE SET
               kind=EXCLUDED.kind, title=EXCLUDED.title, content=EXCLUDED.content,
               generated_by=EXCLUDED.generated_by, source_sha=EXCLUDED.source_sha,
               edited_by=EXCLUDED.edited_by, updated_at=now()
             WHERE $10 OR knowledge_docs.generated_by <> 'user'
             RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(repo_id)
        .bind(&d.slug)
        .bind(&d.kind)
        .bind(&d.title)
        .bind(&d.content)
        .bind(&d.generated_by)
        .bind(&d.source_sha)
        .bind(edited_by)
        .bind(overwrite_user_edits)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Remove generated docs whose slug is not in `keep` (user-edited docs stay).
    pub async fn prune_knowledge(&self, repo_id: Uuid, keep: &[String]) -> Result<u64> {
        Ok(sqlx::query("DELETE FROM knowledge_docs WHERE repo_id=$1 AND generated_by <> 'user' AND NOT (slug = ANY($2))")
            .bind(repo_id)
            .bind(keep)
            .execute(&self.pool)
            .await
            .map_err(db_err)?
            .rows_affected())
    }
}
