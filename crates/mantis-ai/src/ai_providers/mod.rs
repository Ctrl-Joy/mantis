//! Provider abstraction, adapters and the role router.

pub mod anthropic;
pub mod budget;
pub mod config;
pub mod gemini;
pub mod http;
pub mod mock;
pub mod router;
pub mod schema;
pub mod schemas;
pub mod sse;
pub mod types;

pub use anthropic::{AnthropicProvider, ANTHROPIC_VERSION, DEFAULT_ANTHROPIC_MODEL};
pub use budget::{is_budget_exceeded, Budget};
pub use config::{AiRoutingConfig, ProviderConfig, RoleTarget, RoutingDefaults, ROLES};
pub use gemini::{GeminiProvider, DEFAULT_GEMINI_MODEL};
pub use mock::MockProvider;
pub use router::{
    CallLog, ModelCallRecord, ProviderLimits, ProviderRouter, ProviderStatus, RoleClient,
    RouterBuilder,
};
pub use schema::{extract_json, minimal_instance, validate};
pub use types::*;
