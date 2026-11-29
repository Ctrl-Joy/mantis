//! Repositories and index runs.

use crate::{db_err, models::*, Db};
use mantis_core::{MantisError, Result};
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct NewRepo {
    pub org_id: Uuid,
    pub integration_id: Option<Uuid>,
    pub provider: String,
    pub owner: String,
    pub name: String,
    pub clone_url: String,
    pub default_branch: String,
    pub external_id: Option<String>,
    pub private: bool,
}

#[derive(Debug, Clone, Default)]
pub struct IndexRunCounts {
    pub files_total: i32,
    pub files_parsed: i32,
    pub files_skipped: i32,
    pub symbols: i32,
    pub edges: i32,
}

impl Db {
    pub async fn create_repo(&self, r: &NewRepo) -> Result<RepoRow> {
        sqlx::query_as::<_, RepoRow>(
            "INSERT INTO repositories (id, org_id, integration_id, provider, owner, name, clone_url,
                default_branch, external_id, private)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(r.org_id)
        .bind(r.integration_id)
        .bind(&r.provider)
        .bind(&r.owner)
        .bind(&r.name)
        .bind(&r.clone_url)
        .bind(&r.default_branch)
        .bind(&r.external_id)
        .bind(r.private)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Upsert by (provider, owner, name) — used by installation sync.
    pub async fn upsert_repo(&self, r: &NewRepo) -> Result<RepoRow> {
        sqlx::query_as::<_, RepoRow>(
            "INSERT INTO repositories (id, org_id, integration_id, provider, owner, name, clone_url,
                default_branch, external_id, private)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
             ON CONFLICT (provider, owner, name) DO UPDATE SET
                -- A read-only row (no integration) moves to the org of the installation
                -- that now covers the repository: its owner, not whoever added it first.
                org_id = CASE WHEN repositories.integration_id IS NULL AND EXCLUDED.integration_id IS NOT NULL
                              THEN EXCLUDED.org_id ELSE repositories.org_id END,
                integration_id = EXCLUDED.integration_id, clone_url = EXCLUDED.clone_url,
                default_branch = EXCLUDED.default_branch, external_id = EXCLUDED.external_id,
                private = EXCLUDED.private,
                status = CASE WHEN repositories.status = 'disabled' THEN 'pending' ELSE repositories.status END
             RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(r.org_id)
        .bind(r.integration_id)
        .bind(&r.provider)
        .bind(&r.owner)
        .bind(&r.name)
        .bind(&r.clone_url)
        .bind(&r.default_branch)
        .bind(&r.external_id)
        .bind(r.private)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn get_repo(&self, id: Uuid) -> Result<RepoRow> {
        sqlx::query_as::<_, RepoRow>("SELECT * FROM repositories WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MantisError::NotFound(format!("repository {id}")))
    }

    /// Repo scoped to an org (API access check).
    pub async fn get_org_repo(&self, org_id: Uuid, id: Uuid) -> Result<RepoRow> {
        let r = self.get_repo(id).await?;
        if r.org_id != org_id {
            return Err(MantisError::NotFound(format!("repository {id}")));
        }
        Ok(r)
    }

    pub async fn find_repo(&self, provider: &str, owner: &str, name: &str) -> Result<Option<RepoRow>> {
        sqlx::query_as::<_, RepoRow>("SELECT * FROM repositories WHERE provider=$1 AND lower(owner)=lower($2) AND lower(name)=lower($3)")
            .bind(provider)
            .bind(owner)
            .bind(name)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn list_repos(&self, org_id: Uuid) -> Result<Vec<RepoRow>> {
        sqlx::query_as::<_, RepoRow>("SELECT * FROM repositories WHERE org_id=$1 ORDER BY owner, name")
            .bind(org_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn list_integration_repos(&self, integration_id: Uuid) -> Result<Vec<RepoRow>> {
        sqlx::query_as::<_, RepoRow>("SELECT * FROM repositories WHERE integration_id=$1")
            .bind(integration_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn delete_repo(&self, id: Uuid) -> Result<()> {
        sqlx::query("DELETE FROM repositories WHERE id=$1").bind(id).execute(&self.pool).await.map_err(db_err)?;
        Ok(())
    }

    pub async fn set_repo_status(&self, id: Uuid, status: &str) -> Result<()> {
        sqlx::query("UPDATE repositories SET status=$2 WHERE id=$1").bind(id).bind(status).execute(&self.pool).await.map_err(db_err)?;
        Ok(())
    }

    pub async fn update_repo_settings(&self, id: Uuid, settings: &Value) -> Result<RepoRow> {
        sqlx::query_as::<_, RepoRow>("UPDATE repositories SET settings=$2 WHERE id=$1 RETURNING *")
            .bind(id)
            .bind(settings)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MantisError::NotFound(format!("repository {id}")))
    }

    pub async fn set_repo_default_branch(&self, id: Uuid, branch: &str) -> Result<()> {
        sqlx::query("UPDATE repositories SET default_branch=$2 WHERE id=$1")
            .bind(id)
            .bind(branch)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    /// Record a successful index: status ready, sha, stats.
    pub async fn mark_repo_indexed(&self, id: Uuid, sha: &str, stats: &Value) -> Result<()> {
        sqlx::query(
            "UPDATE repositories SET status='ready', last_indexed_sha=$2, last_indexed_at=now(), stats=$3
             WHERE id=$1",
        )
        .bind(id)
        .bind(sha)
        .bind(stats)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    // ───── index runs ─────
    pub async fn create_index_run(&self, repo_id: Uuid, commit_sha: &str, base_sha: Option<&str>, mode: &str) -> Result<IndexRunRow> {
        sqlx::query_as::<_, IndexRunRow>(
            "INSERT INTO index_runs (id, repo_id, commit_sha, base_sha, mode, status, started_at)
             VALUES ($1,$2,$3,$4,$5,'running', now()) RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(repo_id)
        .bind(commit_sha)
        .bind(base_sha)
        .bind(mode)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn update_index_run_progress(&self, id: Uuid, c: &IndexRunCounts) -> Result<()> {
        sqlx::query(
            "UPDATE index_runs SET files_total=$2, files_parsed=$3, files_skipped=$4, symbols=$5, edges=$6
             WHERE id=$1",
        )
        .bind(id)
        .bind(c.files_total)
        .bind(c.files_parsed)
        .bind(c.files_skipped)
        .bind(c.symbols)
        .bind(c.edges)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn finish_index_run(&self, id: Uuid, c: &IndexRunCounts, error: Option<&str>) -> Result<()> {
        sqlx::query(
            "UPDATE index_runs SET files_total=$2, files_parsed=$3, files_skipped=$4, symbols=$5, edges=$6,
               status = CASE WHEN $7::text IS NULL THEN 'succeeded' ELSE 'failed' END,
               error=$7, finished_at=now()
             WHERE id=$1",
        )
        .bind(id)
        .bind(c.files_total)
        .bind(c.files_parsed)
        .bind(c.files_skipped)
        .bind(c.symbols)
        .bind(c.edges)
        .bind(error)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn list_index_runs(&self, repo_id: Uuid, limit: i64) -> Result<Vec<IndexRunRow>> {
        sqlx::query_as::<_, IndexRunRow>("SELECT * FROM index_runs WHERE repo_id=$1 ORDER BY created_at DESC LIMIT $2")
            .bind(repo_id)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }
}

impl Db {
    /// All repositories of a provider across orgs (background polling).
    pub async fn repos_by_provider(&self, provider: &str) -> Result<Vec<RepoRow>> {
        sqlx::query_as::<_, RepoRow>("SELECT * FROM repositories WHERE provider=$1 AND status <> 'disabled'")
            .bind(provider)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }
}
