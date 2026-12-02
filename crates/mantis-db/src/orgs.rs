//! Orgs, users, memberships, sessions, credentials, integrations, audit log.

use crate::{db_err, models::*, Db};
use chrono::{DateTime, Utc};
use mantis_core::{MantisError, Result};
use serde_json::Value;
use uuid::Uuid;

pub const ROLES: [&str; 4] = ["owner", "admin", "member", "viewer"];

#[derive(Debug, Clone, Default)]
pub struct UpsertUser {
    pub login: String,
    pub name: Option<String>,
    pub email: Option<String>,
    pub avatar_url: Option<String>,
    pub github_id: Option<i64>,
}

impl Db {
    // ───── orgs ─────
    pub async fn create_org(&self, name: &str, slug: &str) -> Result<OrgRow> {
        sqlx::query_as::<_, OrgRow>("INSERT INTO orgs (id, name, slug) VALUES ($1, $2, $3) RETURNING *")
            .bind(Uuid::new_v4())
            .bind(name)
            .bind(slug)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn get_org(&self, id: Uuid) -> Result<OrgRow> {
        sqlx::query_as::<_, OrgRow>("SELECT * FROM orgs WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MantisError::NotFound(format!("org {id}")))
    }

    pub async fn get_org_by_slug(&self, slug: &str) -> Result<Option<OrgRow>> {
        sqlx::query_as::<_, OrgRow>("SELECT * FROM orgs WHERE slug = $1").bind(slug).fetch_optional(&self.pool).await.map_err(db_err)
    }

    pub async fn update_org(&self, id: Uuid, name: Option<&str>, settings: Option<&Value>) -> Result<OrgRow> {
        sqlx::query_as::<_, OrgRow>(
            "UPDATE orgs SET name = COALESCE($2, name), settings = COALESCE($3, settings)
             WHERE id = $1 RETURNING *",
        )
        .bind(id)
        .bind(name)
        .bind(settings)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| MantisError::NotFound(format!("org {id}")))
    }

    // ───── users ─────
    pub async fn get_user(&self, id: Uuid) -> Result<UserRow> {
        sqlx::query_as::<_, UserRow>("SELECT * FROM users WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MantisError::NotFound(format!("user {id}")))
    }

    pub async fn get_user_by_login(&self, login: &str) -> Result<Option<UserRow>> {
        sqlx::query_as::<_, UserRow>("SELECT * FROM users WHERE login = $1").bind(login).fetch_optional(&self.pool).await.map_err(db_err)
    }

    /// Insert or update by `github_id` (when present) else by `login`.
    pub async fn upsert_user(&self, u: &UpsertUser) -> Result<UserRow> {
        if let Some(gid) = u.github_id {
            let existing = sqlx::query_as::<_, UserRow>("SELECT * FROM users WHERE github_id = $1")
                .bind(gid)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
            if let Some(ex) = existing {
                return sqlx::query_as::<_, UserRow>(
                    "UPDATE users SET login=$2, name=COALESCE($3,name), email=COALESCE($4,email),
                     avatar_url=COALESCE($5,avatar_url) WHERE id=$1 RETURNING *",
                )
                .bind(ex.id)
                .bind(&u.login)
                .bind(&u.name)
                .bind(&u.email)
                .bind(&u.avatar_url)
                .fetch_one(&self.pool)
                .await
                .map_err(db_err);
            }
        }
        sqlx::query_as::<_, UserRow>(
            "INSERT INTO users (id, login, name, email, avatar_url, github_id)
             VALUES ($1,$2,$3,$4,$5,$6)
             ON CONFLICT (login) DO UPDATE SET
               name = COALESCE(EXCLUDED.name, users.name),
               email = COALESCE(EXCLUDED.email, users.email),
               avatar_url = COALESCE(EXCLUDED.avatar_url, users.avatar_url),
               github_id = COALESCE(EXCLUDED.github_id, users.github_id)
             RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(&u.login)
        .bind(&u.name)
        .bind(&u.email)
        .bind(&u.avatar_url)
        .bind(u.github_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    // ───── memberships ─────
    pub async fn add_member(&self, org_id: Uuid, user_id: Uuid, role: &str) -> Result<()> {
        check_role(role)?;
        sqlx::query(
            "INSERT INTO memberships (org_id, user_id, role) VALUES ($1,$2,$3)
             ON CONFLICT (org_id, user_id) DO UPDATE SET role = EXCLUDED.role",
        )
        .bind(org_id)
        .bind(user_id)
        .bind(role)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn get_role(&self, org_id: Uuid, user_id: Uuid) -> Result<Option<String>> {
        sqlx::query_scalar::<_, String>("SELECT role FROM memberships WHERE org_id=$1 AND user_id=$2")
            .bind(org_id)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn list_members(&self, org_id: Uuid) -> Result<Vec<MemberRow>> {
        sqlx::query_as::<_, MemberRow>(
            "SELECT m.org_id, m.user_id, m.role, u.login, u.name, u.email, u.avatar_url, m.created_at
             FROM memberships m JOIN users u ON u.id = m.user_id
             WHERE m.org_id = $1 ORDER BY m.created_at",
        )
        .bind(org_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn update_member_role(&self, org_id: Uuid, user_id: Uuid, role: &str) -> Result<()> {
        check_role(role)?;
        let r = sqlx::query("UPDATE memberships SET role=$3 WHERE org_id=$1 AND user_id=$2")
            .bind(org_id)
            .bind(user_id)
            .bind(role)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        if r.rows_affected() == 0 {
            return Err(MantisError::NotFound(format!("member {user_id}")));
        }
        Ok(())
    }

    pub async fn remove_member(&self, org_id: Uuid, user_id: Uuid) -> Result<()> {
        let r = sqlx::query("DELETE FROM memberships WHERE org_id=$1 AND user_id=$2")
            .bind(org_id)
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        if r.rows_affected() == 0 {
            return Err(MantisError::NotFound(format!("member {user_id}")));
        }
        Ok(())
    }

    pub async fn count_owners(&self, org_id: Uuid) -> Result<i64> {
        sqlx::query_scalar("SELECT count(*) FROM memberships WHERE org_id=$1 AND role='owner'")
            .bind(org_id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)
    }

    /// Orgs the user belongs to, oldest membership first.
    pub async fn user_orgs(&self, user_id: Uuid) -> Result<Vec<(OrgRow, String)>> {
        #[derive(sqlx::FromRow)]
        struct OrgWithRole {
            id: Uuid,
            name: String,
            slug: String,
            settings: Value,
            created_at: DateTime<Utc>,
            role: String,
        }
        let rows = sqlx::query_as::<_, OrgWithRole>(
            "SELECT o.id, o.name, o.slug, o.settings, o.created_at, m.role
             FROM memberships m JOIN orgs o ON o.id = m.org_id
             WHERE m.user_id = $1 ORDER BY m.created_at",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| (OrgRow { id: r.id, name: r.name, slug: r.slug, settings: r.settings, created_at: r.created_at }, r.role))
            .collect())
    }

    // ───── sessions ─────
    /// `token_hash` is sha256(cookie token) hex; the raw token is never stored.
    pub async fn create_session(&self, token_hash: &str, user_id: Uuid, org_id: Option<Uuid>, expires_at: DateTime<Utc>) -> Result<()> {
        sqlx::query("INSERT INTO sessions (id, user_id, org_id, expires_at) VALUES ($1,$2,$3,$4)")
            .bind(token_hash)
            .bind(user_id)
            .bind(org_id)
            .bind(expires_at)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    pub async fn get_session(&self, token_hash: &str) -> Result<Option<SessionRow>> {
        sqlx::query_as::<_, SessionRow>("SELECT * FROM sessions WHERE id=$1 AND expires_at > now()")
            .bind(token_hash)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn delete_session(&self, token_hash: &str) -> Result<()> {
        sqlx::query("DELETE FROM sessions WHERE id=$1").bind(token_hash).execute(&self.pool).await.map_err(db_err)?;
        Ok(())
    }

    pub async fn purge_expired_sessions(&self) -> Result<u64> {
        Ok(sqlx::query("DELETE FROM sessions WHERE expires_at <= now()").execute(&self.pool).await.map_err(db_err)?.rows_affected())
    }

    // ───── service API tokens ─────
    /// `token_hash` is sha256(token) hex; the raw token is never stored.
    pub async fn create_api_token(
        &self,
        org_id: Uuid,
        user_id: Uuid,
        name: &str,
        token_hash: &str,
        role: &str,
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<ApiTokenRow> {
        sqlx::query_as::<_, ApiTokenRow>(
            "INSERT INTO api_tokens (id, org_id, user_id, name, token_hash, role, expires_at) VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(org_id)
        .bind(user_id)
        .bind(name)
        .bind(token_hash)
        .bind(role)
        .bind(expires_at)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    /// A live (not revoked, not expired) token by hash; records its use.
    pub async fn use_api_token(&self, token_hash: &str) -> Result<Option<ApiTokenRow>> {
        sqlx::query_as::<_, ApiTokenRow>(
            "UPDATE api_tokens SET last_used_at = now() WHERE token_hash=$1 AND revoked_at IS NULL \
             AND (expires_at IS NULL OR expires_at > now()) RETURNING *",
        )
        .bind(token_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn list_api_tokens(&self, org_id: Uuid) -> Result<Vec<ApiTokenRow>> {
        sqlx::query_as::<_, ApiTokenRow>("SELECT * FROM api_tokens WHERE org_id=$1 ORDER BY created_at DESC")
            .bind(org_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }

    /// Revokes a token of `org_id`; false when there is no such live token.
    pub async fn revoke_api_token(&self, org_id: Uuid, id: Uuid) -> Result<bool> {
        Ok(sqlx::query("UPDATE api_tokens SET revoked_at = now() WHERE id=$1 AND org_id=$2 AND revoked_at IS NULL")
            .bind(id)
            .bind(org_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?
            .rows_affected()
            > 0)
    }

    // ───── credentials (ciphertext only; encryption happens in the server) ─────
    pub async fn put_credential(
        &self,
        org_id: Option<Uuid>,
        user_id: Option<Uuid>,
        provider: &str,
        ciphertext: &[u8],
        nonce: &[u8],
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<Uuid> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(
            "DELETE FROM credentials WHERE provider=$1 AND org_id IS NOT DISTINCT FROM $2
             AND user_id IS NOT DISTINCT FROM $3",
        )
        .bind(provider)
        .bind(org_id)
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO credentials (id, org_id, user_id, provider, ciphertext, nonce, expires_at)
             VALUES ($1,$2,$3,$4,$5,$6,$7)",
        )
        .bind(id)
        .bind(org_id)
        .bind(user_id)
        .bind(provider)
        .bind(ciphertext)
        .bind(nonce)
        .bind(expires_at)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(id)
    }

    pub async fn get_credential(&self, org_id: Option<Uuid>, user_id: Option<Uuid>, provider: &str) -> Result<Option<CredentialRow>> {
        sqlx::query_as::<_, CredentialRow>(
            "SELECT * FROM credentials WHERE provider=$1 AND org_id IS NOT DISTINCT FROM $2
             AND user_id IS NOT DISTINCT FROM $3 ORDER BY created_at DESC LIMIT 1",
        )
        .bind(provider)
        .bind(org_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Replace the (single) encrypted token of an integration (GitLab / Bitbucket repo tokens).
    pub async fn put_integration_credential(
        &self,
        integration_id: Uuid,
        org_id: Uuid,
        provider: &str,
        ciphertext: &[u8],
        nonce: &[u8],
    ) -> Result<Uuid> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("DELETE FROM credentials WHERE integration_id=$1").bind(integration_id).execute(&mut *tx).await.map_err(db_err)?;
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO credentials (id, org_id, user_id, provider, ciphertext, nonce, integration_id)
             VALUES ($1,$2,NULL,$3,$4,$5,$6)",
        )
        .bind(id)
        .bind(org_id)
        .bind(provider)
        .bind(ciphertext)
        .bind(nonce)
        .bind(integration_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(id)
    }

    pub async fn get_integration_credential(&self, integration_id: Uuid) -> Result<Option<CredentialRow>> {
        sqlx::query_as::<_, CredentialRow>("SELECT * FROM credentials WHERE integration_id=$1 ORDER BY created_at DESC LIMIT 1")
            .bind(integration_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)
    }

    /// Delete an integration; its linked credentials go with it (ON DELETE CASCADE).
    pub async fn delete_integration(&self, id: Uuid) -> Result<()> {
        sqlx::query("DELETE FROM integrations WHERE id=$1").bind(id).execute(&self.pool).await.map_err(db_err)?;
        Ok(())
    }

    // ───── integrations ─────
    /// Organizations holding an active GitHub installation made by this GitHub user
    /// (recorded from the signed installation webhook's `sender`).
    pub async fn orgs_installed_by(&self, github_id: i64) -> Result<Vec<Uuid>> {
        sqlx::query_scalar(
            "SELECT DISTINCT org_id FROM integrations
             WHERE provider = 'github' AND status = 'active' AND config->>'installed_by_github_id' = $1::text",
        )
        .bind(github_id.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn upsert_integration(
        &self,
        org_id: Uuid,
        provider: &str,
        external_id: &str,
        account: Option<&str>,
        status: &str,
        config: &Value,
    ) -> Result<IntegrationRow> {
        sqlx::query_as::<_, IntegrationRow>(
            "INSERT INTO integrations (id, org_id, provider, external_id, account, status, config)
             VALUES ($1,$2,$3,$4,$5,$6,$7)
             ON CONFLICT (provider, external_id) DO UPDATE SET
               account = COALESCE(EXCLUDED.account, integrations.account),
               status = EXCLUDED.status, config = EXCLUDED.config
             RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(org_id)
        .bind(provider)
        .bind(external_id)
        .bind(account)
        .bind(status)
        .bind(config)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Like [`Db::upsert_integration`], but an existing row is only updated if
    /// it belongs to `org_id`, in the same statement (no race between a check
    /// and the write). `None`: the integration belongs to another organization,
    /// and nothing was written.
    pub async fn upsert_own_integration(
        &self,
        org_id: Uuid,
        provider: &str,
        external_id: &str,
        account: Option<&str>,
        status: &str,
        config: &Value,
    ) -> Result<Option<IntegrationRow>> {
        sqlx::query_as::<_, IntegrationRow>(
            "INSERT INTO integrations (id, org_id, provider, external_id, account, status, config)
             VALUES ($1,$2,$3,$4,$5,$6,$7)
             ON CONFLICT (provider, external_id) DO UPDATE SET
               account = COALESCE(EXCLUDED.account, integrations.account),
               status = EXCLUDED.status, config = EXCLUDED.config
             WHERE integrations.org_id = EXCLUDED.org_id
             RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(org_id)
        .bind(provider)
        .bind(external_id)
        .bind(account)
        .bind(status)
        .bind(config)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn list_integrations(&self, org_id: Uuid) -> Result<Vec<IntegrationRow>> {
        sqlx::query_as::<_, IntegrationRow>("SELECT * FROM integrations WHERE org_id=$1 ORDER BY created_at")
            .bind(org_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn get_integration(&self, id: Uuid) -> Result<IntegrationRow> {
        sqlx::query_as::<_, IntegrationRow>("SELECT * FROM integrations WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MantisError::NotFound(format!("integration {id}")))
    }

    pub async fn get_integration_by_external(&self, provider: &str, external_id: &str) -> Result<Option<IntegrationRow>> {
        sqlx::query_as::<_, IntegrationRow>("SELECT * FROM integrations WHERE provider=$1 AND external_id=$2")
            .bind(provider)
            .bind(external_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn set_integration_status(&self, id: Uuid, status: &str) -> Result<()> {
        sqlx::query("UPDATE integrations SET status=$2 WHERE id=$1").bind(id).bind(status).execute(&self.pool).await.map_err(db_err)?;
        Ok(())
    }

    // ───── audit log ─────
    pub async fn audit(
        &self,
        org_id: Option<Uuid>,
        user_id: Option<Uuid>,
        action: &str,
        target: Option<&str>,
        detail: Option<Value>,
    ) -> Result<()> {
        sqlx::query("INSERT INTO audit_log (org_id, user_id, action, target, detail) VALUES ($1,$2,$3,$4,$5)")
            .bind(org_id)
            .bind(user_id)
            .bind(action)
            .bind(target)
            .bind(detail)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    pub async fn list_audit(&self, org_id: Uuid, limit: i64) -> Result<Vec<AuditRow>> {
        sqlx::query_as::<_, AuditRow>("SELECT * FROM audit_log WHERE org_id=$1 ORDER BY at DESC LIMIT $2")
            .bind(org_id)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }
}

fn check_role(role: &str) -> Result<()> {
    if ROLES.contains(&role) {
        Ok(())
    } else {
        Err(MantisError::Invalid(format!("unknown role '{role}'")))
    }
}

impl Db {
    pub async fn get_user_by_github_id(&self, github_id: i64) -> Result<Option<UserRow>> {
        sqlx::query_as::<_, UserRow>("SELECT * FROM users WHERE github_id = $1")
            .bind(github_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)
    }
}
