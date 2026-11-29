//! Run MANTIS on every case in-process, through the same API and review
//! pipeline a deployment uses (local repository → local pull request →
//! review job), and collect the open findings.

use crate::case::Case;
use crate::repos::{materialize, BASE_BRANCH, PR_BRANCH};
use crate::score::ReportedFinding;
use anyhow::{bail, Context, Result};
use axum::{body::Body, http::Request, Router};
use http_body_util::BodyExt;
use mantis_server::{config::AppConfig, state::AppState};
use serde_json::{json, Value};
use std::path::Path;
use tower::ServiceExt;

pub struct Runner {
    app: Router,
    pub state: AppState,
    cookie: String,
}

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.trim().is_empty())
}

impl Runner {
    /// Database: `DATABASE_URL`, else `MANTIS_TEST_DATABASE_URL`, else a
    /// throwaway pgvector container (Testcontainers).
    ///
    /// Models are opt-in (`use_models`): by default every key is ignored and
    /// every role runs on the deterministic mock provider, so a run never
    /// spends money or quota by accident. With `use_models`, keys and routing
    /// come from the usual env vars (`ANTHROPIC_API_KEY`, `GEMINI_API_KEY`,
    /// `MANTIS_AI_ROUTING`).
    pub async fn new(work: &Path, use_models: bool) -> Result<Self> {
        let url = match env("DATABASE_URL") {
            Some(u) => u,
            None => mantis_db::testing::database_url().await,
        };
        let mut cfg = AppConfig::for_tests(&url, work.join("data"));
        cfg.local_repo_roots = vec![work.to_path_buf()];
        if use_models {
            cfg.anthropic_api_key = mantis_server::config::Secret::new(env("ANTHROPIC_API_KEY").unwrap_or_default());
            cfg.gemini_api_key = mantis_server::config::Secret::new(env("GEMINI_API_KEY").unwrap_or_default());
            cfg.ai_routing = env("MANTIS_AI_ROUTING").map(Into::into);
            if let Some(e) = env("MANTIS_EMBEDDINGS") {
                cfg.embeddings.provider = e;
            }
        } else {
            cfg.anthropic_api_key = mantis_server::config::Secret::new("");
            cfg.gemini_api_key = mantis_server::config::Secret::new("");
            cfg.ai_routing = None;
            cfg.embeddings.provider = "hashing".into();
        }
        let db = mantis_db::Db::connect(&url, 10).await?;
        db.migrate().await?;
        let state = AppState::with_db(cfg, db).await?;
        let app = mantis_server::app(state.clone());
        let mut r = Self { app, state, cookie: String::new() };
        let login = format!("bench-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        let (s, _, c) = r.req("POST", "/api/auth/dev-login", Some(json!({"login": login}))).await?;
        if s != 200 {
            bail!("dev login failed ({s})");
        }
        r.cookie = c.context("no session cookie")?;
        Ok(r)
    }

    async fn req(&self, method: &str, path: &str, body: Option<Value>) -> Result<(u16, Value, Option<String>)> {
        let mut b = Request::builder().method(method).uri(path).header("content-type", "application/json");
        if !self.cookie.is_empty() {
            b = b.header("cookie", &self.cookie);
        }
        let resp = self.app.clone().oneshot(b.body(body.map(|v| Body::from(v.to_string())).unwrap_or_else(Body::empty))?).await?;
        let status = resp.status().as_u16();
        let cookie = resp.headers().get("set-cookie").and_then(|v| v.to_str().ok()).map(|v| v.split(';').next().unwrap_or("").to_string());
        let bytes = resp.into_body().collect().await?.to_bytes();
        Ok((status, serde_json::from_slice(&bytes).unwrap_or(Value::Null), cookie))
    }

    /// Review one case; returns its open findings and the providers used.
    pub async fn review(&self, case: &Case, repos: &Path) -> Result<(Vec<ReportedFinding>, Vec<String>)> {
        let dir = materialize(case, repos)?;
        let (s, repo, _) = self
            .req("POST", "/api/repos", Some(json!({"provider": "local", "path": dir, "name": format!("{}-{}", crate::repos::opaque(&case.id), &uuid::Uuid::new_v4().simple().to_string()[..6])})))
            .await?;
        if s != 201 {
            bail!("connect repository: HTTP {s}: {repo}");
        }
        let repo_id = repo["id"].as_str().context("repo id")?.to_string();
        let (s, pr, _) = self
            .req(
                "POST",
                &format!("/api/repos/{repo_id}/pulls/local"),
                Some(json!({"base": BASE_BRANCH, "head": PR_BRANCH, "title": case.title, "body": case.description})),
            )
            .await?;
        if s != 201 {
            bail!("open pull request: HTTP {s}: {pr}");
        }
        let review_id: uuid::Uuid = pr["review"]["id"].as_str().context("review id")?.parse()?;
        mantis_server::pipeline::review::run(&self.state, review_id, tokio_util::sync::CancellationToken::new()).await?;
        let review = self.state.db.get_review(review_id).await?;
        let findings = self
            .state
            .db
            .review_findings(review_id)
            .await?
            .into_iter()
            .filter(|f| f.status == "open")
            .map(|f| ReportedFinding {
                path: f.path.clone(),
                line: f.start_line.max(1) as u32,
                end_line: Some(f.end_line.max(f.start_line).max(1) as u32),
                category: Some(f.category.clone()),
                severity: Some(f.severity.clone()),
                title: f.title.clone(),
            })
            .collect();
        Ok((findings, review.providers))
    }
}
