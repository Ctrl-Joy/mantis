//! Provider-neutral request/response types and the [`LlmProvider`] trait.

use async_trait::async_trait;
use futures::stream::BoxStream;
use mantis_core::{MantisError, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: MessageRole,
    pub content: String,
}

impl Message {
    pub fn user(content: impl Into<String>) -> Self {
        Self { role: MessageRole::User, content: content.into() }
    }
    pub fn assistant(content: impl Into<String>) -> Self {
        Self { role: MessageRole::Assistant, content: content.into() }
    }
}

/// A provider-neutral completion request.
///
/// `model`, `max_tokens == 0` and `temperature` are filled from the role
/// target by the router; callers normally only set `system`, `messages`,
/// `json_schema`, `task` and `metadata`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompletionRequest {
    pub model: String,
    pub system: String,
    pub messages: Vec<Message>,
    /// 0 = use the role target's default.
    pub max_tokens: u32,
    pub temperature: f32,
    /// When set, the provider is asked for strict JSON matching this schema
    /// and the router validates the result.
    pub json_schema: Option<serde_json::Value>,
    /// Logical task, e.g. `"logic.judge"`. Drives the mock provider and telemetry.
    pub task: String,
    /// Structured inputs (e.g. `candidates`) used by the mock provider and logs.
    pub metadata: serde_json::Value,
}

impl CompletionRequest {
    pub fn new(task: impl Into<String>, system: impl Into<String>, user: impl Into<String>) -> Self {
        Self {
            model: String::new(),
            system: system.into(),
            messages: vec![Message::user(user)],
            max_tokens: 0,
            temperature: 0.0,
            json_schema: None,
            task: task.into(),
            metadata: serde_json::Value::Null,
        }
    }
    pub fn with_schema(mut self, schema: serde_json::Value) -> Self {
        self.json_schema = Some(schema);
        self
    }
    pub fn with_metadata(mut self, metadata: serde_json::Value) -> Self {
        self.metadata = metadata;
        self
    }
    pub fn with_max_tokens(mut self, max_tokens: u32) -> Self {
        self.max_tokens = max_tokens;
        self
    }
    /// Deterministic estimate of the prompt size in tokens (chars / 4).
    pub fn estimated_input_tokens(&self) -> u64 {
        let mut n = estimate_tokens(&self.system);
        for m in &self.messages {
            n += estimate_tokens(&m.content);
        }
        n
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompletionResponse {
    pub text: String,
    /// Parsed (and, through the router, schema-validated) JSON output.
    pub json: Option<serde_json::Value>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub model: String,
    pub provider: String,
    pub latency_ms: u64,
    pub stop_reason: Option<String>,
}

impl CompletionResponse {
    /// `provider:model`, the label stored on findings.
    pub fn provider_label(&self) -> String {
        format!("{}:{}", self.provider, self.model)
    }
}

/// One incremental piece of a streamed completion.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StreamChunk {
    pub delta: String,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub stop_reason: Option<String>,
    pub done: bool,
}

/// A model vendor adapter. `MockLlmProvider` (mockall) is generated for tests
/// (and for other crates with the `mocks` feature).
#[cfg_attr(any(test, feature = "mocks"), mockall::automock)]
#[async_trait]
pub trait LlmProvider: Send + Sync {
    /// "mock", "anthropic", "gemini", or a custom id.
    fn id(&self) -> &str;
    async fn complete(&self, req: &CompletionRequest) -> Result<CompletionResponse>;
    async fn stream(&self, req: &CompletionRequest) -> Result<BoxStream<'static, Result<StreamChunk>>>;
}

/// Deterministic token estimate used by the mock and budgets: chars / 4, rounded up.
pub fn estimate_tokens(s: &str) -> u64 {
    (s.chars().count() as u64).div_ceil(4)
}

pub fn provider_error(provider: &str, message: impl Into<String>, retryable: bool) -> MantisError {
    MantisError::Provider { provider: provider.to_string(), message: message.into(), retryable }
}

/// Collect a stream into a single response (helper for callers and tests).
pub async fn collect_stream(
    mut s: BoxStream<'static, Result<StreamChunk>>,
    provider: &str,
    model: &str,
) -> Result<CompletionResponse> {
    use futures::StreamExt;
    let started = std::time::Instant::now();
    let mut resp = CompletionResponse {
        text: String::new(),
        json: None,
        input_tokens: 0,
        output_tokens: 0,
        model: model.to_string(),
        provider: provider.to_string(),
        latency_ms: 0,
        stop_reason: None,
    };
    while let Some(chunk) = s.next().await {
        let c = chunk?;
        resp.text.push_str(&c.delta);
        if let Some(i) = c.input_tokens {
            resp.input_tokens = i;
        }
        if let Some(o) = c.output_tokens {
            resp.output_tokens = o;
        }
        if c.stop_reason.is_some() {
            resp.stop_reason = c.stop_reason;
        }
    }
    resp.latency_ms = started.elapsed().as_millis() as u64;
    Ok(resp)
}
