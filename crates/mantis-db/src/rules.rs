//! Custom review rules (org-wide when `repo_id` is NULL).

use crate::{db_err, enum_str, models::*, Db};
use mantis_core::{MantisError, Result, Severity};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct NewRule {
    pub org_id: Uuid,
    pub repo_id: Option<Uuid>,
    pub text: String,
    pub scope: Vec<String>,
    pub severity: Severity,
    pub enabled: bool,
    pub origin: String,
    pub created_by: Option<Uuid>,
}

#[derive(Debug, Clone, Default)]
pub struct RulePatch {
    pub text: Option<String>,
    pub scope: Option<Vec<String>>,
    pub severity: Option<Severity>,
    pub enabled: Option<bool>,
}

impl Db {
    pub async fn create_rule(&self, r: &NewRule) -> Result<RuleRow> {
        if r.text.trim().is_empty() {
            return Err(MantisError::Invalid("rule text must not be empty".into()));
        }
        sqlx::query_as::<_, RuleRow>(
            "INSERT INTO rules (id, org_id, repo_id, text, scope, severity, enabled, origin, created_by)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(r.org_id)
        .bind(r.repo_id)
        .bind(r.text.trim())
        .bind(&r.scope)
        .bind(enum_str(&r.severity))
        .bind(r.enabled)
        .bind(&r.origin)
        .bind(r.created_by)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn get_rule(&self, id: Uuid) -> Result<RuleRow> {
        sqlx::query_as::<_, RuleRow>("SELECT * FROM rules WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MantisError::NotFound(format!("rule {id}")))
    }

    /// Rules of an org; with `repo_id`, the repo's rules plus org-wide rules.
    pub async fn list_rules(&self, org_id: Uuid, repo_id: Option<Uuid>) -> Result<Vec<RuleRow>> {
        sqlx::query_as::<_, RuleRow>(
            "SELECT * FROM rules WHERE org_id=$1 AND ($2::uuid IS NULL OR repo_id IS NULL OR repo_id=$2)
             ORDER BY repo_id NULLS FIRST, created_at",
        )
        .bind(org_id)
        .bind(repo_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Enabled rules that apply to a repo (repo + org-wide).
    pub async fn enabled_rules_for_repo(&self, org_id: Uuid, repo_id: Uuid) -> Result<Vec<RuleRow>> {
        sqlx::query_as::<_, RuleRow>(
            "SELECT * FROM rules WHERE org_id=$1 AND enabled AND (repo_id IS NULL OR repo_id=$2)
             ORDER BY created_at",
        )
        .bind(org_id)
        .bind(repo_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn update_rule(&self, id: Uuid, p: &RulePatch) -> Result<RuleRow> {
        if let Some(t) = &p.text {
            if t.trim().is_empty() {
                return Err(MantisError::Invalid("rule text must not be empty".into()));
            }
        }
        sqlx::query_as::<_, RuleRow>(
            "UPDATE rules SET text=COALESCE($2,text), scope=COALESCE($3,scope),
                severity=COALESCE($4,severity), enabled=COALESCE($5,enabled)
             WHERE id=$1 RETURNING *",
        )
        .bind(id)
        .bind(p.text.as_deref().map(str::trim))
        .bind(&p.scope)
        .bind(p.severity.as_ref().map(enum_str))
        .bind(p.enabled)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| MantisError::NotFound(format!("rule {id}")))
    }

    pub async fn delete_rule(&self, id: Uuid) -> Result<()> {
        let n = sqlx::query("DELETE FROM rules WHERE id=$1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?
            .rows_affected();
        if n == 0 {
            return Err(MantisError::NotFound(format!("rule {id}")));
        }
        Ok(())
    }

    pub async fn increment_rule_hits(&self, ids: &[Uuid]) -> Result<()> {
        sqlx::query("UPDATE rules SET hits = hits + 1 WHERE id = ANY($1)")
            .bind(ids)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }
}
