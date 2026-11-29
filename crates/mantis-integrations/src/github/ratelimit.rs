//! Rate-limit-aware sending for every GitHub request (the behaviour of
//! Octokit's throttling + retry plugins, without a Node dependency).
//!
//! * **Primary limit** — 403/429 with `x-ratelimit-remaining: 0`: wait until
//!   `x-ratelimit-reset` (epoch seconds), then retry.
//! * **Secondary limit** — 403/429 with `retry-after`: wait that long; 403/429
//!   whose message mentions a secondary/abuse rate limit but has no header:
//!   wait 60 s (GitHub: "wait at least one minute").
//! * **Server errors** — 500/502/503/504 and connection errors: exponential
//!   backoff, only for idempotent requests (a retried POST could post a review twice).
//! * **Write spacing** — mutating requests for the same installation/token are
//!   spaced at least `write_spacing` apart (GitHub: wait ≥ 1 s between
//!   POST/PATCH/PUT/DELETE requests).
//!
//! Waits longer than `max_wait`, or more than `max_retries` retries, give up
//! with a *retryable* error so the job queue retries later with its own backoff.

use super::{error_from_parts, net_err};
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

fn is_mutating(m: &Method) -> bool {
    !matches!(*m, Method::GET | Method::HEAD | Method::OPTIONS)
}

fn header<'a>(r: &'a Response, k: &str) -> Option<&'a str> {
    r.headers().get(k).and_then(|v| v.to_str().ok())
}

/// How long the headers ask us to wait, for 403/429 responses.
fn header_wait(r: &Response) -> Option<Duration> {
    if let Some(secs) = header(r, "retry-after").and_then(|v| v.trim().parse::<u64>().ok()) {
        return Some(Duration::from_secs(secs));
    }
    if header(r, "x-ratelimit-remaining") == Some("0") {
        let reset = header(r, "x-ratelimit-reset").and_then(|v| v.trim().parse::<i64>().ok())?;
        let now = chrono::Utc::now().timestamp();
        return Some(Duration::from_secs((reset - now).max(0) as u64 + 1));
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

fn limited(msg: String) -> MantisError {
    MantisError::Provider { provider: "github".into(), message: msg, retryable: true }
}

/// Send `req` with the policy above. `gate_key` identifies the installation
/// or token for write spacing. Returns successful responses only; failures
/// are mapped like [`super::error_from`].
pub async fn send(req: RequestBuilder, method: &Method, gate_key: &str, policy: &RetryPolicy) -> Result<Response> {
    let idempotent = !is_mutating(method) || *method == Method::PUT || *method == Method::DELETE;
    let mut attempt = 0u32;
    loop {
        if is_mutating(method) {
            write_gate(gate_key, policy.write_spacing).await;
        }
        let Some(r) = req.try_clone() else {
            // Streaming bodies cannot be replayed: single attempt.
            let resp = req.send().await.map_err(net_err)?;
            return check(resp).await;
        };
        let resp = match r.send().await {
            Ok(resp) => resp,
            Err(e) if idempotent && attempt < policy.max_retries && (e.is_connect() || e.is_timeout() || e.is_request()) => {
                let wait = policy.base_backoff * 2u32.pow(attempt);
                tracing::warn!(attempt, ?wait, error = %e, "github request failed; retrying");
                tokio::time::sleep(wait).await;
                attempt += 1;
                continue;
            }
            Err(e) => return Err(net_err(e)),
        };
        let status = resp.status().as_u16();
        if status == 403 || status == 429 {
            let wait = match header_wait(&resp) {
                Some(w) => w,
                None => {
                    let text = resp.text().await.unwrap_or_default();
                    if !(status == 429 || mentions_rate_limit(&text)) {
                        return Err(error_from_parts(status, &text)); // a real permission error
                    }
                    policy.secondary_default
                }
            };
            if attempt >= policy.max_retries || wait > policy.max_wait {
                return Err(limited(format!("github rate limit (HTTP {status}); retry in {}s", wait.as_secs())));
            }
            tracing::warn!(status, attempt, wait_secs = wait.as_secs(), "github rate limit; waiting");
            tokio::time::sleep(wait).await;
            attempt += 1;
            continue;
        }
        if idempotent && matches!(status, 500 | 502 | 503 | 504) && attempt < policy.max_retries {
            let wait = policy.base_backoff * 2u32.pow(attempt);
            tracing::warn!(status, attempt, ?wait, "github server error; retrying");
            tokio::time::sleep(wait).await;
            attempt += 1;
            continue;
        }
        return check(resp).await;
    }
}

async fn check(resp: Response) -> Result<Response> {
    if resp.status().is_success() {
        Ok(resp)
    } else {
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        let err = error_from_parts(status, &text);
        // Exhausted retries on server errors stay retryable for the job queue.
        Err(if status >= 500 { limited(format!("github {status}: {err}")) } else { err })
    }
}
