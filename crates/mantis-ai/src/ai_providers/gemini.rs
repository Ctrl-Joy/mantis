//! Google Gemini adapter (generativelanguage.googleapis.com `v1beta`).
//!
//! * `POST {base}/v1beta/models/{model}:generateContent`
//! * `POST {base}/v1beta/models/{model}:streamGenerateContent?alt=sse`
//! * Key in the `x-goog-api-key` header (never in the URL).
//! * Strict JSON via `generationConfig.responseMimeType = "application/json"`
//!   + `responseSchema` (our JSON Schema converted to Gemini's OpenAPI subset).
//! * `usageMetadata` → token counts; 429/5xx/`RESOURCE_EXHAUSTED`/`UNAVAILABLE` retryable.

use crate::ai_providers::{
    http::{classify_status, classify_transport},
    schema::extract_json,
    sse::sse_stream,
    types::*,
};
use async_trait::async_trait;
use futures::stream::{BoxStream, StreamExt};
use mantis_core::Result;
use serde_json::{json, Map, Value};
use std::time::{Duration, Instant};

/// (text, finish_reason, input_tokens, output_tokens, model_version)
pub type GeminiPiece = (String, Option<String>, Option<u64>, Option<u64>, Option<String>);

pub const DEFAULT_GEMINI_MODEL: &str = "gemini-3.8-flash";
pub const DEFAULT_GEMINI_BASE_URL: &str = "https://generativelanguage.googleapis.com";
const ID: &str = "gemini";

pub struct GeminiProvider {
    api_key: String,
    base_url: String,
    default_model: String,
    client: reqwest::Client,
}

impl std::fmt::Debug for GeminiProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeminiProvider")
            .field("api_key", &"<redacted>")
            .field("base_url", &self.base_url)
            .field("default_model", &self.default_model)
            .finish()
    }
}

impl GeminiProvider {
    pub fn new(api_key: impl Into<String>, base_url: Option<String>, timeout: Duration) -> Self {
        let client = reqwest::Client::builder().timeout(timeout).build().unwrap_or_default();
        Self::with_client(api_key, base_url, client)
    }
    pub fn with_client(api_key: impl Into<String>, base_url: Option<String>, client: reqwest::Client) -> Self {
        Self {
            api_key: api_key.into(),
            base_url: base_url.unwrap_or_else(|| DEFAULT_GEMINI_BASE_URL.into()).trim_end_matches('/').to_string(),
            default_model: DEFAULT_GEMINI_MODEL.into(),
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

    pub fn build_body(&self, req: &CompletionRequest) -> Value {
        let contents: Vec<Value> = req
            .messages
            .iter()
            .map(|m| {
                json!({
                    "role": match m.role { MessageRole::User => "user", MessageRole::Assistant => "model" },
                    "parts": [{"text": m.content}],
                })
            })
            .collect();
        let mut gen = json!({
            "maxOutputTokens": if req.max_tokens == 0 { 4096 } else { req.max_tokens },
            "temperature": req.temperature,
        });
        if let Some(schema) = &req.json_schema {
            gen["responseMimeType"] = json!("application/json");
            gen["responseSchema"] = to_gemini_schema(schema);
        }
        let mut body = json!({"contents": contents, "generationConfig": gen});
        if !req.system.is_empty() {
            body["systemInstruction"] = json!({"parts": [{"text": req.system}]});
        }
        body
    }

    fn request(&self, url: String, body: &Value) -> reqwest::RequestBuilder {
        self.client
            .post(url)
            .header("x-goog-api-key", &self.api_key)
            .header("content-type", "application/json")
            .json(body)
    }

    /// Parse one GenerateContentResponse (full or a streamed piece).
    pub fn parse_piece(v: &Value) -> Result<GeminiPiece> {
        if let Some(reason) = v["promptFeedback"]["blockReason"].as_str() {
            return Err(provider_error(ID, format!("prompt blocked: {reason}"), false));
        }
        let cand = &v["candidates"][0];
        let text: String = cand["content"]["parts"]
            .as_array()
            .map(|ps| {
                ps.iter()
                    .filter(|p| p["thought"].as_bool() != Some(true))
                    .filter_map(|p| p["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("")
            })
            .unwrap_or_default();
        let finish = cand["finishReason"].as_str().map(str::to_string);
        if matches!(finish.as_deref(), Some("SAFETY") | Some("PROHIBITED_CONTENT") | Some("BLOCKLIST")) {
            return Err(provider_error(ID, format!("generation blocked: {}", finish.unwrap_or_default()), false));
        }
        let usage = &v["usageMetadata"];
        let input = usage["promptTokenCount"].as_u64();
        let output = match (usage["candidatesTokenCount"].as_u64(), usage["thoughtsTokenCount"].as_u64()) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
        };
        let model = v["modelVersion"].as_str().map(str::to_string);
        Ok((text, finish, input, output, model))
    }
}

/// Convert our JSON Schema subset into Gemini's `responseSchema` (OpenAPI
/// subset): drops `additionalProperties`/`$schema`, turns `["T","null"]` and
/// `anyOf [T, null]` into `T` + `nullable`, `const` into a one-value enum,
/// and strips `null` from enums.
pub fn to_gemini_schema(schema: &Value) -> Value {
    let obj = match schema.as_object() {
        Some(o) => o,
        None => return schema.clone(),
    };
    if let Some(Value::Array(any)) = obj.get("anyOf") {
        let non_null: Vec<&Value> = any.iter().filter(|s| s["type"] != "null").collect();
        if non_null.len() == 1 && non_null.len() < any.len() {
            let mut inner = to_gemini_schema(non_null[0]);
            inner["nullable"] = json!(true);
            return inner;
        }
        let mut out = Map::new();
        out.insert("anyOf".into(), Value::Array(any.iter().map(to_gemini_schema).collect()));
        return Value::Object(out);
    }
    let mut out = Map::new();
    for (k, v) in obj {
        match k.as_str() {
            "additionalProperties" | "$schema" | "$id" | "title" => {}
            "type" => match v {
                Value::Array(ts) => {
                    let non_null: Vec<&Value> = ts.iter().filter(|t| *t != "null").collect();
                    if let Some(t) = non_null.first() {
                        out.insert("type".into(), (*t).clone());
                    }
                    if non_null.len() < ts.len() {
                        out.insert("nullable".into(), json!(true));
                    }
                }
                _ => {
                    out.insert("type".into(), v.clone());
                }
            },
            "const" => {
                out.insert("enum".into(), json!([v]));
            }
            "enum" => {
                let vals: Vec<Value> = v.as_array().map(|a| a.iter().filter(|x| !x.is_null()).cloned().collect()).unwrap_or_default();
                if v.as_array().is_some_and(|a| a.iter().any(Value::is_null)) {
                    out.insert("nullable".into(), json!(true));
                }
                out.insert("enum".into(), Value::Array(vals));
            }
            "properties" => {
                let props: Map<String, Value> = v
                    .as_object()
                    .map(|m| m.iter().map(|(pk, pv)| (pk.clone(), to_gemini_schema(pv))).collect())
                    .unwrap_or_default();
                // Keep the declared order so the model emits fields predictably.
                out.insert("propertyOrdering".into(), Value::Array(props.keys().map(|k| json!(k)).collect()));
                out.insert("properties".into(), Value::Object(props));
            }
            "items" => {
                out.insert("items".into(), to_gemini_schema(v));
            }
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    Value::Object(out)
}

#[async_trait]
impl LlmProvider for GeminiProvider {
    fn id(&self) -> &str {
        ID
    }

    async fn complete(&self, req: &CompletionRequest) -> Result<CompletionResponse> {
        let started = Instant::now();
        let model = self.model_for(req);
        let url = format!("{}/v1beta/models/{}:generateContent", self.base_url, model);
        let body = self.build_body(req);
        let resp = self.request(url, &body).send().await.map_err(|e| classify_transport(ID, &e))?;
        let status = resp.status().as_u16();
        let text = resp.text().await.map_err(|e| classify_transport(ID, &e))?;
        if !(200..300).contains(&status) {
            return Err(classify_status(ID, status, &text));
        }
        let v: Value = serde_json::from_str(&text).map_err(|e| provider_error(ID, format!("invalid response body: {e}"), false))?;
        let (out_text, finish, input, output, model_version) = Self::parse_piece(&v)?;
        let json = if req.json_schema.is_some() { extract_json(&out_text).ok() } else { None };
        Ok(CompletionResponse {
            text: out_text,
            json,
            input_tokens: input.unwrap_or(0),
            output_tokens: output.unwrap_or(0),
            model: model_version.unwrap_or(model),
            provider: ID.into(),
            latency_ms: started.elapsed().as_millis() as u64,
            stop_reason: finish,
        })
    }

    async fn stream(&self, req: &CompletionRequest) -> Result<BoxStream<'static, Result<StreamChunk>>> {
        let model = self.model_for(req);
        let url = format!("{}/v1beta/models/{}:streamGenerateContent?alt=sse", self.base_url, model);
        let body = self.build_body(req);
        let resp = self.request(url, &body).send().await.map_err(|e| classify_transport(ID, &e))?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let text = resp.text().await.unwrap_or_default();
            return Err(classify_status(ID, status, &text));
        }
        let events = sse_stream(resp.bytes_stream());
        let chunks = events.filter_map(|ev| async move {
            let ev = match ev {
                Ok(ev) => ev,
                Err(e) => return Some(Err(provider_error(ID, e, true))),
            };
            let v: Value = serde_json::from_str(&ev.data).ok()?;
            if v.get("error").is_some() {
                let status = v["error"]["status"].as_str().unwrap_or("");
                let retryable = matches!(status, "RESOURCE_EXHAUSTED" | "UNAVAILABLE" | "INTERNAL");
                return Some(Err(provider_error(ID, format!("stream error: {status}"), retryable)));
            }
            Some(Self::parse_piece(&v).map(|(text, finish, input, output, _)| StreamChunk {
                delta: text,
                input_tokens: input,
                output_tokens: output,
                done: finish.is_some(),
                stop_reason: finish,
            }))
        });
        Ok(chunks.boxed())
    }
}
