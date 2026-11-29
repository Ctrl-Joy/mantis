//! MANTIS AI provider layer.
//!
//! Agents never talk to a model vendor directly: they ask the
//! [`ProviderRouter`] for a [`RoleClient`] (`router.client("logic")`) and send
//! a [`CompletionRequest`]. The router applies the role's provider chain,
//! concurrency/rate limits, timeouts, retries with backoff, fallback, strict
//! JSON parsing + schema validation (with one repair retry), per-review token
//! budgets, and records every call as a [`ModelCallRecord`].
//!
//! Providers: [`MockProvider`] (deterministic, never invents findings),
//! [`AnthropicProvider`] (Messages API) and [`GeminiProvider`]
//! (generativelanguage v1beta). API keys are read server-side from the
//! environment / config and are never logged (`Debug` is redacted).

pub mod ai_providers;

pub use ai_providers::*;
pub mod embeddings;

pub use embeddings::{EmbedKind, Embedder, GeminiEmbedder, HashingEmbedder, EMBEDDING_DIMS};
