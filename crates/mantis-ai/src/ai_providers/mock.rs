//! Deterministic, honest mock provider.
//!
//! It never invents findings. Behaviour is keyed on `req.task`:
//! * `*.judge` → every candidate in `metadata.candidates` confirmed with its
//!   given confidence and rationale "mock provider: no model judgment applied".
//! * `*.investigate` → no additional findings.
//! * `*.generate_test` → no generated test.
//! * `review.summary` → a template built from `metadata` (counts, files, top findings).
//! * `knowledge.*` → empty enrichment.
//! * anything else → `{}`.
//!
//! If a request carries a `json_schema` that the templated output does not
//! satisfy, the minimal valid instance of the schema is returned instead, so
//! responses always validate. Token counts are `chars / 4`.

use crate::ai_providers::{
    schema::{minimal_instance, validate},
    types::*,
};
use async_trait::async_trait;
use futures::stream::{BoxStream, StreamExt};
use mantis_core::Result;
use serde_json::{json, Value};

pub const MOCK_RATIONALE: &str = "mock provider: no model judgment applied";

#[derive(Debug, Default, Clone)]
pub struct MockProvider;

impl MockProvider {
    pub fn new() -> Self {
        Self
    }

    /// The structured output for a request (before schema enforcement).
    pub fn respond(req: &CompletionRequest) -> Value {
        let task = req.task.as_str();
        if task.ends_with(".judge") {
            let verdicts: Vec<Value> = req.metadata["candidates"]
                .as_array()
                .map(|cs| {
                    cs.iter()
                        .enumerate()
                        .map(|(i, c)| {
                            let id = c["id"].as_str().map(str::to_string).unwrap_or_else(|| i.to_string());
                            json!({
                                "id": id,
                                "verdict": "confirm",
                                "severity": null,
                                "confidence": c["confidence"].as_f64().unwrap_or(0.5),
                                "rationale": MOCK_RATIONALE,
                                "suggested_fix": null,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            json!({"verdicts": verdicts})
        } else if task.ends_with(".investigate") {
            json!({"findings": []})
        } else if task.ends_with(".generate_test") {
            json!({"files": [], "command": null, "rationale": "mock provider: no test generated"})
        } else if task == "review.summary" {
            summary_template(&req.metadata)
        } else if task.starts_with("knowledge.") {
            json!({"notes": []})
        } else {
            json!({})
        }
    }
}

fn summary_template(meta: &Value) -> Value {
    let counts = &meta["counts_by_severity"];
    let order = ["critical", "high", "medium", "low", "info"];
    let mut parts = Vec::new();
    let mut total = 0u64;
    for s in order {
        let n = counts[s].as_u64().unwrap_or(0);
        total += n;
        if n > 0 {
            parts.push(format!("{n} {s}"));
        }
    }
    let files = meta["files"].as_array().cloned().unwrap_or_default();
    let (adds, dels) = files.iter().fold((0u64, 0u64), |(a, d), f| {
        (a + f["additions"].as_u64().unwrap_or(0), d + f["deletions"].as_u64().unwrap_or(0))
    });
    let mut summary = format!(
        "This change touches {} file(s) (+{adds}/-{dels} lines). ",
        files.len()
    );
    if total == 0 {
        summary.push_str("The review produced no findings that passed validation.");
    } else {
        summary.push_str(&format!("The review reported {total} finding(s): {}.", parts.join(", ")));
    }
    if let Some(top) = meta["top_findings"].as_array().filter(|t| !t.is_empty()) {
        summary.push_str("\n\nTop findings:");
        for t in top.iter().take(5) {
            summary.push_str(&format!(
                "\n- [{}] {} ({}:{})",
                t["severity"].as_str().unwrap_or("?"),
                t["title"].as_str().unwrap_or(""),
                t["path"].as_str().unwrap_or(""),
                t["line"].as_u64().unwrap_or(0)
            ));
        }
    }
    summary.push_str("\n\n_Summary templated by the deterministic mock provider — no model analysis was applied._");
    let file_summaries: Vec<Value> = files
        .iter()
        .map(|f| {
            json!({
                "path": f["path"].as_str().unwrap_or(""),
                "summary": format!(
                    "{}: +{}/-{} lines; {} finding(s).",
                    f["change"].as_str().unwrap_or("modified"),
                    f["additions"].as_u64().unwrap_or(0),
                    f["deletions"].as_u64().unwrap_or(0),
                    f["findings"].as_u64().unwrap_or(0)
                ),
            })
        })
        .collect();
    json!({"summary": summary, "file_summaries": file_summaries})
}

fn enforce_schema(req: &CompletionRequest, v: Value) -> Value {
    match &req.json_schema {
        Some(schema) if validate(schema, &v).is_err() => minimal_instance(schema),
        _ => v,
    }
}

#[async_trait]
impl LlmProvider for MockProvider {
    fn id(&self) -> &str {
        "mock"
    }

    async fn complete(&self, req: &CompletionRequest) -> Result<CompletionResponse> {
        let v = enforce_schema(req, Self::respond(req));
        let text = v.to_string();
        Ok(CompletionResponse {
            output_tokens: estimate_tokens(&text),
            input_tokens: req.estimated_input_tokens(),
            json: Some(v),
            text,
            model: "deterministic".into(),
            provider: "mock".into(),
            latency_ms: 0,
            stop_reason: Some("end_turn".into()),
        })
    }

    async fn stream(&self, req: &CompletionRequest) -> Result<BoxStream<'static, Result<StreamChunk>>> {
        let r = self.complete(req).await?;
        let chunks = vec![
            Ok(StreamChunk { input_tokens: Some(r.input_tokens), ..Default::default() }),
            Ok(StreamChunk { delta: r.text.clone(), ..Default::default() }),
            Ok(StreamChunk { output_tokens: Some(r.output_tokens), stop_reason: r.stop_reason.clone(), done: true, ..Default::default() }),
        ];
        Ok(futures::stream::iter(chunks).boxed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_providers::schemas;

    #[tokio::test]
    async fn judge_confirms_all_candidates_with_given_confidence() {
        let req = CompletionRequest::new("security.judge", "sys", "user")
            .with_schema(schemas::judge_schema())
            .with_metadata(json!({"candidates": [{"id": "c0", "confidence": 0.9}, {"id": "c1", "confidence": 0.4}]}));
        let r = MockProvider.complete(&req).await.unwrap();
        let v = r.json.unwrap();
        assert!(validate(&schemas::judge_schema(), &v).is_ok());
        assert_eq!(v["verdicts"][1]["id"], "c1");
        assert_eq!(v["verdicts"][1]["verdict"], "confirm");
        assert!((v["verdicts"][1]["confidence"].as_f64().unwrap() - 0.4).abs() < 1e-6);
        assert_eq!(v["verdicts"][0]["rationale"], MOCK_RATIONALE);
        assert_eq!(r.provider, "mock");
        assert_eq!(r.model, "deterministic");
        assert_eq!(r.input_tokens, req.estimated_input_tokens());
    }

    #[tokio::test]
    async fn investigate_never_invents_findings() {
        let req = CompletionRequest::new("logic.investigate", "s", "lots of code").with_schema(schemas::investigate_schema());
        let v = MockProvider.complete(&req).await.unwrap().json.unwrap();
        assert_eq!(v, json!({"findings": []}));
    }

    #[tokio::test]
    async fn summary_is_templated_from_metadata() {
        let req = CompletionRequest::new("review.summary", "s", "u").with_schema(schemas::summary_schema()).with_metadata(json!({
            "counts_by_severity": {"high": 2, "low": 1},
            "files": [{"path": "a.py", "additions": 3, "deletions": 1, "findings": 2, "change": "modified"}],
            "top_findings": [{"severity": "high", "title": "SQL injection", "path": "a.py", "line": 4}]
        }));
        let v = MockProvider.complete(&req).await.unwrap().json.unwrap();
        let s = v["summary"].as_str().unwrap();
        assert!(s.contains("3 finding(s): 2 high, 1 low"), "{s}");
        assert!(s.contains("SQL injection (a.py:4)"));
        assert!(s.contains("mock provider"));
        assert_eq!(v["file_summaries"][0]["path"], "a.py");
    }

    #[tokio::test]
    async fn unknown_task_and_knowledge() {
        let r = MockProvider.complete(&CompletionRequest::new("something", "", "")).await.unwrap();
        assert_eq!(r.json.unwrap(), json!({}));
        let req = CompletionRequest::new("knowledge.enrich", "", "").with_schema(schemas::knowledge_schema());
        assert_eq!(MockProvider.complete(&req).await.unwrap().json.unwrap(), json!({"notes": []}));
        let req = CompletionRequest::new("testing.generate_test", "", "").with_schema(schemas::generate_test_schema());
        let v = MockProvider.complete(&req).await.unwrap().json.unwrap();
        assert_eq!(v["files"], json!([]));
    }
}
