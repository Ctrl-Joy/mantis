//! GitHub: App authentication (JWT RS256 → installation token), user OAuth,
//! and the REST-backed [`GitHubProvider`].

mod provider;
pub mod ratelimit;

pub use provider::{extract_fingerprint, FileWrite, GitHubProvider, OpenPull, PullHead, ReviewThread};
pub use ratelimit::RetryPolicy;
use reqwest::Method;

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use mantis_core::{MantisError, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

pub const API_VERSION: &str = "2022-11-28";
pub const USER_AGENT: &str = "mantis-code-review";

#[derive(Clone)]
pub struct GitHubConfig {
    /// REST base, default `https://api.github.com` (overridable for GHES / tests).
    pub api_base: String,
    /// Web base for OAuth, default `https://github.com`.
    pub web_base: String,
    pub app_id: Option<String>,
    /// PEM contents of the App private key.
    pub private_key_pem: Option<String>,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub timeout_secs: u64,
    /// Rate-limit waits, retries and write spacing for every request.
    pub retry: RetryPolicy,
}

impl std::fmt::Debug for GitHubConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitHubConfig")
            .field("api_base", &self.api_base)
            .field("web_base", &self.web_base)
            .field("app_id", &self.app_id)
            .field("private_key_pem", &self.private_key_pem.as_ref().map(|_| "<redacted>"))
            .field("client_id", &self.client_id)
            .field("client_secret", &self.client_secret.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

impl Default for GitHubConfig {
    fn default() -> Self {
        Self {
            api_base: "https://api.github.com".into(),
            web_base: "https://github.com".into(),
            app_id: None,
            private_key_pem: None,
            client_id: None,
            client_secret: None,
            timeout_secs: 30,
            retry: RetryPolicy::default(),
        }
    }
}

pub(crate) fn http_client(timeout_secs: u64) -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(std::time::Duration::from_secs(timeout_secs.max(1)))
        .build()
        .map_err(|e| MantisError::Integration(format!("http client: {e}")))
}

/// Map a non-success GitHub response (status + body) into a `MantisError`.
pub(crate) fn error_from_parts(status: u16, text: &str) -> MantisError {
    let msg = serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(str::to_string))
        .unwrap_or_else(|| text.chars().take(300).collect());
    match status {
        401 => MantisError::Unauthorized(format!("github: {msg}")),
        403 => MantisError::Forbidden(format!("github: {msg}")),
        404 => MantisError::NotFound(format!("github: {msg}")),
        409 => MantisError::Conflict(format!("github: {msg}")),
        422 => MantisError::Invalid(format!("github: {msg}")),
        s => MantisError::Integration(format!("github {s}: {msg}")),
    }
}

pub(crate) fn net_err(e: reqwest::Error) -> MantisError {
    if e.is_timeout() {
        MantisError::Timeout(format!("github request: {e}"))
    } else {
        MantisError::Integration(format!("github request: {e}"))
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AppClaims {
    pub iat: i64,
    pub exp: i64,
    pub iss: String,
}

#[derive(Debug, Clone)]
struct CachedToken {
    token: String,
    expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallationInfo {
    pub id: i64,
    pub account_login: String,
    pub account_type: Option<String>,
}

/// A GitHub App: signs app JWTs and mints/caches installation access tokens.
pub struct GitHubApp {
    cfg: GitHubConfig,
    app_id: String,
    key: EncodingKey,
    http: reqwest::Client,
    cache: Mutex<HashMap<i64, CachedToken>>,
}

impl std::fmt::Debug for GitHubApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitHubApp").field("app_id", &self.app_id).finish()
    }
}

impl GitHubApp {
    pub fn new(cfg: GitHubConfig) -> Result<Self> {
        let app_id = cfg
            .app_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| MantisError::Invalid("GITHUB_APP_ID is not configured".into()))?;
        let pem = cfg.private_key_pem.clone().ok_or_else(|| MantisError::Invalid("GitHub App private key is not configured".into()))?;
        let key =
            EncodingKey::from_rsa_pem(pem.as_bytes()).map_err(|e| MantisError::Invalid(format!("invalid GitHub App private key: {e}")))?;
        let http = http_client(cfg.timeout_secs)?;
        Ok(Self { cfg, app_id, key, http, cache: Mutex::new(HashMap::new()) })
    }

    pub fn config(&self) -> &GitHubConfig {
        &self.cfg
    }

    /// App JWT: `iat = now-60s` (clock skew), `exp = now+9m` (GitHub max is 10m).
    pub fn app_jwt(&self) -> Result<String> {
        let now = Utc::now().timestamp();
        let claims = AppClaims { iat: now - 60, exp: now + 9 * 60, iss: self.app_id.clone() };
        jsonwebtoken::encode(&Header::new(Algorithm::RS256), &claims, &self.key)
            .map_err(|e| MantisError::Internal(format!("sign app jwt: {e}")))
    }

    /// Installation token, cached until 5 minutes before expiry.
    pub async fn installation_token(&self, installation_id: i64) -> Result<String> {
        let mut cache = self.cache.lock().await;
        if let Some(t) = cache.get(&installation_id) {
            if t.expires_at - ChronoDuration::minutes(5) > Utc::now() {
                return Ok(t.token.clone());
            }
        }
        #[derive(Deserialize)]
        struct TokenResp {
            token: String,
            expires_at: DateTime<Utc>,
        }
        let url = format!("{}/app/installations/{installation_id}/access_tokens", self.cfg.api_base);
        let resp = self
            .http
            .post(url)
            .bearer_auth(self.app_jwt()?)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", API_VERSION);
        let resp = ratelimit::send(resp, &Method::POST, &format!("app:{}", self.cfg.api_base), &self.cfg.retry).await?;
        let t: TokenResp = resp.json().await.map_err(net_err)?;
        cache.insert(installation_id, CachedToken { token: t.token.clone(), expires_at: t.expires_at });
        Ok(t.token)
    }

    /// Drop a cached token (e.g. after a 401).
    pub async fn invalidate(&self, installation_id: i64) {
        self.cache.lock().await.remove(&installation_id);
    }

    pub async fn get_installation(&self, installation_id: i64) -> Result<InstallationInfo> {
        #[derive(Deserialize)]
        struct Acc {
            login: String,
            #[serde(rename = "type")]
            kind: Option<String>,
        }
        #[derive(Deserialize)]
        struct Inst {
            id: i64,
            account: Acc,
        }
        let resp = self
            .http
            .get(format!("{}/app/installations/{installation_id}", self.cfg.api_base))
            .bearer_auth(self.app_jwt()?)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", API_VERSION);
        let resp = ratelimit::send(resp, &Method::GET, &format!("app:{}", self.cfg.api_base), &self.cfg.retry).await?;
        let i: Inst = resp.json().await.map_err(net_err)?;
        Ok(InstallationInfo { id: i.id, account_login: i.account.login, account_type: i.account.kind })
    }

    pub fn provider(self: &Arc<Self>, installation_id: i64) -> GitHubProvider {
        GitHubProvider::for_installation(self.clone(), installation_id)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitHubUser {
    pub id: i64,
    pub login: String,
    pub name: Option<String>,
    pub email: Option<String>,
    pub avatar_url: Option<String>,
}

/// GitHub OAuth (user login).
#[derive(Debug, Clone)]
pub struct GitHubOAuth {
    cfg: GitHubConfig,
    http: reqwest::Client,
}

impl GitHubOAuth {
    pub fn new(cfg: GitHubConfig) -> Result<Self> {
        if cfg.client_id.as_deref().unwrap_or("").is_empty() || cfg.client_secret.as_deref().unwrap_or("").is_empty() {
            return Err(MantisError::Invalid("GITHUB_CLIENT_ID/GITHUB_CLIENT_SECRET are not configured".into()));
        }
        let http = http_client(cfg.timeout_secs)?;
        Ok(Self { cfg, http })
    }

    pub fn authorize_url(&self, state: &str, redirect_uri: &str) -> String {
        let q = [
            ("client_id", self.cfg.client_id.as_deref().unwrap_or("")),
            ("redirect_uri", redirect_uri),
            ("state", state),
            ("scope", "read:user user:email"),
            // A public App: people without a GitHub account may create one on the way.
            ("allow_signup", "true"),
            // Always show GitHub's account picker. Without it GitHub signs the browser's
            // current github.com account straight back in, even after a MANTIS sign-out.
            ("prompt", "select_account"),
        ];
        let qs: Vec<String> = q.iter().map(|(k, v)| format!("{k}={}", urlencode(v))).collect();
        format!("{}/login/oauth/authorize?{}", self.cfg.web_base, qs.join("&"))
    }

    /// Exchange the callback `code` for a user access token.
    pub async fn exchange_code(&self, code: &str, redirect_uri: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct Resp {
            access_token: Option<String>,
            error: Option<String>,
            error_description: Option<String>,
        }
        let resp = self.http.post(format!("{}/login/oauth/access_token", self.cfg.web_base)).header("Accept", "application/json").json(
            &serde_json::json!({
                "client_id": self.cfg.client_id,
                "client_secret": self.cfg.client_secret,
                "code": code,
                "redirect_uri": redirect_uri,
            }),
        );
        let resp = ratelimit::send(resp, &Method::POST, &format!("oauth:{}", self.cfg.web_base), &self.cfg.retry).await?;
        let r: Resp = resp.json().await.map_err(net_err)?;
        match (r.access_token, r.error) {
            (Some(t), _) if !t.is_empty() => Ok(t),
            (_, e) => Err(MantisError::Unauthorized(format!(
                "github oauth: {}",
                r.error_description.or(e).unwrap_or_else(|| "no access token".into())
            ))),
        }
    }

    pub async fn fetch_user(&self, token: &str) -> Result<GitHubUser> {
        let resp = self
            .http
            .get(format!("{}/user", self.cfg.api_base))
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", API_VERSION);
        let resp = ratelimit::send(resp, &Method::GET, &format!("oauth:{}", self.cfg.api_base), &self.cfg.retry).await?;
        resp.json().await.map_err(net_err)
    }
}

pub(crate) fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
