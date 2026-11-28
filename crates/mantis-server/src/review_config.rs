//! Effective `ReviewConfig` resolution for the DB levels:
//! defaults → org settings → repo settings. (`mantis.json` in the repository is
//! applied on top by the review pipeline.) Settings are stored as camelCase JSON
//! objects containing only overridden keys.

use mantis_core::{MantisError, Result, ReviewConfig};
use serde_json::{Map, Value};

pub fn default_json() -> Map<String, Value> {
    match serde_json::to_value(ReviewConfig::default()) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// Overlay `over` (object) onto `base` (shallow; nested objects merged recursively).
pub fn overlay(base: &mut Map<String, Value>, over: &Value) {
    if let Value::Object(o) = over {
        for (k, v) in o {
            match (base.get_mut(k), v) {
                (Some(Value::Object(b)), Value::Object(_)) => overlay(b, v),
                _ => {
                    base.insert(k.clone(), v.clone());
                }
            }
        }
    }
}

pub fn effective(layers: &[&Value]) -> Result<ReviewConfig> {
    let mut m = default_json();
    for l in layers {
        overlay(&mut m, l);
    }
    serde_json::from_value(Value::Object(m)).map_err(|e| MantisError::Invalid(format!("invalid review settings: {e}")))
}

/// Validate a settings patch: object with known keys whose values type-check.
/// Returns the merged stored settings (existing + patch; `null` removes a key).
pub fn apply_patch(existing: &Value, patch: &Value) -> Result<Value> {
    let Value::Object(p) = patch else {
        return Err(MantisError::Invalid("settings must be a JSON object".into()));
    };
    let known = default_json();
    for k in p.keys() {
        if !known.contains_key(k) {
            let mut keys: Vec<&String> = known.keys().collect();
            keys.sort();
            return Err(MantisError::Invalid(format!(
                "unknown setting '{k}' (known: {})",
                keys.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
            )));
        }
    }
    let mut merged = match existing {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    };
    for (k, v) in p {
        if v.is_null() {
            merged.remove(k);
        } else {
            merged.insert(k.clone(), v.clone());
        }
    }
    let merged = Value::Object(merged);
    effective(&[&merged])?; // type-check
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn layering_and_validation() {
        let org = json!({"strictness": "high", "maxComments": 5});
        let repo = json!({"maxComments": 9, "reviewDrafts": true});
        let c = effective(&[&org, &repo]).unwrap();
        assert_eq!(c.max_comments, 9);
        assert!(c.review_drafts);
        assert_eq!(c.strictness, mantis_core::Strictness::High);
        assert!(c.auto_review, "defaults kept");

        let merged = apply_patch(&repo, &json!({"maxComments": null, "minConfidence": 0.7})).unwrap();
        assert_eq!(merged, json!({"reviewDrafts": true, "minConfidence": 0.7}));
        assert!(apply_patch(&repo, &json!({"maxComents": 1})).unwrap_err().to_string().contains("unknown setting"));
        assert!(apply_patch(&repo, &json!({"maxComments": "lots"})).is_err());
        assert!(apply_patch(&repo, &json!([1])).is_err());
    }
}
