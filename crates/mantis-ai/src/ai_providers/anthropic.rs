//! Anthropic Messages API adapter (`POST /v1/messages`).
//!
//! * Auth: `x-api-key` header; `anthropic-version: 2026-10-21`.
//! * Strict JSON: `output_config.format = {"type":"json_schema","schema":...}`
//!   (structured outputs). The router still validates the result.
//! * Sampling parameters (`temperature`, `top_p`, `top_k`) are **not sent**:
//!   API version 2026-10-21 rejects them on every model.
//! * Streaming: SSE (`message_start`, `content_block_delta`/`text_delta`,
//!   `message_delta` with usage + stop_reason, `message_stop`, `error`).
//! * 429 / 5xx / 529 / `overloaded_error` are retryable.
//! * A `refusal` stop reason is surfaced as a non-retryable provider error so
//!   the router can fall back to the next target.

use crate::ai_providers::{
    http::{classify_status, classify_transport},
    schema::extract_json,
    sse::sse_stream,
    types::*,
};
use async_trait::async_trait;
use futures::stream::{BoxStream, StreamExt};
use mantis_core::Result;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub const ANTHROPIC_VERSION: &str = "2026-10-21";
pub const DEFAULT_ANTHROPIC_MODEL: &str = "claude-opus-5-5";
pub const DEFAULT_ANTHROPIC_BASE_URL: &str = "https://api.anthropic.com";
const ID: &str = "anthropic";

pub struct AnthropicProvider {
    api_key: String,
    base_url: String,
    default_model: String,
    client: reqwest::Client,
}

impl std::fmt::Debug for AnthropicProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnthropicProvider")
            .field("api_key", &"<redacted>")
            .field("base_url", &self.base_url)
            .field("default_model", &self.default_model)
            .finish()
    }
}

impl AnthropicProvider {
    pub fn new(api_key: impl Into<String>, base_url: Option<String>, timeout: Duration) -> Self {
        let client = reqwest::Client::builder().timeout(timeout).build().unwrap_or_default();
        Self::with_client(api_key, base_url, client)
    }
    pub fn with_client(api_key: impl Into<String>, base_url: Option<String>, client: reqwest::Client) -> Self {
        Self {
            api_key: api_key.into(),
            base_url: base_url.unwrap_or_else(|| DEFAULT_ANTHROPIC_BASE_URL.into()).trim_end_matches('/').to_string(),
            default_model: DEFAULT_ANTHROPIC_MODEL.into(),
            client,
        }
    }
    pub fn with_default_model(mut self, model: impl Into<String>) -> Self {
        self.default_model = model.into();
        self
    }

    fn model_for(&self, req: &CompletionRequest) -> String {
        if req.model.is_empty() { self.default_model.clone() } else { req.model.clone() }
    }

    /// Request body (public for tests / debugging; contains no secrets).
    pub fn build_body(&self, req: &CompletionRequest, stream: bool) -> Value {
        let messages: Vec<Value> = req
            .messages
            .iter()
            .map(|m| {
                json!({
                    "role": match m.role { MessageRole::User => "user", MessageRole::Assistant => "assistant" },
                    "content": m.content,
                })
            })
            .collect();
        let mut body = json!({
            "model": self.model_for(req),
            "max_tokens": if req.max_tokens == 0 { 4096 } else { req.max_tokens },
            "messages": messages,
        });
        if !req.system.is_empty() {
            body["system"] = json!(req.system);
        }
        if let Some(schema) = &req.json_schema {
            body["output_config"] = json!({"format": {"type": "json_schema", "schema": schema}});
        }
        if stream {
            body["stream"] = json!(true);
        }
        body
    }

    fn request(&self, body: &Value) -> reqwest::RequestBuilder {
        self.client
            .post(format!("{}/v1/messages", self.base_url))
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .header("content-type", "application/json")
            .json(body)
    }

    /// Parse a non-streaming Messages API response body.
    pub fn parse_response(body: &Value, want_json: bool, latency_ms: u64) -> Result<CompletionResponse> {
        let text: String = body["content"]
            .as_array()
            .map(|blocks| {
                blocks
                    .iter()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("")
            })
            .unwrap_or_default();
        let stop_reason = body["stop_reason"].as_str().map(str::to_string);
        if stop_reason.as_deref() == Some("refusal") {
            return Err(provider_error(ID, "model declined the request (stop_reason=refusal)", false));
        }
        let json = if want_json { extract_json(&text).ok() } else { None };
        Ok(CompletionResponse {
            text,
            json,
            input_tokens: body["usage"]["input_tokens"].as_u64().unwrap_or(0)
                + body["usage"]["cache_read_input_tokens"].as_u64().unwrap_or(0)
                + body["usage"]["cache_creation_input_tokens"].as_u64().unwrap_or(0),
            output_tokens: body["usage"]["output_tokens"].as_u64().unwrap_or(0),
            model: body["model"].as_str().unwrap_or_default().to_string(),
            provider: ID.into(),
            latency_ms,
            stop_reason,
        })
    }

    /// Map one SSE event to a stream chunk (None = ignore).
    pub fn parse_stream_event(event: Option<&str>, data: &str) -> Option<Result<StreamChunk>> {
        let v: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(_) => return None,
        };
        let ty = event.map(str::to_string).or_else(|| v["type"].as_str().map(str::to_string))?;
        match ty.as_str() {
            "message_start" => Some(Ok(StreamChunk {
                input_tokens: v["message"]["usage"]["input_tokens"].as_u64(),
                ..Default::default()
            })),
            "content_block_delta" if v["delta"]["type"] == "text_delta" => Some(Ok(StreamChunk {
                delta: v["delta"]["text"].as_str().unwrap_or_default().to_string(),
                ..Default::default()
            })),
            "message_delta" => {
                let stop = v["delta"]["stop_reason"].as_str().map(str::to_string);
                if stop.as_deref() == Some("refusal") {
                    return Some(Err(provider_error(ID, "model declined the request (stop_reason=refusal)", false)));
                }
                Some(Ok(StreamChunk { output_tokens: v["usage"]["output_tokens"].as_u64(), stop_reason: stop, ..Default::default() }))
            }
            "message_stop" => Some(Ok(StreamChunk { done: true, ..Default::default() })),
            "error" => {
                let et = v["error"]["type"].as_str().unwrap_or("error");
                let retryable = matches!(et, "overloaded_error" | "api_error" | "rate_limit_error");
                Some(Err(provider_error(ID, format!("stream error: {et}: {}", v["error"]["message"].as_str().unwrap_or("")), retryable)))
            }
            _ => None,
        }
    }
}

#[async_trait]
impl LlmProvider for AnthropicProvider {
    fn id(&self) -> &str {
        ID
    }

    async fn complete(&self, req: &CompletionRequest) -> Result<CompletionResponse> {
        let started = Instant::now();
        let body = self.build_body(req, false);
        let resp = self.request(&body).send().await.map_err(|e| classify_transport(ID, &e))?;
        let status = resp.status().as_u16();
        let text = resp.text().await.map_err(|e| classify_transport(ID, &e))?;
        if !(200..300).contains(&status) {
            return Err(classify_status(ID, status, &text));
        }
        let v: Value = serde_json::from_str(&text).map_err(|e| provider_error(ID, format!("invalid response body: {e}"), false))?;
        let mut out = Self::parse_response(&v, req.json_schema.is_some(), started.elapsed().as_millis() as u64)?;
        if out.model.is_empty() {
            out.model = self.model_for(req);
        }
        Ok(out)
    }

    async fn stream(&self, req: &CompletionRequest) -> Result<BoxStream<'static, Result<StreamChunk>>> {
        let body = self.build_body(req, true);
        let resp = self.request(&body).send().await.map_err(|e| classify_transport(ID, &e))?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let text = resp.text().await.unwrap_or_default();
            return Err(classify_status(ID, status, &text));
        }
        let events = sse_stream(resp.bytes_stream());
        Ok(events
            .filter_map(|ev| async move {
                match ev {
                    Ok(ev) => Self::parse_stream_event(ev.event.as_deref(), &ev.data),
                    Err(e) => Some(Err(provider_error(ID, e, true))),
                }
            })
            .boxed())
    }
}
