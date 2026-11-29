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

#[cfg(feature = "review-pipeline")]
fn routing_config(state: &AppState) -> mantis_ai::AiRoutingConfig {
    match &state.cfg.ai_routing {
        Some(p) => mantis_ai::AiRoutingConfig::load(p).unwrap_or_else(|_| mantis_ai::AiRoutingConfig::default_routing()),
        None => mantis_ai::AiRoutingConfig::default_routing(),
    }
}

/// `{providers:[{id,name,configured,models,env_var}], roles:[{role,chain,effective_provider,effective_model}]}`
pub fn status_json(state: &AppState) -> Value {
    #[cfg(feature = "review-pipeline")]
    {
        let cfg = routing_config(state);
        let status = router(state).status();
        let configured = |id: &str| status.iter().any(|s| s.id == id && s.configured);
        let mut providers: Vec<Value> = status
            .iter()
            .map(|s| {
                let env = cfg.providers.get(&s.id).map(|p| p.api_key_env.clone());
                json!({"id": s.id, "name": display_name(&s.id), "configured": s.configured, "models": s.models, "env_var": env, "roles": s.roles})
            })
            .collect();
        if !status.iter().any(|s| s.id.starts_with("mock")) {
            providers.push(
                json!({"id": "mock", "name": "Mock (deterministic)", "configured": true, "models": ["deterministic"], "env_var": null}),
            );
        }
        let mut role_names: Vec<&String> = cfg.roles.keys().collect();
        role_names.sort();
        let roles: Vec<Value> = role_names
            .into_iter()
            .map(|role| {
                let chain: Vec<Value> = cfg.roles[role]
                    .iter()
                    .map(|t| {
                        let model = t.model.clone().or_else(|| cfg.providers.get(&t.provider).map(|p| p.default_model.clone()));
                        json!({"provider": t.provider, "model": model})
                    })
                    .collect();
                let eff = cfg.roles[role].iter().find(|t| configured(&t.provider));
                let (ep, em) = match eff {
                    Some(t) => {
                        (t.provider.clone(), t.model.clone().or_else(|| cfg.providers.get(&t.provider).map(|p| p.default_model.clone())))
                    }
                    None => ("mock".to_string(), Some("deterministic".to_string())),
                };
                json!({"role": role, "chain": chain, "effective_provider": ep, "effective_model": em})
            })
            .collect();
        json!({"providers": providers, "roles": roles, "review_engine": true})
    }
    #[cfg(not(feature = "review-pipeline"))]
    {
        let _ = state;
        json!({"providers": [{"id": "mock", "name": "Mock (deterministic)", "configured": true, "models": ["deterministic"], "env_var": null}],
               "roles": [], "review_engine": false})
    }
}

#[cfg(feature = "review-pipeline")]
fn display_name(id: &str) -> String {
    match id {
        "anthropic" => "Anthropic Claude".into(),
        "gemini" => "Google Gemini".into(),
        x if x.starts_with("mock") => "Mock (deterministic)".into(),
        other => other.to_string(),
    }
}
