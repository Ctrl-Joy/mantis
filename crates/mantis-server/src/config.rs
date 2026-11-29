//! Environment configuration (architecture §6). `.env` is loaded via dotenvy
//! by `main`. Secrets are wrapped in [`Secret`], which never prints or
//! serializes its value.

use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::net::SocketAddr;
use std::path::PathBuf;

/// A secret value: `Debug` prints `<redacted>`; not `Serialize`.
#[derive(Clone, Default)]
pub struct Secret(String);

impl Secret {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() { "<unset>" } else { "<redacted>" })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthMode {
    Dev,
    Github,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFormat {
    Pretty,
    Json,
}

#[derive(Debug, Clone)]
pub struct GitHubSettings {
    pub app_id: Option<String>,
    pub app_slug: Option<String>,
    pub private_key_path: Option<PathBuf>,
    pub webhook_secret: Secret,
    pub client_id: Option<String>,
    pub client_secret: Secret,
    pub api_base: String,
    pub web_base: String,
    /// `GITHUB_PUBLIC_TOKEN`: optional token for reading public repositories that
    /// have no installation (read-only repos). Without it, GitHub's anonymous rate limit applies.
    pub public_token: Secret,
    /// `MANTIS_MAX_PUBLIC_REPO_MB`: largest public repository that may be added read-only.
    pub max_public_repo_mb: u64,
}

/// GitLab (gitlab.com or self-managed). Tokens are per repository (stored encrypted).
#[derive(Debug, Clone)]
pub struct GitLabSettings {
    /// Instance root, default `https://gitlab.com`.
    pub url: String,
    /// Compared with `X-Gitlab-Token`; GitLab webhooks are rejected while unset.
    pub webhook_secret: Secret,
}

/// Bitbucket Cloud. Tokens are per repository (stored encrypted).
#[derive(Debug, Clone)]
pub struct BitbucketSettings {
    /// REST base, default `https://api.bitbucket.org/2.0`.
    pub api_url: String,
    /// HMAC key for `X-Hub-Signature`; when unset, deliveries are accepted unsigned.
    pub webhook_secret: Secret,
}

#[derive(Debug, Clone)]
pub struct SandboxSettings {
    pub enabled: bool,
    pub memory_mb: u64,
    pub cpus: f32,
    pub timeout_secs: u64,
    pub pull_missing: bool,
}

/// Embeddings for semantic code search (`MANTIS_EMBEDDINGS`).
#[derive(Debug, Clone)]
pub struct EmbeddingSettings {
    /// `hashing` (default; local, deterministic, free), `gemini`, or `off`.
    pub provider: String,
    /// Provider model (Gemini default: `gemini-embedding-001`).
    pub model: Option<String>,
    pub base_url: Option<String>,
}

impl Default for EmbeddingSettings {
    fn default() -> Self {
        Self { provider: "hashing".into(), model: None, base_url: None }
    }
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub database_url: Secret,
    pub redis_url: Option<String>,
    pub bind: SocketAddr,
    pub public_url: String,
    /// Frontend dev origin allowed by CORS and used for post-login redirects.
    pub web_origin: String,
    pub data_dir: PathBuf,
    pub web_dist: PathBuf,
    pub secret_key: Secret,
    pub auth_mode: AuthMode,
    pub cookie_secure: bool,
    pub session_ttl_hours: i64,
    pub github: GitHubSettings,
    pub gitlab: GitLabSettings,
    pub bitbucket: BitbucketSettings,
    pub bot_handle: String,
    pub anthropic_api_key: Secret,
    pub gemini_api_key: Secret,
    pub ai_routing: Option<PathBuf>,
    pub embeddings: EmbeddingSettings,
    pub worker_concurrency: usize,
    /// Who may use this server's AI reviews, and how much (protects a public GitHub App).
    pub limits: UsageLimits,
    pub job_poll_ms: u64,
    pub stale_lock_secs: u64,
    pub sandbox: SandboxSettings,
    pub local_repo_roots: Vec<PathBuf>,
    pub log_format: LogFormat,
    pub request_timeout_secs: u64,
    pub body_limit_bytes: usize,
    pub db_max_connections: u32,
}

/// Review quotas, checked before any model call. 0 means unlimited; an empty
/// allowlist allows every account. Account names compare case-insensitively.
#[derive(Debug, Clone, Default)]
pub struct UsageLimits {
    /// `MANTIS_ALLOWED_ACCOUNTS`: repository owners this server reviews (empty: all).
    pub allowed_accounts: Vec<String>,
    /// `MANTIS_UNLIMITED_ACCOUNTS`: owners exempt from the daily per-account limit.
    pub unlimited_accounts: Vec<String>,
    /// `MANTIS_DAILY_REVIEWS_PER_ACCOUNT`: reviews per owner in any 24 hours.
    pub daily_per_account: u32,
    /// `MANTIS_MONTHLY_REVIEW_LIMIT`: reviews per calendar month (UTC) on the whole server.
    pub monthly: u32,
    /// `MANTIS_DAILY_QUESTIONS_PER_ACCOUNT`: "Ask MANTIS" answers per MANTIS organization in any 24 hours.
    pub daily_questions: u32,
    /// `MANTIS_MONTHLY_QUESTION_LIMIT`: answers per calendar month (UTC) on the whole server.
    pub monthly_questions: u32,
}

fn account_list(k: &str) -> Vec<String> {
    var(k).map(|v| v.split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect()).unwrap_or_default()
}

fn var(k: &str) -> Option<String> {
    std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn parse_or<T: std::str::FromStr>(k: &str, default: T) -> Result<T>
where
    T::Err: std::fmt::Display,
{
    match var(k) {
        Some(v) => v.parse::<T>().map_err(|e| anyhow::anyhow!("{k}: invalid value '{v}': {e}")),
        None => Ok(default),
    }
}

fn bool_or(k: &str, default: bool) -> Result<bool> {
    match var(k).map(|v| v.to_ascii_lowercase()) {
        None => Ok(default),
        Some(v) if ["1", "true", "yes", "on"].contains(&v.as_str()) => Ok(true),
        Some(v) if ["0", "false", "no", "off"].contains(&v.as_str()) => Ok(false),
        Some(v) => bail!("{k}: expected a boolean, got '{v}'"),
    }
}

/// Default allowlist for local repositories: the user's home and /tmp.
fn default_local_roots() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(h) = var("HOME") {
        v.push(PathBuf::from(h));
    }
    v.push(PathBuf::from("/tmp"));
    v
}

impl AppConfig {
    pub fn from_env() -> Result<Self> {
        let auth_mode = match var("MANTIS_AUTH_MODE").as_deref().unwrap_or("dev") {
            "dev" => AuthMode::Dev,
            "github" => AuthMode::Github,
            other => bail!("MANTIS_AUTH_MODE must be 'dev' or 'github', got '{other}'"),
        };
        let public_url = var("MANTIS_PUBLIC_URL").unwrap_or_else(|| "http://localhost:8080".into());
        let secret_key = match var("MANTIS_SECRET_KEY") {
            Some(k) if k.len() >= 16 => Secret::new(k),
            Some(_) => bail!("MANTIS_SECRET_KEY must be at least 16 characters (use `openssl rand -hex 32`)"),
            None if auth_mode == AuthMode::Dev => {
                tracing::warn!("MANTIS_SECRET_KEY is not set; using an insecure fixed development key");
                Secret::new("mantis-insecure-development-key-do-not-use-in-production")
            }
            None => bail!("MANTIS_SECRET_KEY is required when MANTIS_AUTH_MODE=github"),
        };
        let local_repo_roots = match var("MANTIS_LOCAL_REPO_ROOTS") {
            Some(v) => v.split([':', ',']).filter(|s| !s.trim().is_empty()).map(|s| PathBuf::from(s.trim())).collect(),
            // With GitHub login anyone with a GitHub account can sign in, so reading
            // folders on the server is opt-in (set MANTIS_LOCAL_REPO_ROOTS).
            None if auth_mode == AuthMode::Github => Vec::new(),
            None => default_local_roots(),
        };
        let log_format = match var("MANTIS_LOG_FORMAT").as_deref() {
            Some("json") => LogFormat::Json,
            _ => LogFormat::Pretty,
        };
        let cfg = Self {
            database_url: Secret::new(var("DATABASE_URL").unwrap_or_else(|| "postgres://postgres@localhost:5432/mantis".into())),
            redis_url: var("REDIS_URL"),
            // PaaS hosts (Render, Railway, Koyeb, ...) pass the port to listen on in `PORT`.
            bind: match var("PORT") {
                Some(p) => {
                    format!("0.0.0.0:{}", p.parse::<u16>().map_err(|e| anyhow::anyhow!("PORT={p}: {e}"))?).parse().expect("valid addr")
                }
                None => parse_or("MANTIS_BIND", "127.0.0.1:8080".parse().expect("valid default"))?,
            },
            cookie_secure: bool_or("MANTIS_COOKIE_SECURE", public_url.starts_with("https://"))?,
            public_url: public_url.trim_end_matches('/').to_string(),
            web_origin: var("MANTIS_WEB_ORIGIN").unwrap_or_else(|| "http://localhost:5173".into()).trim_end_matches('/').to_string(),
            data_dir: PathBuf::from(var("MANTIS_DATA_DIR").unwrap_or_else(|| "./data".into())),
            web_dist: PathBuf::from(var("MANTIS_WEB_DIST").unwrap_or_else(|| "web/dist".into())),
            secret_key,
            auth_mode,
            session_ttl_hours: parse_or("MANTIS_SESSION_TTL_HOURS", 24 * 14)?,
            github: GitHubSettings {
                app_id: var("GITHUB_APP_ID"),
                app_slug: var("GITHUB_APP_SLUG"),
                private_key_path: var("GITHUB_APP_PRIVATE_KEY_PATH").map(PathBuf::from),
                webhook_secret: Secret::new(var("GITHUB_WEBHOOK_SECRET").unwrap_or_default()),
                client_id: var("GITHUB_CLIENT_ID"),
                client_secret: Secret::new(var("GITHUB_CLIENT_SECRET").unwrap_or_default()),
                api_base: var("GITHUB_API_URL").unwrap_or_else(|| "https://api.github.com".into()),
                web_base: var("GITHUB_WEB_URL").unwrap_or_else(|| "https://github.com".into()),
                public_token: Secret::new(var("GITHUB_PUBLIC_TOKEN").unwrap_or_default()),
                max_public_repo_mb: parse_or::<u64>("MANTIS_MAX_PUBLIC_REPO_MB", 300)?,
            },
            gitlab: GitLabSettings {
                url: var("GITLAB_URL").unwrap_or_else(|| "https://gitlab.com".into()).trim_end_matches('/').to_string(),
                webhook_secret: Secret::new(var("GITLAB_WEBHOOK_SECRET").unwrap_or_default()),
            },
            bitbucket: BitbucketSettings {
                api_url: var("BITBUCKET_API_URL")
                    .unwrap_or_else(|| "https://api.bitbucket.org/2.0".into())
                    .trim_end_matches('/')
                    .to_string(),
                webhook_secret: Secret::new(var("BITBUCKET_WEBHOOK_SECRET").unwrap_or_default()),
            },
            bot_handle: var("MANTIS_BOT_HANDLE").unwrap_or_else(|| "mantis".into()),
            anthropic_api_key: Secret::new(var("ANTHROPIC_API_KEY").unwrap_or_default()),
            gemini_api_key: Secret::new(var("GEMINI_API_KEY").unwrap_or_default()),
            ai_routing: var("MANTIS_AI_ROUTING").map(PathBuf::from),
            embeddings: EmbeddingSettings {
                provider: var("MANTIS_EMBEDDINGS").unwrap_or_else(|| "hashing".into()).to_ascii_lowercase(),
                model: var("MANTIS_EMBEDDING_MODEL"),
                base_url: var("MANTIS_EMBEDDING_BASE_URL"),
            },
            worker_concurrency: parse_or::<usize>("MANTIS_WORKER_CONCURRENCY", 2)?.clamp(1, 64),
            limits: UsageLimits {
                allowed_accounts: account_list("MANTIS_ALLOWED_ACCOUNTS"),
                unlimited_accounts: account_list("MANTIS_UNLIMITED_ACCOUNTS"),
                daily_per_account: parse_or::<u32>("MANTIS_DAILY_REVIEWS_PER_ACCOUNT", 10)?,
                monthly: parse_or::<u32>("MANTIS_MONTHLY_REVIEW_LIMIT", 300)?,
                daily_questions: parse_or::<u32>("MANTIS_DAILY_QUESTIONS_PER_ACCOUNT", 30)?,
                monthly_questions: parse_or::<u32>("MANTIS_MONTHLY_QUESTION_LIMIT", 1000)?,
            },
            job_poll_ms: parse_or("MANTIS_JOB_POLL_MS", 1000)?,
            stale_lock_secs: parse_or("MANTIS_JOB_STALE_SECS", 900)?,
            sandbox: SandboxSettings {
                enabled: bool_or("MANTIS_SANDBOX_ENABLED", true)?,
                memory_mb: parse_or("MANTIS_SANDBOX_MEMORY_MB", 2048)?,
                cpus: parse_or("MANTIS_SANDBOX_CPUS", 2.0)?,
                timeout_secs: parse_or("MANTIS_SANDBOX_TIMEOUT_SECS", 600)?,
                pull_missing: bool_or("MANTIS_SANDBOX_PULL", true)?,
            },
            local_repo_roots,
            log_format,
            request_timeout_secs: parse_or("MANTIS_REQUEST_TIMEOUT_SECS", 30)?,
            body_limit_bytes: parse_or("MANTIS_BODY_LIMIT_BYTES", 25 * 1024 * 1024)?,
            db_max_connections: parse_or("MANTIS_DB_MAX_CONNECTIONS", 20)?,
        };
        if cfg.auth_mode == AuthMode::Github && (cfg.github.client_id.is_none() || cfg.github.client_secret.is_empty()) {
            bail!("MANTIS_AUTH_MODE=github requires GITHUB_CLIENT_ID and GITHUB_CLIENT_SECRET");
        }
        Ok(cfg)
    }

    /// Minimal config for tests: dev auth, given database, no redis, sandbox off.
    pub fn for_tests(database_url: &str, data_dir: PathBuf) -> Self {
        Self {
            database_url: Secret::new(database_url),
            redis_url: None,
            bind: "127.0.0.1:0".parse().expect("addr"),
            public_url: "http://localhost:8080".into(),
            web_origin: "http://localhost:5173".into(),
            web_dist: data_dir.join("no-web-dist"),
            data_dir,
            secret_key: Secret::new("test-secret-key-0123456789abcdef"),
            auth_mode: AuthMode::Dev,
            cookie_secure: false,
            session_ttl_hours: 24,
            github: GitHubSettings {
                app_id: None,
                app_slug: None,
                private_key_path: None,
                webhook_secret: Secret::new("test-webhook-secret"),
                client_id: None,
                client_secret: Secret::default(),
                api_base: "http://127.0.0.1:9".into(),
                web_base: "http://127.0.0.1:9".into(),
                public_token: Secret::default(),
                max_public_repo_mb: 300,
            },
            gitlab: GitLabSettings { url: "http://127.0.0.1:9".into(), webhook_secret: Secret::new("test-gitlab-token") },
            bitbucket: BitbucketSettings { api_url: "http://127.0.0.1:9/2.0".into(), webhook_secret: Secret::new("test-bitbucket-secret") },
            bot_handle: "mantis".into(),
            anthropic_api_key: Secret::default(),
            gemini_api_key: Secret::default(),
            ai_routing: None,
            embeddings: EmbeddingSettings::default(),
            worker_concurrency: 1,
            limits: UsageLimits::default(),
            job_poll_ms: 200,
            stale_lock_secs: 900,
            sandbox: SandboxSettings { enabled: false, memory_mb: 512, cpus: 1.0, timeout_secs: 60, pull_missing: false },
            local_repo_roots: vec![std::env::temp_dir(), PathBuf::from("/tmp")],
            log_format: LogFormat::Pretty,
            request_timeout_secs: 30,
            body_limit_bytes: 25 * 1024 * 1024,
            db_max_connections: 5,
        }
    }

    pub fn repos_dir(&self) -> PathBuf {
        self.data_dir.join("repos")
    }
    pub fn worktrees_dir(&self) -> PathBuf {
        self.data_dir.join("worktrees")
    }

    pub fn github_app_configured(&self) -> bool {
        self.github.app_id.is_some() && self.github.private_key_path.is_some()
    }

    pub fn load_github_key(&self) -> Result<Option<String>> {
        match &self.github.private_key_path {
            Some(p) => {
                Ok(Some(std::fs::read_to_string(p).with_context(|| format!("reading GITHUB_APP_PRIVATE_KEY_PATH {}", p.display()))?))
            }
            None => Ok(None),
        }
    }

    /// Public, non-secret view for `/api/settings`.
    pub fn public_view(&self) -> serde_json::Value {
        serde_json::json!({
            "auth_mode": self.auth_mode,
            "public_url": self.public_url,
            "web_origin": self.web_origin,
            "redis_configured": self.redis_url.is_some(),
            "github_app_configured": self.github_app_configured(),
            "github_app_slug": self.github.app_slug,
            "github_oauth_configured": self.github.client_id.is_some() && !self.github.client_secret.is_empty(),
            "github_webhook_secret_configured": !self.github.webhook_secret.is_empty(),
            "gitlab_url": self.gitlab.url,
            "gitlab_webhook_secret_configured": !self.gitlab.webhook_secret.is_empty(),
            "bitbucket_api_url": self.bitbucket.api_url,
            "bitbucket_webhook_secret_configured": !self.bitbucket.webhook_secret.is_empty(),
            "bot_handle": self.bot_handle,
            "worker_concurrency": self.worker_concurrency,
            "sandbox": {
                "enabled": self.sandbox.enabled,
                "memory_mb": self.sandbox.memory_mb,
                "cpus": self.sandbox.cpus,
                "timeout_secs": self.sandbox.timeout_secs,
            },
            "local_repo_roots": self.local_repo_roots,
            "embeddings": {"provider": self.embeddings.provider, "model": self.embeddings.model},
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn secrets_are_redacted() {
        let s = Secret::new("hunter2");
        assert_eq!(format!("{s:?}"), "<redacted>");
        let cfg = AppConfig::for_tests("postgres://u:pw@h/db", "/tmp/x".into());
        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains("pw@"), "{dbg}");
        assert!(!dbg.contains("test-secret-key"));
        assert!(!cfg.public_view().to_string().contains("test-webhook-secret"));
        assert!(!dbg.contains("test-gitlab-token") && !dbg.contains("test-bitbucket-secret"), "{dbg}");
        let view = cfg.public_view().to_string();
        assert!(!view.contains("test-gitlab-token") && !view.contains("test-bitbucket-secret"));
    }
}
