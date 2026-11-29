//! Shared application state.

use crate::{cache::Cache, config::AppConfig, crypto::Crypto, events::EventBus, search::HybridSearch};
use anyhow::Result;
use mantis_core::TestExecutor;
use mantis_db::Db;
use mantis_integrations::{GitHubApp, GitHubConfig, GitHubOAuth};
use mantis_sandbox::{DockerExecutor, SandboxConfig};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

#[derive(Clone)]
pub struct AppState(pub Arc<Inner>);

pub struct Inner {
    pub cfg: AppConfig,
    pub db: Db,
    pub events: EventBus,
    pub crypto: Crypto,
    pub github_app: Option<Arc<GitHubApp>>,
    pub oauth: Option<GitHubOAuth>,
    pub sandbox: Option<Arc<DockerExecutor>>,
    /// Redis cache + cross-process locks (no-op without Redis).
    pub cache: Cache,
    /// Hybrid code search (Tantivy + Postgres FTS + pgvector).
    pub search: Arc<HybridSearch>,
    docker_cache: Mutex<Option<(Instant, bool)>>,
}

impl std::ops::Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl AppState {
    pub async fn build(cfg: AppConfig) -> Result<Self> {
        let db = Db::connect(cfg.database_url.expose(), cfg.db_max_connections).await?;
        Self::with_db(cfg, db).await
    }

    pub async fn with_db(cfg: AppConfig, db: Db) -> Result<Self> {
        std::fs::create_dir_all(cfg.repos_dir())?;
        std::fs::create_dir_all(cfg.worktrees_dir())?;
        let events = EventBus::new(cfg.redis_url.as_deref()).await;
        let crypto = Crypto::new(cfg.secret_key.expose());
        let gh_cfg = GitHubConfig {
            api_base: cfg.github.api_base.clone(),
            web_base: cfg.github.web_base.clone(),
            app_id: cfg.github.app_id.clone(),
            private_key_pem: cfg.load_github_key()?,
            client_id: cfg.github.client_id.clone(),
            client_secret: Some(cfg.github.client_secret.expose().to_string()).filter(|s| !s.is_empty()),
            timeout_secs: 30,
            retry: Default::default(),
        };
        let github_app = if cfg.github_app_configured() {
            match GitHubApp::new(gh_cfg.clone()) {
                Ok(a) => Some(Arc::new(a)),
                Err(e) => {
                    tracing::error!(error = %e, "GitHub App is configured but could not be initialised");
                    None
                }
            }
        } else {
            None
        };
        let oauth = GitHubOAuth::new(gh_cfg).ok();
        let sandbox = cfg.sandbox.enabled.then(|| {
            Arc::new(DockerExecutor::new(SandboxConfig {
                max_memory_mb: cfg.sandbox.memory_mb,
                max_cpus: cfg.sandbox.cpus,
                max_timeout_secs: cfg.sandbox.timeout_secs,
                pull_missing: cfg.sandbox.pull_missing,
                scratch_root: Some(cfg.data_dir.join("sandbox")),
                ..Default::default()
            }))
        });
        let cache = Cache::new(cfg.redis_url.as_deref()).await;
        let search = Arc::new(HybridSearch::new(db.clone(), crate::search::embedder(&cfg), cache.clone(), cfg.data_dir.join("search")));
        Ok(Self(Arc::new(Inner { cfg, db, events, crypto, github_app, oauth, sandbox, cache, search, docker_cache: Mutex::new(None) })))
    }

    /// Docker availability, cached for 30 s (health checks are frequent).
    pub async fn docker_available(&self) -> bool {
        let Some(sb) = &self.sandbox else { return false };
        let mut g = self.docker_cache.lock().await;
        if let Some((at, v)) = *g {
            if at.elapsed() < Duration::from_secs(30) {
                return v;
            }
        }
        let v = sb.available().await;
        *g = Some((Instant::now(), v));
        v
    }
}
