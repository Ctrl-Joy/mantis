//! Rate-limit-aware sending shared by every SCM client (GitHub, GitLab,
//! Bitbucket): the behaviour of Octokit's throttling + retry plugins, without
//! a Node dependency.
//!
//! * **Primary limit** — 403/429 with `x-ratelimit-remaining: 0` (GitHub,
//!   Bitbucket) or `ratelimit-remaining: 0` (GitLab): wait until
//!   `x-ratelimit-reset` / `ratelimit-reset`, then retry. Reset values are
//!   epoch seconds (GitHub, GitLab) or, when small, delta seconds (IETF
//!   `RateLimit-Reset` draft).
//! * **Secondary limit** — 403/429 with `retry-after`: wait that long; a 429
//!   with no header, or a 403 whose message mentions a secondary/abuse rate
//!   limit: wait `secondary_default` (GitHub: "wait at least one minute").
//! * **Server errors** — 500/502/503/504 and connection errors: exponential
//!   backoff, only for idempotent requests (a retried POST could post a review twice).
//! * **Write spacing** — mutating requests for the same installation/token are
//!   spaced at least `write_spacing` apart (GitHub: wait ≥ 1 s between
//!   POST/PATCH/PUT/DELETE requests).
//!
//! Waits longer than `max_wait`, or more than `max_retries` retries, give up
//! with a *retryable* error so the job queue retries later with its own backoff.

use mantis_core::{MantisError, Result};
use reqwest::{Method, RequestBuilder, Response};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub max_retries: u32,
    /// Longest single wait honoured in-process.
    pub max_wait: Duration,
    /// First backoff for server errors (doubles each retry).
    pub base_backoff: Duration,
    /// Minimum gap between mutating requests per installation / token.
    pub write_spacing: Duration,
    /// Wait for a secondary limit that gives no `retry-after`.
    pub secondary_default: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 3,
            max_wait: Duration::from_secs(90),
            base_backoff: Duration::from_secs(1),
            write_spacing: Duration::from_secs(1),
            secondary_default: Duration::from_secs(60),
        }
    }
}

/// How one SCM names itself in errors and maps its failures.
#[derive(Debug, Clone, Copy)]
pub struct Vendor {
    pub name: &'static str,
    /// Map a non-success (status, body) to an error.
    pub error_from_parts: fn(u16, &str) -> MantisError,
    /// Map a transport error.
    pub net_err: fn(reqwest::Error) -> MantisError,
}

fn is_mutating(m: &Method) -> bool {
    !matches!(*m, Method::GET | Method::HEAD | Method::OPTIONS)
}

fn header<'a>(r: &'a Response, k: &str) -> Option<&'a str> {
    r.headers().get(k).and_then(|v| v.to_str().ok())
}

/// A reset header value as a wait: epoch seconds when it looks like a
/// timestamp, otherwise a delta in seconds.
fn reset_wait(value: &str, now: i64) -> Option<Duration> {
    let v = value.trim().parse::<i64>().ok()?;
    if v > 1_000_000_000 {
        Some(Duration::from_secs((v - now).max(0) as u64 + 1))
    } else {
        Some(Duration::from_secs(v.max(0) as u64))
    }
}

/// How long the headers ask us to wait, for 403/429 responses.
fn header_wait(r: &Response, status: u16) -> Option<Duration> {
    if let Some(secs) = header(r, "retry-after").and_then(|v| v.trim().parse::<u64>().ok()) {
        return Some(Duration::from_secs(secs));
    }
    let now = chrono::Utc::now().timestamp();
    for (remaining, reset) in [("x-ratelimit-remaining", "x-ratelimit-reset"), ("ratelimit-remaining", "ratelimit-reset")] {
        let exhausted = header(r, remaining).map(str::trim) == Some("0");
        if exhausted || status == 429 {
            if let Some(w) = header(r, reset).and_then(|v| reset_wait(v, now)) {
                return Some(w);
            }
        }
    }
    None
}

fn mentions_rate_limit(body: &str) -> bool {
    let b = body.to_ascii_lowercase();
    b.contains("secondary rate limit") || b.contains("abuse detection") || b.contains("rate limit exceeded")
}

fn gates() -> &'static Mutex<HashMap<String, Instant>> {
    static G: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    G.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Space mutating requests for `key` at least `spacing` apart.
async fn write_gate(key: &str, spacing: Duration) {
    if spacing.is_zero() {
        return;
    }
    let wait = {
        let mut g = gates().lock().await;
        let now = Instant::now();
        let next = g.get(key).map(|last| *last + spacing).filter(|t| *t > now);
        let slot = next.unwrap_or(now);
        g.insert(key.to_string(), slot);
        slot.saturating_duration_since(now)
    };
    if !wait.is_zero() {
        tokio::time::sleep(wait).await;
    }
}

fn limited(vendor: &Vendor, msg: String) -> MantisError {
    MantisError::Provider { provider: vendor.name.into(), message: msg, retryable: true }
}

/// Send `req` with the policy above. `gate_key` identifies the installation
/// or token for write spacing. Returns successful responses only; failures
/// are mapped with `vendor.error_from_parts`.
pub async fn send(req: RequestBuilder, method: &Method, gate_key: &str, policy: &RetryPolicy, vendor: &Vendor) -> Result<Response> {
    let idempotent = !is_mutating(method) || *method == Method::PUT || *method == Method::DELETE;
    let name = vendor.name;
    let mut attempt = 0u32;
    loop {
        if is_mutating(method) {
            write_gate(gate_key, policy.write_spacing).await;
        }
        let Some(r) = req.try_clone() else {
            // Streaming bodies cannot be replayed: single attempt.
            let resp = req.send().await.map_err(vendor.net_err)?;
            return check(resp, vendor).await;
        };
        let resp = match r.send().await {
            Ok(resp) => resp,
            Err(e) if idempotent && attempt < policy.max_retries && (e.is_connect() || e.is_timeout() || e.is_request()) => {
                let wait = policy.base_backoff * 2u32.pow(attempt);
                tracing::warn!(vendor = name, attempt, ?wait, error = %e, "request failed; retrying");
                tokio::time::sleep(wait).await;
                attempt += 1;
                continue;
            }
            Err(e) => return Err((vendor.net_err)(e)),
        };
        let status = resp.status().as_u16();
        if status == 403 || status == 429 {
            let wait = match header_wait(&resp, status) {
                Some(w) => w,
                None => {
                    let text = resp.text().await.unwrap_or_default();
                    if !(status == 429 || mentions_rate_limit(&text)) {
                        return Err((vendor.error_from_parts)(status, &text)); // a real permission error
                    }
                    policy.secondary_default
                }
            };
            if attempt >= policy.max_retries || wait > policy.max_wait {
                return Err(limited(vendor, format!("{name} rate limit (HTTP {status}); retry in {}s", wait.as_secs())));
            }
            tracing::warn!(vendor = name, status, attempt, wait_secs = wait.as_secs(), "rate limit; waiting");
            tokio::time::sleep(wait).await;
            attempt += 1;
            continue;
        }
        if idempotent && matches!(status, 500 | 502 | 503 | 504) && attempt < policy.max_retries {
            let wait = policy.base_backoff * 2u32.pow(attempt);
            tracing::warn!(vendor = name, status, attempt, ?wait, "server error; retrying");
            tokio::time::sleep(wait).await;
            attempt += 1;
            continue;
        }
        return check(resp, vendor).await;
    }
}

async fn check(resp: Response, vendor: &Vendor) -> Result<Response> {
    if resp.status().is_success() {
        Ok(resp)
    } else {
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        let err = (vendor.error_from_parts)(status, &text);
        // Exhausted retries on server errors stay retryable for the job queue.
        Err(if status >= 500 { limited(vendor, format!("{} {status}: {err}", vendor.name)) } else { err })
    }
}

/// Stable write-spacing key for a static token (never the token itself).
pub fn token_gate_key(base: &str, token: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{base}#token:{}", hex::encode(&Sha256::digest(token.as_bytes())[..6]))
}

/// Map a vendor error body's message: JSON `message` (GitHub, GitLab),
/// `error.message` (Bitbucket), `error` (GitLab OAuth), else the raw text.
pub(crate) fn error_message(text: &str) -> String {
    let v = serde_json::from_str::<serde_json::Value>(text).ok();
    let pick = |v: &serde_json::Value| -> Option<String> {
        match v.get("message") {
            Some(serde_json::Value::String(s)) => return Some(s.clone()),
            // GitLab validation errors: {"message": {"field": ["is invalid"]}}
            Some(m @ (serde_json::Value::Object(_) | serde_json::Value::Array(_))) => return Some(m.to_string()),
            _ => {}
        }
        if let Some(s) = v.pointer("/error/message").and_then(|m| m.as_str()) {
            return Some(s.to_string());
        }
        v.get("error").and_then(|m| m.as_str()).map(str::to_string)
    };
    v.as_ref().and_then(pick).unwrap_or_else(|| text.chars().take(300).collect())
}

/// Status → error kind, shared by the non-GitHub vendors.
pub(crate) fn map_status(vendor: &str, status: u16, text: &str) -> MantisError {
    let msg = error_message(text);
    match status {
        400 | 422 => MantisError::Invalid(format!("{vendor}: {msg}")),
        401 => MantisError::Unauthorized(format!("{vendor}: {msg}")),
        403 => MantisError::Forbidden(format!("{vendor}: {msg}")),
        404 => MantisError::NotFound(format!("{vendor}: {msg}")),
        409 => MantisError::Conflict(format!("{vendor}: {msg}")),
        s => MantisError::Integration(format!("{vendor} {s}: {msg}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_values_are_epoch_or_delta() {
        let now = 1_800_000_000;
        assert_eq!(reset_wait("1800000010", now), Some(Duration::from_secs(11)));
        assert_eq!(reset_wait("1799999990", now), Some(Duration::from_secs(1)), "past reset: retry now");
        assert_eq!(reset_wait("30", now), Some(Duration::from_secs(30)), "IETF delta seconds");
        assert_eq!(reset_wait("soon", now), None);
    }

    #[test]
    fn messages_from_each_vendor_shape() {
        assert_eq!(error_message(r#"{"message":"Not Found"}"#), "Not Found");
        assert_eq!(error_message(r#"{"type":"error","error":{"message":"Repository not found"}}"#), "Repository not found");
        assert_eq!(error_message(r#"{"error":"invalid_token"}"#), "invalid_token");
        assert!(error_message(r#"{"message":{"note":["is too long"]}}"#).contains("too long"));
        assert_eq!(error_message("plain"), "plain");
        assert!(matches!(map_status("gitlab", 400, "{}"), MantisError::Invalid(_)));
        assert!(matches!(map_status("bitbucket", 500, "{}"), MantisError::Integration(_)));
    }
}
