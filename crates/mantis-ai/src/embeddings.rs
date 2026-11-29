//! Text embeddings for semantic code retrieval (stored in pgvector).
//!
//! * [`HashingEmbedder`] — deterministic, local, free: signed feature hashing
//!   of code tokens (identifiers and their camelCase / snake_case parts) and
//!   character trigrams. It captures lexical/morphological similarity, not deep
//!   semantics, and is the default so retrieval works offline and in tests.
//! * [`GeminiEmbedder`] — Gemini `batchEmbedContents` with
//!   `outputDimensionality` set to the column width, re-normalised.
//!
//! Every embedder reports a `model_id`; vectors from different models are never
//! compared (each stored vector is tagged with the model that produced it).

use crate::ai_providers::http::{classify_status, classify_transport};
use crate::ai_providers::types::provider_error;
use async_trait::async_trait;
use mantis_core::Result;
use serde_json::{json, Value};
use std::time::Duration;

/// Width of `code_chunks.embedding` (`vector(384)`).
pub const EMBEDDING_DIMS: usize = 384;

/// What a text is embedded as: some providers use different task types for
/// the indexed side and the query side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbedKind {
    Document,
    Query,
}

#[cfg_attr(any(test, feature = "mocks"), mockall::automock)]
#[async_trait]
pub trait Embedder: Send + Sync {
    /// Stable identifier of the vector space (provider, model and width).
    fn model_id(&self) -> String;
    fn dims(&self) -> usize {
        EMBEDDING_DIMS
    }
    /// Largest number of texts per call.
    fn max_batch(&self) -> usize {
        64
    }
    /// Minimum cosine similarity for a vector hit to count as relevant.
    fn min_similarity(&self) -> f32;
    /// One L2-normalised vector of `dims()` floats per input text.
    async fn embed(&self, texts: &[String], kind: EmbedKind) -> Result<Vec<Vec<f32>>>;
}

pub fn l2_normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        v.iter_mut().for_each(|x| *x /= norm);
    }
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na * nb)
    }
}

// ───── hashing embedder ─────

/// Deterministic local embedder (see module docs).
#[derive(Debug, Clone, Default)]
pub struct HashingEmbedder;

/// FNV-1a, so vectors are identical across platforms and releases.
fn fnv1a(bytes: &[u8], seed: u64) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Identifier words plus their camelCase / snake_case parts, lowercased.
fn code_terms(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for word in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if word.is_empty() || word.len() > 64 || word.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let lower = word.to_lowercase();
        let mut parts: Vec<String> = Vec::new();
        for piece in word.split('_').filter(|p| !p.is_empty()) {
            let mut cur = String::new();
            let chars: Vec<char> = piece.chars().collect();
            for (i, &c) in chars.iter().enumerate() {
                let boundary =
                    i > 0 && c.is_uppercase() && (chars[i - 1].is_lowercase() || chars.get(i + 1).is_some_and(|n| n.is_lowercase()));
                if boundary && !cur.is_empty() {
                    parts.push(std::mem::take(&mut cur).to_lowercase());
                }
                cur.push(c);
            }
            if !cur.is_empty() {
                parts.push(cur.to_lowercase());
            }
        }
        if parts.len() > 1 {
            out.extend(parts.into_iter().filter(|p| p.len() > 1));
        }
        out.push(lower);
    }
    out
}

impl HashingEmbedder {
    fn add(v: &mut [f32], feature: &[u8], weight: f32) {
        let h = fnv1a(feature, 0);
        let idx = (h % v.len() as u64) as usize;
        let sign = if (h >> 63) == 0 { 1.0 } else { -1.0 };
        v[idx] += sign * weight;
    }

    pub fn embed_one(text: &str) -> Vec<f32> {
        let mut v = vec![0.0f32; EMBEDDING_DIMS];
        let mut counts: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
        for t in code_terms(text) {
            *counts.entry(t).or_default() += 1;
        }
        for (term, n) in &counts {
            // Sub-linear term frequency.
            let w = 1.0 + (*n as f32).ln();
            Self::add(&mut v, term.as_bytes(), w);
            // Character trigrams make related identifiers (`fetchUser` / `fetch_users`) overlap.
            let padded: Vec<char> = format!("#{term}#").chars().collect();
            for tri in padded.windows(3) {
                let s: String = tri.iter().collect();
                Self::add(&mut v, format!("3:{s}").as_bytes(), 0.35 * w);
            }
        }
        l2_normalize(&mut v);
        v
    }
}

#[async_trait]
impl Embedder for HashingEmbedder {
    fn model_id(&self) -> String {
        format!("hashing-v1-{EMBEDDING_DIMS}")
    }
    fn max_batch(&self) -> usize {
        512
    }
    fn min_similarity(&self) -> f32 {
        0.30
    }
    async fn embed(&self, texts: &[String], _kind: EmbedKind) -> Result<Vec<Vec<f32>>> {
        Ok(texts.iter().map(|t| Self::embed_one(t)).collect())
    }
}

// ───── Gemini embedder ─────

pub const DEFAULT_GEMINI_EMBEDDING_MODEL: &str = "gemini-embedding-001";
/// Gemini embeds at most 2048 tokens per text; stay comfortably below.
const GEMINI_MAX_CHARS: usize = 6000;

pub struct GeminiEmbedder {
    api_key: String,
    base_url: String,
    model: String,
    client: reqwest::Client,
}

impl std::fmt::Debug for GeminiEmbedder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeminiEmbedder")
            .field("api_key", &"<redacted>")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .finish()
    }
}

impl GeminiEmbedder {
    pub fn new(api_key: impl Into<String>, base_url: Option<String>, model: Option<String>, timeout: Duration) -> Self {
        Self {
            api_key: api_key.into(),
            base_url: base_url.unwrap_or_else(|| "https://generativelanguage.googleapis.com".into()).trim_end_matches('/').to_string(),
            model: model.unwrap_or_else(|| DEFAULT_GEMINI_EMBEDDING_MODEL.into()),
            client: reqwest::Client::builder().timeout(timeout).build().unwrap_or_default(),
        }
    }

    /// Request body (public for tests; contains no secrets).
    pub fn build_body(&self, texts: &[String], kind: EmbedKind) -> Value {
        let task = match kind {
            EmbedKind::Document => "RETRIEVAL_DOCUMENT",
            EmbedKind::Query => "CODE_RETRIEVAL_QUERY",
        };
        let requests: Vec<Value> = texts
            .iter()
            .map(|t| {
                let mut end = t.len().min(GEMINI_MAX_CHARS);
                while !t.is_char_boundary(end) {
                    end -= 1;
                }
                json!({
                    "model": format!("models/{}", self.model),
                    "content": {"parts": [{"text": &t[..end]}]},
                    "taskType": task,
                    "outputDimensionality": EMBEDDING_DIMS,
                })
            })
            .collect();
        json!({ "requests": requests })
    }

    pub fn parse_response(body: &Value, expected: usize) -> Result<Vec<Vec<f32>>> {
        let items =
            body["embeddings"].as_array().ok_or_else(|| provider_error("gemini", "embedding response has no `embeddings`", false))?;
        if items.len() != expected {
            return Err(provider_error("gemini", format!("expected {expected} embeddings, got {}", items.len()), false));
        }
        items
            .iter()
            .map(|e| {
                let mut v: Vec<f32> = e["values"]
                    .as_array()
                    .ok_or_else(|| provider_error("gemini", "embedding without `values`", false))?
                    .iter()
                    .map(|x| x.as_f64().unwrap_or(0.0) as f32)
                    .collect();
                if v.len() != EMBEDDING_DIMS {
                    return Err(provider_error("gemini", format!("embedding has {} dims, expected {EMBEDDING_DIMS}", v.len()), false));
                }
                // Truncated (Matryoshka) Gemini embeddings are not unit length.
                l2_normalize(&mut v);
                Ok(v)
            })
            .collect()
    }
}

#[async_trait]
impl Embedder for GeminiEmbedder {
    fn model_id(&self) -> String {
        format!("gemini:{}:{EMBEDDING_DIMS}", self.model)
    }
    fn max_batch(&self) -> usize {
        100
    }
    fn min_similarity(&self) -> f32 {
        0.55
    }
    async fn embed(&self, texts: &[String], kind: EmbedKind) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(vec![]);
        }
        let mut out = Vec::with_capacity(texts.len());
        for batch in texts.chunks(self.max_batch()) {
            let body = self.build_body(batch, kind);
            let resp = self
                .client
                .post(format!("{}/v1beta/models/{}:batchEmbedContents", self.base_url, self.model))
                .header("x-goog-api-key", &self.api_key)
                .json(&body)
                .send()
                .await
                .map_err(|e| classify_transport("gemini", &e))?;
            let status = resp.status().as_u16();
            let text = resp.text().await.map_err(|e| classify_transport("gemini", &e))?;
            if !(200..300).contains(&status) {
                return Err(classify_status("gemini", status, &text));
            }
            let v: Value =
                serde_json::from_str(&text).map_err(|e| provider_error("gemini", format!("invalid embedding body: {e}"), false))?;
            out.extend(Self::parse_response(&v, batch.len())?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_split_identifiers() {
        let t = code_terms("getUserById(user_id) HTTPServer");
        for want in ["get", "user", "by", "id", "getuserbyid", "user_id", "http", "server", "httpserver"] {
            assert!(t.iter().any(|x| x == want), "missing {want}: {t:?}");
        }
    }

    #[tokio::test]
    async fn hashing_is_deterministic_normalised_and_similarity_aware() {
        let e = HashingEmbedder;
        let v = e
            .embed(
                &[
                    "fn fetch_user_profile(id: u64) -> User".into(),
                    "async function fetchUserProfile(id)".into(),
                    "render the chart legend".into(),
                ],
                EmbedKind::Document,
            )
            .await
            .unwrap();
        assert_eq!(v[0].len(), EMBEDDING_DIMS);
        assert!((v[0].iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-4);
        assert_eq!(v[0], HashingEmbedder::embed_one("fn fetch_user_profile(id: u64) -> User"));
        let related = cosine(&v[0], &v[1]);
        let unrelated = cosine(&v[0], &v[2]);
        assert!(related > e.min_similarity(), "related {related}");
        assert!(unrelated < e.min_similarity(), "unrelated {unrelated}");
    }

    #[test]
    fn gemini_body_and_parse() {
        let g = GeminiEmbedder::new("k", None, None, Duration::from_secs(5));
        let b = g.build_body(&["a".into()], EmbedKind::Query);
        assert_eq!(b["requests"][0]["taskType"], "CODE_RETRIEVAL_QUERY");
        assert_eq!(b["requests"][0]["outputDimensionality"], EMBEDDING_DIMS);
        assert_eq!(b["requests"][0]["model"], "models/gemini-embedding-001");
        let vals: Vec<f32> = (0..EMBEDDING_DIMS).map(|i| i as f32).collect();
        let parsed = GeminiEmbedder::parse_response(&json!({"embeddings": [{"values": vals}]}), 1).unwrap();
        assert!((parsed[0].iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-4);
        assert!(GeminiEmbedder::parse_response(&json!({"embeddings": []}), 1).is_err());
    }
}
