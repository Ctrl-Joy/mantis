//! Shared HTTP error classification for vendor adapters.

use crate::ai_providers::types::provider_error;
use mantis_core::MantisError;

/// Map a non-success HTTP status (+ body) to a provider error.
/// 408/409/429/5xx/529 and "overloaded"/"unavailable"/"resource exhausted"
/// bodies are retryable; other 4xx are not (bad request, auth, not found).
pub fn classify_status(provider: &str, status: u16, body: &str) -> MantisError {
    let lower = body.to_ascii_lowercase();
    let retryable = matches!(status, 408 | 409 | 425 | 429 | 529)
        || status >= 500
        || lower.contains("overloaded")
        || lower.contains("\"unavailable\"")
        || lower.contains("resource_exhausted");
    // Keep the error message short and free of request content.
    let snippet: String = body.chars().take(300).collect();
    provider_error(provider, format!("HTTP {status}: {snippet}"), retryable)
}

/// Transport errors (connect, reset, timeout) are retryable; body decode errors are not.
pub fn classify_transport(provider: &str, err: &reqwest::Error) -> MantisError {
    let retryable = err.is_timeout() || err.is_connect() || err.is_request() || err.is_body();
    // reqwest errors may embed the URL; our URLs never carry keys (headers only).
    provider_error(provider, format!("transport: {err}"), retryable)
}
