//! Rate-limit handling against a scripted mock GitHub: primary / secondary
//! limits, permission errors, server-error retries (idempotent only), retry
//! exhaustion and write spacing. No real GitHub calls.

use axum::{
    extract::State,
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    Router,
};
use mantis_integrations::{GitHubProvider, RepoRef, RetryPolicy, ScmProvider};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One scripted reply: status, headers, body.
type Reply = (u16, Vec<(&'static str, String)>, String);

#[derive(Clone, Default)]
struct Script {
    replies: Arc<Mutex<Vec<Reply>>>,
    calls: Arc<Mutex<Vec<(String, Instant)>>>,
}

async fn handler(State(s): State<Script>, method: Method, uri: Uri, _h: HeaderMap) -> Response {
    s.calls.lock().unwrap().push((format!("{method} {}", uri.path()), Instant::now()));
    let next = {
        let mut r = s.replies.lock().unwrap();
        if r.is_empty() {
            (200, vec![], json!({"data": {"ok": true}}).to_string())
        } else {
            r.remove(0)
        }
    };
    let mut resp = (StatusCode::from_u16(next.0).unwrap(), next.2).into_response();
    for (k, v) in next.1 {
        resp.headers_mut().insert(k, HeaderValue::from_str(&v).unwrap());
    }
    resp
}

async fn start(replies: Vec<Reply>) -> (String, Script) {
    let s = Script { replies: Arc::new(Mutex::new(replies)), ..Default::default() };
    let app = Router::new().fallback(handler).with_state(s.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (format!("http://{addr}"), s)
}

fn fast() -> RetryPolicy {
    RetryPolicy {
        max_retries: 3,
        max_wait: Duration::from_secs(5),
        base_backoff: Duration::from_millis(5),
        write_spacing: Duration::ZERO,
        secondary_default: Duration::from_millis(20),
    }
}

fn gh(base: &str, policy: RetryPolicy) -> GitHubProvider {
    GitHubProvider::with_token(base, format!("tok-{}", uuid::Uuid::new_v4())).unwrap().with_retry_policy(policy)
}

#[tokio::test]
async fn waits_out_secondary_and_primary_limits_then_succeeds() {
    let reset_now = chrono::Utc::now().timestamp().to_string();
    let (base, s) = start(vec![
        (
            403,
            vec![],
            json!({"message": "You have exceeded a secondary rate limit. Please wait a few minutes before you try again."}).to_string(),
        ),
        (429, vec![("retry-after", "0".into())], "{}".into()),
        (
            403,
            vec![("x-ratelimit-remaining", "0".into()), ("x-ratelimit-reset", reset_now)],
            json!({"message": "API rate limit exceeded"}).to_string(),
        ),
    ])
    .await;
    let data = gh(&base, fast()).graphql("query { viewer { login } }", json!({})).await.unwrap();
    assert_eq!(data["ok"], true);
    assert_eq!(s.calls.lock().unwrap().len(), 4, "three limited attempts, then success");
}

#[tokio::test]
async fn permission_errors_are_not_retried() {
    let (base, s) = start(vec![(403, vec![], json!({"message": "Resource not accessible by integration"}).to_string())]).await;
    let err = gh(&base, fast()).graphql("query { x }", json!({})).await.unwrap_err();
    assert!(matches!(err, mantis_core::MantisError::Forbidden(_)), "{err:?}");
    assert_eq!(s.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn server_errors_retry_only_idempotent_requests() {
    // GET (diff): 502, 503, then success.
    let (base, s) =
        start(vec![(502, vec![], "bad gateway".into()), (503, vec![], "unavailable".into()), (200, vec![], "diff --git a/x b/x\n".into())])
            .await;
    let diff = gh(&base, fast()).get_pr_diff(&RepoRef::new("acme", "app"), 7).await.unwrap();
    assert!(diff.starts_with("diff --git"));
    assert_eq!(s.calls.lock().unwrap().len(), 3);

    // POST (could duplicate a review): a 502 is not retried, and the error stays retryable for the job queue.
    let (base, s) = start(vec![(502, vec![], "bad gateway".into())]).await;
    let err = gh(&base, fast()).graphql("mutation { x }", json!({})).await.unwrap_err();
    assert!(err.is_retryable(), "{err:?}");
    assert_eq!(s.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn gives_up_after_max_retries_or_too_long_a_wait() {
    let limited = || (429, vec![("retry-after", "0".to_string())], "{}".to_string());
    let (base, s) = start(vec![limited(), limited(), limited(), limited(), limited()]).await;
    let err = gh(&base, fast()).graphql("query { x }", json!({})).await.unwrap_err();
    assert!(err.is_retryable() && err.to_string().contains("rate limit"), "{err}");
    assert_eq!(s.calls.lock().unwrap().len(), 4, "1 attempt + 3 retries");

    // A reset an hour away is not waited out in-process.
    let later = (chrono::Utc::now().timestamp() + 3600).to_string();
    let (base, s) = start(vec![(403, vec![("x-ratelimit-remaining", "0".into()), ("x-ratelimit-reset", later)], "{}".into())]).await;
    let started = Instant::now();
    let err = gh(&base, fast()).graphql("query { x }", json!({})).await.unwrap_err();
    assert!(err.is_retryable() && err.to_string().contains("retry in"), "{err}");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(s.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn mutating_requests_are_spaced_per_token() {
    let (base, s) = start(vec![]).await;
    let client = gh(&base, RetryPolicy { write_spacing: Duration::from_millis(150), ..fast() });
    for _ in 0..3 {
        client.graphql("mutation { x }", json!({})).await.unwrap();
    }
    let calls = s.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 3);
    for w in calls.windows(2) {
        assert!(w[1].1.duration_since(w[0].1) >= Duration::from_millis(140), "writes must be spaced");
    }
    // Reads are not spaced.
    let started = Instant::now();
    for _ in 0..3 {
        client.get_pr_diff(&RepoRef::new("acme", "app"), 7).await.unwrap();
    }
    assert!(started.elapsed() < Duration::from_millis(300));
}
