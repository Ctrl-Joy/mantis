//! Canonical strict-JSON schemas for agent model calls. Agents and the mock
//! provider share these so mock output always validates. All objects set
//! `additionalProperties: false` and list every property as required
//! (structured-output friendly); optional values are expressed as
//! `anyOf [..., {"type":"null"}]`.

use serde_json::{json, Value};

pub const SEVERITIES: [&str; 5] = ["critical", "high", "medium", "low", "info"];

/// snake_case names of `mantis_core::FindingCategory`.
pub const CATEGORIES: [&str; 22] = [
    "logic_error",
    "null_reference",
    "concurrency",
    "resource_leak",
    "error_handling",
    "api_contract",
    "database",
    "auth_n",
    "auth_z",
    "state_management",
    "regression",
    "edge_case",
    "injection",
    "secret_exposure",
    "insecure_config",
    "vulnerable_dependency",
    "performance",
    "architecture",
    "missing_tests",
    "code_quality",
    "style",
    "custom_rule",
];

fn nullable(schema: Value) -> Value {
    json!({"anyOf": [schema, {"type": "null"}]})
}

fn fix_schema() -> Value {
    nullable(json!({
        "type": "object", "additionalProperties": false,
        "required": ["description", "replacement"],
        "properties": {
            "description": {"type": "string"},
            "replacement": nullable(json!({"type": "string"}))
        }
    }))
}

/// `<role>.judge`: verdicts over static candidates.
/// Input metadata: `{"candidates": [{"id", "title", "severity", "confidence", ...}]}`.
pub fn judge_schema() -> Value {
    json!({
        "type": "object", "additionalProperties": false, "required": ["verdicts"],
        "properties": {"verdicts": {"type": "array", "items": {
            "type": "object", "additionalProperties": false,
            "required": ["id", "verdict", "severity", "confidence", "rationale", "suggested_fix"],
            "properties": {
                "id": {"type": "string"},
                "verdict": {"type": "string", "enum": ["confirm", "reject", "adjust"]},
                "severity": nullable(json!({"type": "string", "enum": SEVERITIES})),
                "confidence": {"type": "number"},
                "rationale": {"type": "string"},
                "suggested_fix": fix_schema()
            }
        }}}
    })
}

/// `<role>.investigate`: additional model-proposed findings; each must cite
/// path, lines and an exact quote from the provided context.
pub fn investigate_schema() -> Value {
    json!({
        "type": "object", "additionalProperties": false, "required": ["findings"],
        "properties": {"findings": {"type": "array", "items": {
            "type": "object", "additionalProperties": false,
            "required": ["title", "body", "category", "severity", "confidence", "path", "start_line", "end_line", "quote", "suggested_fix"],
            "properties": {
                "title": {"type": "string"},
                "body": {"type": "string"},
                "category": {"type": "string", "enum": CATEGORIES},
                "severity": {"type": "string", "enum": SEVERITIES},
                "confidence": {"type": "number"},
                "path": {"type": "string"},
                "start_line": {"type": "integer"},
                "end_line": {"type": "integer"},
                "quote": {"type": "string"},
                "suggested_fix": fix_schema()
            }
        }}}
    })
}

/// `review.summary`. Input metadata: `counts_by_severity`, `files`, `top_findings`.
pub fn summary_schema() -> Value {
    json!({
        "type": "object", "additionalProperties": false, "required": ["summary", "file_summaries"],
        "properties": {
            "summary": {"type": "string"},
            "file_summaries": {"type": "array", "items": {
                "type": "object", "additionalProperties": false, "required": ["path", "summary"],
                "properties": {"path": {"type": "string"}, "summary": {"type": "string"}}
            }}
        }
    })
}

/// `knowledge.*`: enrichment notes (the mock returns none).
pub fn knowledge_schema() -> Value {
    json!({
        "type": "object", "additionalProperties": false, "required": ["notes"],
        "properties": {"notes": {"type": "array", "items": {"type": "string"}}}
    })
}

/// `testing.generate_test`: a reproduction test (files + command), or none.
pub fn generate_test_schema() -> Value {
    json!({
        "type": "object", "additionalProperties": false, "required": ["files", "command", "rationale"],
        "properties": {
            "files": {"type": "array", "items": {
                "type": "object", "additionalProperties": false, "required": ["path", "content"],
                "properties": {"path": {"type": "string"}, "content": {"type": "string"}}
            }},
            "command": nullable(json!({"type": "string"})),
            "rationale": {"type": "string"}
        }
    })
}
