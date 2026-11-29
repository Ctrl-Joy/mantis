//! MANTIS server: Axum API + webhooks + SSE, job workers, analytics, config.

pub mod ai;
pub mod api;
pub mod auth;
pub mod cache;
pub mod config;
pub mod crypto;
pub mod error;
pub mod events;
pub mod jobs;
pub mod pipeline;
pub mod repo_access;
pub mod review_config;
pub mod search;
pub mod state;
pub mod validation;
pub mod workers;

use axum::{http::HeaderName, Router};
use state::AppState;
use std::time::Duration;
use tower_http::{
    cors::{AllowHeaders, AllowMethods, AllowOrigin, CorsLayer},
    limit::RequestBodyLimitLayer,
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    services::{ServeDir, ServeFile},
    timeout::TimeoutLayer,
    trace::TraceLayer,
};

/// Full application router: `/api/*` plus the built frontend (SPA fallback) when present.
pub fn app(state: AppState) -> Router {
    let cfg = &state.cfg;
    let req_id = HeaderName::from_static("x-request-id");
    let origins: Vec<axum::http::HeaderValue> =
        [cfg.web_origin.as_str(), cfg.public_url.as_str()].iter().filter_map(|o| o.parse().ok()).collect();
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_credentials(true)
        .allow_methods(AllowMethods::mirror_request())
        .allow_headers(AllowHeaders::mirror_request());
    let api = api::router()
        .layer(axum::middleware::from_fn_with_state(state.clone(), auth::origin_guard))
        .layer(TimeoutLayer::with_status_code(axum::http::StatusCode::REQUEST_TIMEOUT, Duration::from_secs(cfg.request_timeout_secs)))
        .layer(RequestBodyLimitLayer::new(cfg.body_limit_bytes));
    let mut router = Router::new().nest("/api", api);
    let index = cfg.web_dist.join("index.html");
    if index.exists() {
        router = router.fallback_service(ServeDir::new(&cfg.web_dist).fallback(ServeFile::new(index)));
    } else {
        router = router.fallback(|| async {
            error::ApiError::not_found("no such route (frontend not built: run `pnpm build` in web/)")
        });
    }
    router
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .layer(PropagateRequestIdLayer::new(req_id.clone()))
        .layer(SetRequestIdLayer::new(req_id, MakeRequestUuid))
        .with_state(state)
}

pub fn init_tracing(format: config::LogFormat) {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "info,tower_http=info,sqlx=warn".into());
    let b = tracing_subscriber::fmt().with_env_filter(filter);
    let _ = match format {
        config::LogFormat::Json => b.json().try_init(),
        config::LogFormat::Pretty => b.try_init(),
    };
}
