//! AI provider routing status (`GET /api/settings/ai`) and router construction.
//! Keys are never returned — only whether each provider is configured.

use crate::state::AppState;
use serde_json::{json, Value};

#[cfg(feature = "review-pipeline")]
pub fn router(state: &AppState) -> std::sync::Arc<mantis_ai::ProviderRouter> {
    use std::sync::{Arc, OnceLock};
    static ROUTER: OnceLock<Arc<mantis_ai::ProviderRouter>> = OnceLock::new();
    ROUTER
        .get_or_init(|| {
            let cfg = match &state.cfg.ai_routing {
                Some(p) => mantis_ai::AiRoutingConfig::load(p).unwrap_or_else(|e| {
                    tracing::warn!(error = %e, "invalid MANTIS_AI_ROUTING; using default routing");
                    mantis_ai::AiRoutingConfig::default_routing()
                }),
                None => mantis_ai::AiRoutingConfig::default_routing(),
            };
            let (a, g) = (state.cfg.anthropic_api_key.clone(), state.cfg.gemini_api_key.clone());
            Arc::new(mantis_ai::ProviderRouter::from_config_with_env(&cfg, move |k| match k {
                "ANTHROPIC_API_KEY" => Some(a.expose().to_string()).filter(|s| !s.is_empty()),
                "GEMINI_API_KEY" => Some(g.expose().to_string()).filter(|s| !s.is_empty()),
                other => std::env::var(other).ok(),
            }))
        })
        .clone()
}

#[cfg(feature = "review-pipeline")]
pub fn provider_ids(router: &mantis_ai::ProviderRouter) -> Vec<String> {
    router.status().into_iter().filter(|s| s.configured && !s.roles.is_empty()).map(|s| s.id).collect()
}

pub fn status_json(state: &AppState) -> Value {
    let keys = json!({
        "anthropic": !state.cfg.anthropic_api_key.is_empty(),
        "gemini": !state.cfg.gemini_api_key.is_empty(),
    });
    #[cfg(feature = "review-pipeline")]
    {
        let st = router(state).status();
        let mock = st.iter().any(|s| s.id.starts_with("mock") && !s.roles.is_empty());
        json!({"review_engine": true, "providers": st, "keys_present": keys, "mock_in_use": mock,
               "routing_file": state.cfg.ai_routing})
    }
    #[cfg(not(feature = "review-pipeline"))]
    {
        json!({"review_engine": false, "providers": [], "keys_present": keys, "mock_in_use": true,
               "routing_file": state.cfg.ai_routing,
               "note": "review engine not built into this binary (feature review-pipeline)"})
    }
}
