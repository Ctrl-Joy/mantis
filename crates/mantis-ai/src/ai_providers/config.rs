//! AI routing configuration (`config/ai-routing.toml`, path in `MANTIS_AI_ROUTING`).
//!
//! ```toml
//! [defaults]
//! max_retries = 2
//!
//! [providers.anthropic]
//! api_key_env = "ANTHROPIC_API_KEY"
//! default_model = "claude-opus-5-5"
//!
//! [[roles.logic]]
//! provider = "anthropic"
//! model = "claude-opus-5-5"
//! max_tokens = 8000
//! ```
//! API keys are never stored in this file — only the *name* of the env var.

use mantis_core::{MantisError, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Model roles agents request clients for.
pub const ROLES: [&str; 11] = [
    "logic",
    "security",
    "performance",
    "architecture",
    "testing",
    "regression",
    "quality",
    "validator",
    "summary",
    "knowledge",
    // "Ask MANTIS": answers questions about a repository from retrieved code.
    "chat",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderConfig {
    /// Name of the env var holding the key (never the key itself).
    pub api_key_env: String,
    pub base_url: Option<String>,
    pub default_model: String,
    pub max_concurrency: usize,
    /// Requests per minute; 0 = unlimited.
    pub rpm: u32,
    pub timeout_secs: u64,
    pub enabled: bool,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            api_key_env: String::new(),
            base_url: None,
            default_model: String::new(),
            max_concurrency: 4,
            rpm: 0,
            timeout_secs: 120,
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleTarget {
    pub provider: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub temperature: Option<f32>,
}

impl RoleTarget {
    pub fn new(provider: &str, model: &str) -> Self {
        Self { provider: provider.into(), model: Some(model.into()), max_tokens: None, temperature: None }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoutingDefaults {
    /// Retries per target for retryable errors (429/5xx/timeouts).
    pub max_retries: u32,
    pub backoff_base_ms: u64,
    pub backoff_max_ms: u64,
    pub max_tokens: u32,
    pub temperature: f32,
    /// Repair attempts when the output is not valid JSON for the schema.
    pub repair_retries: u32,
}

impl Default for RoutingDefaults {
    fn default() -> Self {
        Self { max_retries: 2, backoff_base_ms: 500, backoff_max_ms: 8_000, max_tokens: 4096, temperature: 0.0, repair_retries: 1 }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiRoutingConfig {
    pub providers: HashMap<String, ProviderConfig>,
    pub roles: HashMap<String, Vec<RoleTarget>>,
    pub defaults: RoutingDefaults,
}

impl AiRoutingConfig {
    pub fn from_toml_str(s: &str) -> Result<Self> {
        toml::from_str(s).map_err(|e| MantisError::Invalid(format!("ai routing config: {e}")))
    }

    pub fn load(path: &std::path::Path) -> Result<Self> {
        let s = std::fs::read_to_string(path).map_err(|e| MantisError::Invalid(format!("cannot read {}: {e}", path.display())))?;
        Self::from_toml_str(&s)
    }

    /// `MANTIS_AI_ROUTING=<path>` if set, else [`AiRoutingConfig::default_routing`].
    pub fn from_env() -> Result<Self> {
        match std::env::var("MANTIS_AI_ROUTING") {
            Ok(p) if !p.trim().is_empty() => Self::load(std::path::Path::new(p.trim())),
            _ => Ok(Self::default_routing()),
        }
    }

    /// Built-in routing: every role → Anthropic, then Gemini. Unconfigured
    /// providers (no key in env) are skipped; with neither, roles use the mock.
    pub fn default_routing() -> Self {
        let mut providers = HashMap::new();
        providers.insert(
            "anthropic".to_string(),
            ProviderConfig {
                api_key_env: "ANTHROPIC_API_KEY".into(),
                default_model: crate::ai_providers::DEFAULT_ANTHROPIC_MODEL.into(),
                ..Default::default()
            },
        );
        providers.insert(
            "gemini".to_string(),
            ProviderConfig {
                api_key_env: "GEMINI_API_KEY".into(),
                default_model: crate::ai_providers::DEFAULT_GEMINI_MODEL.into(),
                ..Default::default()
            },
        );
        let roles = ROLES
            .iter()
            .map(|r| {
                (
                    r.to_string(),
                    vec![
                        RoleTarget { provider: "anthropic".into(), model: None, max_tokens: None, temperature: None },
                        RoleTarget { provider: "gemini".into(), model: None, max_tokens: None, temperature: None },
                    ],
                )
            })
            .collect();
        Self { providers, roles, defaults: RoutingDefaults::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_file_parses() {
        let s = include_str!("../../../../config/ai-routing.example.toml");
        let cfg = AiRoutingConfig::from_toml_str(s).unwrap();
        assert_eq!(cfg.providers["anthropic"].api_key_env, "ANTHROPIC_API_KEY");
        for r in ROLES {
            assert!(cfg.roles.contains_key(r), "role {r} missing from example");
        }
        assert_eq!(cfg.roles["logic"][0].provider, "anthropic");
    }

    #[test]
    fn default_routing_covers_roles() {
        let cfg = AiRoutingConfig::default_routing();
        assert_eq!(cfg.roles.len(), ROLES.len());
    }
}
