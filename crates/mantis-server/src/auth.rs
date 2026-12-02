//! Cookie sessions, RBAC and login flows.
//!
//! * Session cookie `mantis_session`: 32 random bytes (hex), HttpOnly,
//!   SameSite=Lax; the DB stores only its SHA-256.
//! * `MANTIS_AUTH_MODE=dev`: `POST /api/auth/dev-login` creates/uses a local
//!   owner user and a default org.
//! * `MANTIS_AUTH_MODE=github`: OAuth login with a state cookie (CSRF).
//! * Roles: owner > admin > member > viewer. Mutations need member+,
//!   settings/team/integrations need admin+.

use crate::{
    config::AuthMode,
    crypto::{ct_eq, random_token, sha256_hex},
    error::{ApiError, ApiResult, OptJson, Q},
    state::AppState,
};
use axum::{
    extract::{FromRequestParts, State},
    http::{header, request::Parts, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
    Json,
};
use mantis_db::{orgs::UpsertUser, OrgRow, UserRow};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const SESSION_COOKIE: &str = "mantis_session";
pub const STATE_COOKIE: &str = "mantis_oauth_state";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Viewer,
    Member,
    Admin,
    Owner,
}

impl Role {
    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "viewer" => Some(Role::Viewer),
            "member" => Some(Role::Member),
            "admin" => Some(Role::Admin),
            "owner" => Some(Role::Owner),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::Viewer => "viewer",
            Role::Member => "member",
            Role::Admin => "admin",
            Role::Owner => "owner",
        }
    }
}

/// Authenticated request context: user, active org and role there.
#[derive(Debug, Clone)]
pub struct Auth {
    pub user: UserRow,
    pub org: OrgRow,
    pub role: Role,
    pub session_hash: String,
}

impl Auth {
    pub fn require(&self, min: Role) -> ApiResult<()> {
        if self.role >= min {
            Ok(())
        } else {
            Err(ApiError::forbidden(format!("requires {} role (you are {})", min.as_str(), self.role.as_str())))
        }
    }
    pub fn org_id(&self) -> uuid::Uuid {
        self.org.id
    }
}

pub fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

pub fn set_cookie(state: &AppState, name: &str, value: &str, max_age_secs: i64) -> HeaderValue {
    let secure = if state.cfg.cookie_secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!("{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age_secs}{secure}"))
        .expect("valid cookie header")
}

impl FromRequestParts<AppState> for Auth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        // Only MANTIS tokens take the token path: a foreign bearer (e.g. injected by a proxy in front of MANTIS)
        // must not override the session cookie.
        if let Some(bearer) = bearer_token(&parts.headers).filter(|b| b.starts_with(API_TOKEN_PREFIX)) {
            return token_auth(state, &bearer).await;
        }
        let token = cookie_value(&parts.headers, SESSION_COOKIE).ok_or_else(|| ApiError::unauthorized("not logged in"))?;
        let hash = sha256_hex(&token);
        let session = state.db.get_session(&hash).await?.ok_or_else(|| ApiError::unauthorized("session expired"))?;
        let user = state.db.get_user(session.user_id).await?;
        let orgs = state.db.user_orgs(user.id).await?;
        let (org, role) = session
            .org_id
            .and_then(|id| orgs.iter().find(|(o, _)| o.id == id).cloned())
            .or_else(|| orgs.first().cloned())
            .ok_or_else(|| ApiError::forbidden("you are not a member of any organization"))?;
        let role = Role::parse(&role).unwrap_or(Role::Viewer);
        Ok(Auth { user, org, role, session_hash: hash })
    }
}

/// Prefix of service API tokens (`Authorization: Bearer mantis_<64 hex>`).
pub const API_TOKEN_PREFIX: &str = "mantis_";

/// The bearer credential of an `Authorization` header, if any.
pub fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let v = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, rest) = v.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| rest.trim().to_string()).filter(|t| !t.is_empty())
}

/// Authenticates a service API token. It acts as its creator in its org, with the
/// lower of the token's role and the creator's current role there (so removing or
/// demoting the creator also limits their tokens).
async fn token_auth(state: &AppState, token: &str) -> ApiResult<Auth> {
    if !token.starts_with(API_TOKEN_PREFIX) {
        return Err(ApiError::unauthorized("invalid API token"));
    }
    let hash = sha256_hex(token);
    let row = state.db.use_api_token(&hash).await?.ok_or_else(|| ApiError::unauthorized("invalid, expired or revoked API token"))?;
    let member = state.db.get_role(row.org_id, row.user_id).await?.and_then(|r| Role::parse(&r));
    let member = member.ok_or_else(|| ApiError::unauthorized("the API token's creator is no longer a member of its organization"))?;
    let role = Role::parse(&row.role).unwrap_or(Role::Viewer).min(member);
    let user = state.db.get_user(row.user_id).await?;
    let org = state
        .db
        .user_orgs(row.user_id)
        .await?
        .into_iter()
        .map(|(o, _)| o)
        .find(|o| o.id == row.org_id)
        .ok_or_else(|| ApiError::unauthorized("the API token's organization no longer exists"))?;
    Ok(Auth { user, org, role, session_hash: String::new() })
}

/// Reject cross-origin mutating requests (defence in depth on top of SameSite=Lax).
/// Webhooks are exempt (server-to-server, HMAC-verified).
pub async fn origin_guard(State(state): State<AppState>, req: axum::extract::Request, next: Next) -> Response {
    let m = req.method().clone();
    let mutating = !(m == Method::GET || m == Method::HEAD || m == Method::OPTIONS);
    if mutating && !req.uri().path().starts_with("/api/webhooks/") {
        if let Some(origin) = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
            let origin = origin.trim_end_matches('/');
            if origin != state.cfg.public_url && origin != state.cfg.web_origin {
                return ApiError::forbidden(format!("cross-origin request from {origin} rejected")).into_response();
            }
        }
    }
    next.run(req).await
}

async fn start_session(state: &AppState, user: &UserRow, org: Option<uuid::Uuid>) -> ApiResult<HeaderValue> {
    let token = random_token();
    let ttl = state.cfg.session_ttl_hours.max(1);
    state.db.create_session(&sha256_hex(&token), user.id, org, chrono::Utc::now() + chrono::Duration::hours(ttl)).await?;
    Ok(set_cookie(state, SESSION_COOKIE, &token, ttl * 3600))
}

#[derive(Serialize)]
pub struct MeResponse {
    pub user: UserRow,
    pub org: OrgRow,
    pub role: Role,
    pub orgs: Vec<serde_json::Value>,
    pub auth_mode: AuthMode,
}

pub async fn me(State(state): State<AppState>, auth: Auth) -> ApiResult<Json<MeResponse>> {
    let orgs = state
        .db
        .user_orgs(auth.user.id)
        .await?
        .into_iter()
        .map(|(o, r)| json!({"id": o.id, "name": o.name, "slug": o.slug, "role": r}))
        .collect();
    Ok(Json(MeResponse { user: auth.user, org: auth.org, role: auth.role, orgs, auth_mode: state.cfg.auth_mode }))
}

#[derive(Deserialize, Default, validator::Validate)]
pub struct DevLoginBody {
    #[validate(length(min = 1, max = 64))]
    pub login: Option<String>,
    #[validate(length(max = 200))]
    pub name: Option<String>,
}

/// Dev mode only: log in as a local user (default `dev`) in the default org (`local`).
/// The first user of the default org becomes its owner; later dev users join as members.
pub async fn dev_login(State(state): State<AppState>, OptJson(body): OptJson<DevLoginBody>) -> ApiResult<Response> {
    if state.cfg.auth_mode != AuthMode::Dev {
        return Err(ApiError::forbidden("dev login is disabled (MANTIS_AUTH_MODE is not 'dev')"));
    }
    let body = body.unwrap_or_default();
    let login = body.login.unwrap_or_else(|| "dev".into());
    if login.is_empty() || login.len() > 64 || !login.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(ApiError::invalid("login must be 1-64 characters of [A-Za-z0-9_-]"));
    }
    let user = state
        .db
        .upsert_user(&UpsertUser { login: login.clone(), name: body.name.or_else(|| Some("Local developer".into())), ..Default::default() })
        .await?;
    let org = match state.db.get_org_by_slug("local").await? {
        Some(o) => o,
        None => match state.db.create_org("Local", "local").await {
            Ok(o) => o,
            Err(mantis_core::MantisError::Conflict(_)) => {
                state.db.get_org_by_slug("local").await?.ok_or_else(|| ApiError::internal("org race"))?
            }
            Err(e) => return Err(e.into()),
        },
    };
    if state.db.get_role(org.id, user.id).await?.is_none() {
        let role = if state.db.count_owners(org.id).await? == 0 { "owner" } else { "member" };
        state.db.add_member(org.id, user.id, role).await?;
    }
    let cookie = start_session(&state, &user, Some(org.id)).await?;
    state.db.audit(Some(org.id), Some(user.id), "auth.dev_login", None, None).await?;
    let role = state.db.get_role(org.id, user.id).await?.unwrap_or_default();
    let mut resp = Json(json!({"user": user, "org": org, "role": role})).into_response();
    resp.headers_mut().insert(header::SET_COOKIE, cookie);
    Ok(resp)
}

pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    if let Some(t) = cookie_value(&headers, SESSION_COOKIE) {
        state.db.delete_session(&sha256_hex(&t)).await?;
    }
    let mut resp = StatusCode::NO_CONTENT.into_response();
    resp.headers_mut().insert(header::SET_COOKIE, set_cookie(&state, SESSION_COOKIE, "", 0));
    Ok(resp)
}

fn callback_url(state: &AppState) -> String {
    format!("{}/api/auth/github/callback", state.cfg.public_url)
}

pub async fn github_login(State(state): State<AppState>) -> ApiResult<Response> {
    let oauth = state.oauth.as_ref().ok_or_else(|| ApiError::invalid("GitHub OAuth is not configured"))?;
    let st = random_token();
    let mut resp = Redirect::to(&oauth.authorize_url(&st, &callback_url(&state))).into_response();
    resp.headers_mut().insert(header::SET_COOKIE, set_cookie(&state, STATE_COOKIE, &st, 600));
    Ok(resp)
}

#[derive(Deserialize, validator::Validate)]
pub struct CallbackQuery {
    #[validate(length(max = 512))]
    pub code: Option<String>,
    #[validate(length(max = 512))]
    pub state: Option<String>,
    #[validate(length(max = 512))]
    pub error: Option<String>,
}

pub async fn github_callback(State(state): State<AppState>, headers: HeaderMap, Q(q): Q<CallbackQuery>) -> ApiResult<Response> {
    let oauth = state.oauth.as_ref().ok_or_else(|| ApiError::invalid("GitHub OAuth is not configured"))?;
    if let Some(e) = q.error {
        return Err(ApiError::unauthorized(format!("github oauth: {e}")));
    }
    let expected = cookie_value(&headers, STATE_COOKIE).ok_or_else(|| ApiError::unauthorized("missing oauth state cookie"))?;
    let got = q.state.unwrap_or_default();
    if got.is_empty() || !ct_eq(&expected, &got) {
        return Err(ApiError::unauthorized("oauth state mismatch"));
    }
    let code = q.code.ok_or_else(|| ApiError::invalid("missing code"))?;
    let token = oauth.exchange_code(&code, &callback_url(&state)).await?;
    let gh = oauth.fetch_user(&token).await?;
    let user = state
        .db
        .upsert_user(&UpsertUser {
            login: gh.login.clone(),
            name: gh.name.clone(),
            email: gh.email.clone(),
            avatar_url: gh.avatar_url.clone(),
            github_id: Some(gh.id),
        })
        .await?;
    let (ct, nonce) = state.crypto.encrypt(token.as_bytes())?;
    state.db.put_credential(None, Some(user.id), "github_oauth", &ct, &nonce, None).await?;
    // Someone who installed the GitHub App before ever logging in owns the org that
    // installation created; GitHub vouches for both ids (signed webhook, OAuth).
    for org in state.db.orgs_installed_by(gh.id).await? {
        if state.db.get_role(org, user.id).await?.is_none() {
            state.db.add_member(org, user.id, "owner").await?;
        }
    }
    // Users without an org get a personal one (owner).
    let orgs = state.db.user_orgs(user.id).await?;
    let org_id = match orgs.first() {
        Some((o, _)) => o.id,
        None => {
            let slug = unique_slug(&state, &gh.login.to_ascii_lowercase()).await?;
            let o = state.db.create_org(&gh.login, &slug).await?;
            state.db.add_member(o.id, user.id, "owner").await?;
            o.id
        }
    };
    let cookie = start_session(&state, &user, Some(org_id)).await?;
    state.db.audit(Some(org_id), Some(user.id), "auth.github_login", None, None).await?;
    let mut resp = Redirect::to(&format!("{}/", state.cfg.web_origin)).into_response();
    resp.headers_mut().append(header::SET_COOKIE, cookie);
    resp.headers_mut().append(header::SET_COOKIE, set_cookie(&state, STATE_COOKIE, "", 0));
    Ok(resp)
}

async fn unique_slug(state: &AppState, base: &str) -> ApiResult<String> {
    let base: String = base.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    let base = if base.is_empty() { "org".to_string() } else { base };
    for i in 0..50 {
        let s = if i == 0 { base.clone() } else { format!("{base}-{i}") };
        if state.db.get_org_by_slug(&s).await?.is_none() {
            return Ok(s);
        }
    }
    Ok(format!("{base}-{}", &random_token()[..8]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roles_are_ordered() {
        assert!(Role::Owner > Role::Admin && Role::Admin > Role::Member && Role::Member > Role::Viewer);
        assert_eq!(Role::parse("admin"), Some(Role::Admin));
        assert_eq!(Role::parse("root"), None);
    }
    #[test]
    fn parses_bearer_tokens() {
        let mut h = HeaderMap::new();
        assert_eq!(bearer_token(&h), None);
        h.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer mantis_abc"));
        assert_eq!(bearer_token(&h).as_deref(), Some("mantis_abc"));
        h.insert(header::AUTHORIZATION, HeaderValue::from_static("bearer   mantis_x "));
        assert_eq!(bearer_token(&h).as_deref(), Some("mantis_x"));
        h.insert(header::AUTHORIZATION, HeaderValue::from_static("Basic abc"));
        assert_eq!(bearer_token(&h), None);
    }
    #[test]
    fn parses_cookies() {
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, HeaderValue::from_static("a=1; mantis_session=abc; b=2"));
        assert_eq!(cookie_value(&h, SESSION_COOKIE).as_deref(), Some("abc"));
        assert_eq!(cookie_value(&h, "zzz"), None);
    }
}
