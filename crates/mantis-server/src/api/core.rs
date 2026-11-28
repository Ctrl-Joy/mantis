use crate::{
    ai,
    auth::{Auth, Role},
    error::{ApiError, ApiResult, JsonBody, Q},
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
    Json(json!({"org": auth.org, "role": auth.role}))
}

#[derive(Deserialize)]
pub struct OrgPatch {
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
    Ok(Json(json!({"org": org})))
}

pub async fn list_members(State(state): State<AppState>, auth: Auth) -> ApiResult<Json<Value>> {
    Ok(Json(json!({"members": state.db.list_members(auth.org_id()).await?})))
}

#[derive(Deserialize)]
pub struct AddMember {
    login: String,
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

pub async fn add_member(State(state): State<AppState>, auth: Auth, JsonBody(b): JsonBody<AddMember>) -> ApiResult<(StatusCode, Json<Value>)> {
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
    Ok((StatusCode::CREATED, Json(json!({"user": user, "role": role}))))
}

#[derive(Deserialize)]
pub struct RolePatch {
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
    Ok(Json(json!({"user_id": user_id, "role": role})))
}

pub async fn remove_member(State(state): State<AppState>, auth: Auth, Path(user_id): Path<Uuid>) -> ApiResult<StatusCode> {
    auth.require(Role::Admin)?;
    guard_last_owner(&state, &auth, user_id).await?;
    state.db.remove_member(auth.org_id(), user_id).await?;
    state.db.audit(Some(auth.org_id()), Some(auth.user.id), "member.remove", Some(&user_id.to_string()), None).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn integrations(State(state): State<AppState>, auth: Auth) -> ApiResult<Json<Value>> {
    let list = state.db.list_integrations(auth.org_id()).await?;
    let install_url = state.cfg.github.app_slug.as_ref().map(|s| format!("{}/apps/{s}/installations/new", state.cfg.github.web_base));
    Ok(Json(json!({
        "integrations": list,
        "github": {
            "app_configured": state.github_app.is_some(),
            "oauth_configured": state.oauth.is_some(),
            "webhook_secret_configured": !state.cfg.github.webhook_secret.is_empty(),
            "install_url": install_url,
            "webhook_url": format!("{}/api/webhooks/github", state.cfg.public_url),
        },
        "gitlab": {"supported": false},
        "bitbucket": {"supported": false},
        "local": {"supported": true, "allowed_roots": state.cfg.local_repo_roots},
    })))
}

pub async fn get_settings(State(state): State<AppState>, auth: Auth) -> ApiResult<Json<Value>> {
    let effective = review_config::effective(&[&auth.org.settings])?;
    Ok(Json(json!({
        "server": state.cfg.public_view(),
        "review": auth.org.settings,
        "effective_review": effective,
        "defaults": mantis_core::ReviewConfig::default(),
    })))
}

#[derive(Deserialize)]
pub struct SettingsPatch {
    review: Value,
}

pub async fn patch_settings(State(state): State<AppState>, auth: Auth, JsonBody(b): JsonBody<SettingsPatch>) -> ApiResult<Json<Value>> {
    auth.require(Role::Admin)?;
    let merged = review_config::apply_patch(&auth.org.settings, &b.review)?;
    let org = state.db.update_org(auth.org_id(), None, Some(&merged)).await?;
    state.db.audit(Some(org.id), Some(auth.user.id), "settings.update", None, Some(b.review)).await?;
    Ok(Json(json!({"review": org.settings, "effective_review": review_config::effective(&[&org.settings])?})))
}

pub async fn settings_ai(State(state): State<AppState>, _auth: Auth) -> Json<Value> {
    Json(ai::status_json(&state))
}

#[derive(Deserialize)]
pub struct JobsQuery {
    status: Option<String>,
    limit: Option<i64>,
}

pub async fn list_jobs(State(state): State<AppState>, auth: Auth, Q(q): Q<JobsQuery>) -> ApiResult<Json<Value>> {
    auth.require(Role::Member)?;
    let jobs = state.db.list_jobs(q.status.as_deref(), q.limit.unwrap_or(100)).await?;
    Ok(Json(json!({"jobs": jobs, "counts": state.db.job_counts().await?})))
}
