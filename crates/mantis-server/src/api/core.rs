use crate::{
    ai,
    auth::{Auth, Role},
    error::{ApiError, ApiResult, JsonBody, RawJson, Q},
    review_config,
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use mantis_db::orgs::UpsertUser;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;
use validator::Validate;

pub async fn health(State(state): State<AppState>) -> Json<Value> {
    let db = state.db.ping().await;
    let redis = if state.events.redis_configured() { Some(state.events.ping().await) } else { None };
    let docker = state.docker_available().await;
    Json(json!({
        "status": if db { "ok" } else { "degraded" },
        "version": env!("CARGO_PKG_VERSION"),
        "db": db,
        "redis": redis,
        "docker": docker,
        "sandbox_enabled": state.cfg.sandbox.enabled,
        "auth_mode": state.cfg.auth_mode,
        "review_engine": cfg!(feature = "review-pipeline"),
    }))
}

pub async fn get_org(auth: Auth) -> Json<Value> {
    let mut v = serde_json::to_value(&auth.org).unwrap_or_default();
    v["role"] = json!(auth.role);
    Json(v)
}

#[derive(Deserialize, Validate)]
pub struct OrgPatch {
    #[validate(length(min = 1, max = 100))]
    name: Option<String>,
    settings: Option<Value>,
}

pub async fn patch_org(State(state): State<AppState>, auth: Auth, JsonBody(b): JsonBody<OrgPatch>) -> ApiResult<Json<Value>> {
    auth.require(Role::Admin)?;
    if let Some(n) = &b.name {
        if n.trim().is_empty() || n.len() > 100 {
            return Err(ApiError::invalid("name must be 1-100 characters"));
        }
    }
    let settings = match &b.settings {
        Some(p) => Some(review_config::apply_patch(&auth.org.settings, p)?),
        None => None,
    };
    let org = state.db.update_org(auth.org_id(), b.name.as_deref().map(str::trim), settings.as_ref()).await?;
    state.db.audit(Some(org.id), Some(auth.user.id), "org.update", None, None).await?;
    Ok(Json(serde_json::to_value(&org).unwrap_or_default()))
}

pub async fn list_members(State(state): State<AppState>, auth: Auth) -> ApiResult<Json<Value>> {
    Ok(Json(serde_json::to_value(state.db.list_members(auth.org_id()).await?).unwrap_or_default()))
}

#[derive(Deserialize, Validate)]
pub struct AddMember {
    #[validate(length(min = 1, max = 64))]
    login: String,
    #[validate(custom(function = "crate::validation::role"))]
    role: Option<String>,
}

fn parse_role(s: &str) -> ApiResult<Role> {
    Role::parse(s).ok_or_else(|| ApiError::invalid(format!("unknown role '{s}'")))
}

/// Only owners may grant or revoke the owner role.
fn check_grant(auth: &Auth, role: Role) -> ApiResult<()> {
    if role == Role::Owner && auth.role != Role::Owner {
        return Err(ApiError::forbidden("only owners can grant the owner role"));
    }
    Ok(())
}

pub async fn add_member(
    State(state): State<AppState>,
    auth: Auth,
    JsonBody(b): JsonBody<AddMember>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Role::Admin)?;
    let role = parse_role(b.role.as_deref().unwrap_or("member"))?;
    check_grant(&auth, role)?;
    let login = b.login.trim();
    if login.is_empty() || login.len() > 64 {
        return Err(ApiError::invalid("login is required"));
    }
    let user = match state.db.get_user_by_login(login).await? {
        Some(u) => u,
        None => state.db.upsert_user(&UpsertUser { login: login.into(), ..Default::default() }).await?,
    };
    state.db.add_member(auth.org_id(), user.id, role.as_str()).await?;
    state.db.audit(Some(auth.org_id()), Some(auth.user.id), "member.add", Some(login), Some(json!({"role": role}))).await?;
    Ok((StatusCode::CREATED, Json(member_json(&state, auth.org_id(), user.id).await?)))
}

#[derive(Deserialize, Validate)]
pub struct RolePatch {
    #[validate(custom(function = "crate::validation::role"))]
    role: String,
}

async fn guard_last_owner(state: &AppState, auth: &Auth, user_id: Uuid) -> ApiResult<()> {
    let current = state.db.get_role(auth.org_id(), user_id).await?.ok_or_else(|| ApiError::not_found("member"))?;
    if current == "owner" {
        if auth.role != Role::Owner {
            return Err(ApiError::forbidden("only owners can change an owner"));
        }
        if state.db.count_owners(auth.org_id()).await? <= 1 {
            return Err(ApiError::conflict("an organization must keep at least one owner"));
        }
    }
    Ok(())
}

pub async fn update_member(
    State(state): State<AppState>,
    auth: Auth,
    Path(user_id): Path<Uuid>,
    JsonBody(b): JsonBody<RolePatch>,
) -> ApiResult<Json<Value>> {
    auth.require(Role::Admin)?;
    let role = parse_role(&b.role)?;
    check_grant(&auth, role)?;
    if role != Role::Owner {
        guard_last_owner(&state, &auth, user_id).await?;
    }
    state.db.update_member_role(auth.org_id(), user_id, role.as_str()).await?;
    state.db.audit(Some(auth.org_id()), Some(auth.user.id), "member.role", Some(&user_id.to_string()), Some(json!({"role": role}))).await?;
    Ok(Json(member_json(&state, auth.org_id(), user_id).await?))
}

pub async fn remove_member(State(state): State<AppState>, auth: Auth, Path(user_id): Path<Uuid>) -> ApiResult<StatusCode> {
    auth.require(Role::Admin)?;
    guard_last_owner(&state, &auth, user_id).await?;
    state.db.remove_member(auth.org_id(), user_id).await?;
    state.db.audit(Some(auth.org_id()), Some(auth.user.id), "member.remove", Some(&user_id.to_string()), None).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn integrations(State(state): State<AppState>, auth: Auth) -> ApiResult<Json<Value>> {
    let mut installations = Vec::new();
    for i in state.db.list_integrations(auth.org_id()).await?.into_iter().filter(|i| i.provider == "github") {
        let repos: Vec<Value> = state
            .db
            .list_integration_repos(i.id)
            .await?
            .into_iter()
            .map(|r| json!({"id": r.id, "owner": r.owner, "name": r.name, "private": r.private, "connected": r.status != "disabled", "status": r.status}))
            .collect();
        installations.push(json!({"id": i.id, "external_id": i.external_id, "account": i.account, "status": i.status,
                                  "created_at": i.created_at, "repositories": repos}));
    }
    let install_url = state.cfg.github.app_slug.as_ref().map(|s| format!("{}/apps/{s}/installations/new", state.cfg.github.web_base));
    Ok(Json(json!({
        "github": {
            "configured": state.github_app.is_some(),
            "app_slug": state.cfg.github.app_slug,
            "app_id": state.cfg.github.app_id,
            "install_url": install_url,
            "oauth_configured": state.oauth.is_some(),
            "installations": installations,
        },
        "webhook_url": format!("{}/api/webhooks/github", state.cfg.public_url),
        "webhook_secret_configured": !state.cfg.github.webhook_secret.is_empty(),
        "local": {"supported": !state.cfg.local_repo_roots.is_empty(), "allowed_roots": state.cfg.local_repo_roots},
        "gitlab": {
            "supported": true,
            "url": state.cfg.gitlab.url,
            "webhook_url": format!("{}/api/webhooks/gitlab", state.cfg.public_url),
            "webhook_secret_configured": !state.cfg.gitlab.webhook_secret.is_empty(),
            "connections": token_connections(&state, auth.org_id(), "gitlab").await?,
        },
        "bitbucket": {
            "supported": true,
            "api_url": state.cfg.bitbucket.api_url,
            "webhook_url": format!("{}/api/webhooks/bitbucket", state.cfg.public_url),
            "webhook_secret_configured": !state.cfg.bitbucket.webhook_secret.is_empty(),
            "connections": token_connections(&state, auth.org_id(), "bitbucket").await?,
        },
    })))
}

/// Token-connected repositories of a provider (never the token itself).
async fn token_connections(state: &AppState, org_id: uuid::Uuid, provider: &str) -> ApiResult<Vec<Value>> {
    let mut out = Vec::new();
    for i in state.db.list_integrations(org_id).await?.into_iter().filter(|i| i.provider == provider) {
        let has_token = state.db.get_integration_credential(i.id).await?.is_some();
        out.push(
            json!({"id": i.id, "repository": i.external_id, "status": i.status, "token_configured": has_token, "created_at": i.created_at}),
        );
    }
    Ok(out)
}

/// Effective org-level review settings (camelCase `ReviewConfig`).
pub async fn get_settings(auth: Auth) -> ApiResult<Json<Value>> {
    Ok(Json(serde_json::to_value(review_config::effective(&[&auth.org.settings])?).unwrap_or_default()))
}

/// Body: `Partial<ReviewConfig>` (camelCase); `null` resets a key to the default.
pub async fn patch_settings(State(state): State<AppState>, auth: Auth, RawJson(b): RawJson) -> ApiResult<Json<Value>> {
    auth.require(Role::Admin)?;
    // Values equal to the default are stored too (explicit org override); unknown keys are rejected.
    let merged = review_config::apply_patch(&auth.org.settings, &b)?;
    let org = state.db.update_org(auth.org_id(), None, Some(&merged)).await?;
    state.db.audit(Some(org.id), Some(auth.user.id), "settings.update", None, Some(b)).await?;
    Ok(Json(serde_json::to_value(review_config::effective(&[&org.settings])?).unwrap_or_default()))
}

pub async fn settings_ai(State(state): State<AppState>, _auth: Auth) -> Json<Value> {
    Json(ai::status_json(&state))
}

#[derive(Deserialize, Validate)]
pub struct JobsQuery {
    #[validate(length(max = 32))]
    status: Option<String>,
    #[validate(range(min = 1, max = 1000))]
    limit: Option<i64>,
}

pub async fn list_jobs(State(state): State<AppState>, auth: Auth, Q(q): Q<JobsQuery>) -> ApiResult<Json<Value>> {
    auth.require(Role::Member)?;
    let jobs = state.db.list_jobs(q.status.as_deref(), q.limit.unwrap_or(100)).await?;
    let out: Vec<Value> = jobs
        .into_iter()
        .map(|j| {
            let label = super::dto::job_label(&j.kind, &j.payload);
            let mut v = serde_json::to_value(&j).unwrap_or_default();
            v["label"] = json!(label);
            v
        })
        .collect();
    Ok(Json(Value::Array(out)))
}

async fn member_json(state: &AppState, org: Uuid, user: Uuid) -> ApiResult<Value> {
    let m = state.db.list_members(org).await?.into_iter().find(|m| m.user_id == user).ok_or_else(|| ApiError::not_found("member"))?;
    Ok(serde_json::to_value(m).unwrap_or_default())
}

// ───── service API tokens (admin+, from a signed-in browser session only) ─────

fn require_session(auth: &Auth) -> ApiResult<()> {
    if auth.session_hash.is_empty() {
        return Err(ApiError::forbidden("API tokens are managed from a signed-in session, not with an API token"));
    }
    Ok(())
}

pub async fn list_api_tokens(State(state): State<AppState>, auth: Auth) -> ApiResult<Json<Value>> {
    auth.require(Role::Admin)?;
    require_session(&auth)?;
    Ok(Json(serde_json::to_value(state.db.list_api_tokens(auth.org_id()).await?).unwrap_or_default()))
}

#[derive(Deserialize, Validate)]
pub struct NewApiToken {
    #[validate(length(min = 1, max = 100))]
    name: String,
    #[validate(custom(function = "crate::validation::role"))]
    role: Option<String>,
    #[validate(range(min = 1, max = 3650))]
    expires_in_days: Option<i64>,
}

/// Creates a token; its value is returned once and only its hash is stored.
pub async fn create_api_token(
    State(state): State<AppState>,
    auth: Auth,
    JsonBody(b): JsonBody<NewApiToken>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Role::Admin)?;
    require_session(&auth)?;
    let name = b.name.trim();
    if name.is_empty() {
        return Err(ApiError::invalid("name is required"));
    }
    let role = Role::parse(b.role.as_deref().unwrap_or("member")).ok_or_else(|| ApiError::invalid("unknown role"))?;
    if role == Role::Owner {
        return Err(ApiError::invalid("API tokens can be admin, member or viewer"));
    }
    let token = format!("{}{}", crate::auth::API_TOKEN_PREFIX, crate::crypto::random_token());
    let expires_at = b.expires_in_days.map(|d| chrono::Utc::now() + chrono::Duration::days(d));
    let row =
        state.db.create_api_token(auth.org_id(), auth.user.id, name, &crate::crypto::sha256_hex(&token), role.as_str(), expires_at).await?;
    state
        .db
        .audit(
            Some(auth.org_id()),
            Some(auth.user.id),
            "api_token.create",
            Some(&row.id.to_string()),
            Some(json!({"name": name, "role": role})),
        )
        .await?;
    let mut v = serde_json::to_value(&row).unwrap_or_default();
    v["token"] = json!(token);
    Ok((StatusCode::CREATED, Json(v)))
}

pub async fn revoke_api_token(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    auth.require(Role::Admin)?;
    require_session(&auth)?;
    if !state.db.revoke_api_token(auth.org_id(), id).await? {
        return Err(ApiError::not_found(format!("API token {id}")));
    }
    state.db.audit(Some(auth.org_id()), Some(auth.user.id), "api_token.revoke", Some(&id.to_string()), None).await?;
    Ok(StatusCode::NO_CONTENT)
}
