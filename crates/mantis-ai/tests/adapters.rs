//! Adapter tests against a local axum server (no network, no real keys).

use axum::{
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::post,
    Router,
};
use futures::StreamExt;
use mantis_ai::*;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Captured {
    inner: Arc<Mutex<Vec<(String, HeaderMap, Value)>>>,
}

#[derive(Clone)]
struct AppState {
    captured: Captured,
    status: u16,
    content_type: &'static str,
    body: String,
}

async fn handler(State(st): State<AppState>, req: Request) -> Response {
    let uri = req.uri().to_string();
    let headers = req.headers().clone();
    let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
    let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    st.captured.inner.lock().unwrap().push((uri, headers, v));
    Response::builder()
        .status(StatusCode::from_u16(st.status).unwrap())
        .header("content-type", st.content_type)
        .body(Body::from(st.body.clone()))
        .unwrap()
}

async fn serve(path: &str, status: u16, content_type: &'static str, body: String) -> (String, Captured) {
    let captured = Captured::default();
    let st = AppState { captured: captured.clone(), status, content_type, body };
    let app = Router::new().route(path, post(handler)).with_state(st);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), captured)
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn judge_req() -> CompletionRequest {
    let mut r = CompletionRequest::new("logic.judge", "You are a reviewer.", "Judge these.").with_schema(schemas::judge_schema());
    r.model = "claude-opus-5-5".into();
    r.max_tokens = 1000;
    r.temperature = 0.3;
    r
}

#[tokio::test]
async fn anthropic_complete_request_and_response_shape() {
    let body = json!({
        "id": "msg_1", "type": "message", "role": "assistant", "model": "claude-opus-5-5",
        "content": [{"type": "text", "text": "{\"verdicts\": []}"}],
        "stop_reason": "end_turn",
        "usage": {"input_tokens": 120, "output_tokens": 9}
    })
    .to_string();
    let (base, cap) = serve("/v1/messages", 200, "application/json", body).await;
    let p = AnthropicProvider::with_client("sk-test-secret", Some(base), client());
    assert!(!format!("{p:?}").contains("sk-test-secret"));
    let r = p.complete(&judge_req()).await.unwrap();
    assert_eq!(r.text, "{\"verdicts\": []}");
    assert_eq!(r.json, Some(json!({"verdicts": []})));
    assert_eq!((r.input_tokens, r.output_tokens), (120, 9));
    assert_eq!(r.stop_reason.as_deref(), Some("end_turn"));
    assert_eq!(r.provider, "anthropic");

    let caps = cap.inner.lock().unwrap();
    let (uri, headers, sent) = &caps[0];
    assert_eq!(uri, "/v1/messages");
    assert_eq!(headers["x-api-key"], "sk-test-secret");
    assert_eq!(headers["anthropic-version"], ANTHROPIC_VERSION);
    assert_eq!(sent["model"], "claude-opus-5-5");
    assert_eq!(sent["max_tokens"], 1000);
    assert_eq!(sent["system"], "You are a reviewer.");
    assert_eq!(sent["messages"][0], json!({"role": "user", "content": "Judge these."}));
    assert_eq!(sent["output_config"]["format"]["type"], "json_schema");
    assert_eq!(sent["output_config"]["format"]["schema"], schemas::judge_schema());
    assert!(sent.get("temperature").is_none(), "sampling params are rejected by API version 2026-10-21");
    assert!(sent.get("stream").is_none());
}

#[tokio::test]
async fn anthropic_error_classification() {
    let (base, _) = serve(
        "/v1/messages",
        529,
        "application/json",
        json!({"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}).to_string(),
    )
    .await;
    let e = AnthropicProvider::with_client("k", Some(base), client()).complete(&judge_req()).await.unwrap_err();
    assert!(e.is_retryable(), "{e}");

    let (base, _) = serve("/v1/messages", 429, "application/json", "{}".into()).await;
    assert!(AnthropicProvider::with_client("k", Some(base), client()).complete(&judge_req()).await.unwrap_err().is_retryable());

    let (base, _) = serve(
        "/v1/messages",
        400,
        "application/json",
        json!({"type":"error","error":{"type":"invalid_request_error","message":"bad"}}).to_string(),
    )
    .await;
    assert!(!AnthropicProvider::with_client("k", Some(base), client()).complete(&judge_req()).await.unwrap_err().is_retryable());

    let refusal = json!({"model":"m","content":[],"stop_reason":"refusal","usage":{"input_tokens":1,"output_tokens":0}}).to_string();
    let (base, _) = serve("/v1/messages", 200, "application/json", refusal).await;
    let e = AnthropicProvider::with_client("k", Some(base), client()).complete(&judge_req()).await.unwrap_err();
    assert!(!e.is_retryable() && e.to_string().contains("refusal"));
}

#[tokio::test]
async fn anthropic_streaming_parse() {
    let sse = [
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"usage\":{\"input_tokens\":42,\"output_tokens\":1}}}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: ping\ndata: {\"type\":\"ping\"}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hel\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"lo\"}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":12}}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    ]
    .concat();
    let (base, cap) = serve("/v1/messages", 200, "text/event-stream", sse).await;
    let p = AnthropicProvider::with_client("k", Some(base), client());
    let s = p.stream(&judge_req()).await.unwrap();
    let r = collect_stream(s, "anthropic", "claude-opus-5-5").await.unwrap();
    assert_eq!(r.text, "Hello");
    assert_eq!((r.input_tokens, r.output_tokens), (42, 12));
    assert_eq!(r.stop_reason.as_deref(), Some("end_turn"));
    assert_eq!(cap.inner.lock().unwrap()[0].2["stream"], true);

    // mid-stream overloaded error surfaces as a retryable error item
    let sse =
        "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n".to_string();
    let (base, _) = serve("/v1/messages", 200, "text/event-stream", sse).await;
    let mut s = AnthropicProvider::with_client("k", Some(base), client()).stream(&judge_req()).await.unwrap();
    let first = s.next().await.unwrap();
    assert!(first.unwrap_err().is_retryable());
}

fn gemini_req() -> CompletionRequest {
    let mut r = CompletionRequest::new("review.summary", "Summarize.", "diff here").with_schema(schemas::summary_schema());
    r.messages.push(Message::assistant("prev"));
    r.messages.push(Message::user("again"));
    r.model = "gemini-2.5-pro".into();
    r.max_tokens = 500;
    r.temperature = 0.2;
    r
}

#[tokio::test]
async fn gemini_complete_request_and_response_shape() {
    let body = json!({
        "candidates": [{"content": {"role": "model", "parts": [{"text": "{\"summary\":\"ok\",\"file_summaries\":[]}"}]}, "finishReason": "STOP"}],
        "usageMetadata": {"promptTokenCount": 77, "candidatesTokenCount": 11, "totalTokenCount": 88},
        "modelVersion": "gemini-2.5-pro"
    })
    .to_string();
    let (base, cap) = serve("/v1beta/models/{model_action}", 200, "application/json", body).await;
    let p = GeminiProvider::with_client("AIza-secret", Some(base), client());
    assert!(!format!("{p:?}").contains("AIza-secret"));
    let r = p.complete(&gemini_req()).await.unwrap();
    assert_eq!(r.json.unwrap()["summary"], "ok");
    assert_eq!((r.input_tokens, r.output_tokens), (77, 11));
    assert_eq!(r.stop_reason.as_deref(), Some("STOP"));
    assert_eq!(r.model, "gemini-2.5-pro");

    let caps = cap.inner.lock().unwrap();
    let (uri, headers, sent) = &caps[0];
    assert_eq!(uri, "/v1beta/models/gemini-2.5-pro:generateContent");
    assert!(!uri.contains("key="), "key must not be in the URL");
    assert_eq!(headers["x-goog-api-key"], "AIza-secret");
    assert_eq!(sent["systemInstruction"]["parts"][0]["text"], "Summarize.");
    assert_eq!(sent["contents"][1]["role"], "model");
    assert_eq!(sent["contents"][2]["parts"][0]["text"], "again");
    let gc = &sent["generationConfig"];
    assert_eq!(gc["maxOutputTokens"], 500);
    assert_eq!(gc["responseMimeType"], "application/json");
    let rs = &gc["responseSchema"];
    assert!(rs.get("additionalProperties").is_none());
    assert_eq!(rs["properties"]["file_summaries"]["items"]["required"], json!(["path", "summary"]));
}

#[tokio::test]
async fn gemini_errors_and_blocking() {
    let (base, _) = serve(
        "/v1beta/models/{m}",
        503,
        "application/json",
        json!({"error":{"code":503,"status":"UNAVAILABLE","message":"overloaded"}}).to_string(),
    )
    .await;
    assert!(GeminiProvider::with_client("k", Some(base), client()).complete(&gemini_req()).await.unwrap_err().is_retryable());
    let (base, _) =
        serve("/v1beta/models/{m}", 403, "application/json", json!({"error":{"code":403,"status":"PERMISSION_DENIED"}}).to_string()).await;
    assert!(!GeminiProvider::with_client("k", Some(base), client()).complete(&gemini_req()).await.unwrap_err().is_retryable());
    let (base, _) =
        serve("/v1beta/models/{m}", 200, "application/json", json!({"promptFeedback":{"blockReason":"SAFETY"}}).to_string()).await;
    assert!(GeminiProvider::with_client("k", Some(base), client()).complete(&gemini_req()).await.is_err());
}

#[tokio::test]
async fn gemini_streaming_parse() {
    let sse = [
        "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"{\\\"summary\\\":\"}]}}],\"usageMetadata\":{\"promptTokenCount\":30}}\r\n\r\n",
        "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"\\\"hi\\\",\\\"file_summaries\\\":[]}\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":30,\"candidatesTokenCount\":8}}\r\n\r\n",
    ]
    .concat();
    let (base, cap) = serve("/v1beta/models/{m}", 200, "text/event-stream", sse).await;
    let p = GeminiProvider::with_client("k", Some(base), client());
    let s = p.stream(&gemini_req()).await.unwrap();
    let r = collect_stream(s, "gemini", "gemini-2.5-pro").await.unwrap();
    assert_eq!(r.text, "{\"summary\":\"hi\",\"file_summaries\":[]}");
    assert_eq!((r.input_tokens, r.output_tokens), (30, 8));
    assert_eq!(r.stop_reason.as_deref(), Some("STOP"));
    assert_eq!(cap.inner.lock().unwrap()[0].0, "/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse");
}

#[tokio::test]
async fn router_with_real_adapter_falls_back_from_http_errors() {
    // anthropic answers 529 every time → router retries then falls back to gemini.
    let (abase, acap) = serve(
        "/v1/messages",
        529,
        "application/json",
        json!({"type":"error","error":{"type":"overloaded_error","message":"x"}}).to_string(),
    )
    .await;
    let gbody = json!({"candidates":[{"content":{"parts":[{"text":"{\"summary\":\"from gemini\",\"file_summaries\":[]}"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":5,"candidatesTokenCount":5}}).to_string();
    let (gbase, _) = serve("/v1beta/models/{m}", 200, "application/json", gbody).await;
    let router = ProviderRouter::builder()
        .provider(
            "anthropic",
            Arc::new(AnthropicProvider::with_client("k", Some(abase), client())),
            "claude-opus-5-5",
            ProviderLimits::default(),
        )
        .provider("gemini", Arc::new(GeminiProvider::with_client("k", Some(gbase), client())), "gemini-2.5-pro", ProviderLimits::default())
        .role("summary", vec![RoleTarget::new("anthropic", "claude-opus-5-5"), RoleTarget::new("gemini", "gemini-2.5-pro")])
        .defaults(RoutingDefaults { max_retries: 1, backoff_base_ms: 1, backoff_max_ms: 2, ..Default::default() })
        .build();
    let r = router
        .client("summary")
        .complete(CompletionRequest::new("review.summary", "s", "u").with_schema(schemas::summary_schema()))
        .await
        .unwrap();
    assert_eq!(r.provider, "gemini");
    assert_eq!(r.json.unwrap()["summary"], "from gemini");
    assert_eq!(acap.inner.lock().unwrap().len(), 2);
}
