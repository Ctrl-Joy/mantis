//! Minimal JSON Schema validator (the subset our agent schemas use) plus
//! helpers to extract JSON from model text and to build a minimal valid
//! instance of a schema.
//!
//! Supported keywords: `type` (string or array), `properties`, `required`,
//! `additionalProperties` (bool or schema), `items`, `enum`, `const`,
//! `anyOf`, `oneOf`, `allOf`, `minimum`, `maximum`, `minItems`, `maxItems`,
//! `minLength`, `maxLength`, `nullable`. Unknown keywords are ignored.

use serde_json::{Map, Value};

/// Validate `value` against `schema`. Returns the first violation as
/// `"<json-path>: <problem>"`.
pub fn validate(schema: &Value, value: &Value) -> Result<(), String> {
    validate_at(schema, value, "$")
}

fn type_matches(t: &str, v: &Value) -> bool {
    match t {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.as_i64().is_some() || v.as_u64().is_some() || v.as_f64().is_some_and(|f| f.fract() == 0.0),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        _ => true,
    }
}

fn validate_at(schema: &Value, value: &Value, path: &str) -> Result<(), String> {
    let obj = match schema {
        Value::Bool(true) => return Ok(()),
        Value::Bool(false) => return Err(format!("{path}: not allowed")),
        Value::Object(o) => o,
        _ => return Ok(()),
    };
    if value.is_null() && obj.get("nullable").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    if let Some(t) = obj.get("type") {
        let ok = match t {
            Value::String(s) => type_matches(s, value),
            Value::Array(ts) => ts.iter().filter_map(Value::as_str).any(|s| type_matches(s, value)),
            _ => true,
        };
        if !ok {
            return Err(format!("{path}: expected type {t}, got {}", kind(value)));
        }
    }
    if let Some(Value::Array(options)) = obj.get("enum") {
        if !options.iter().any(|o| o == value) {
            return Err(format!("{path}: value {} not in enum", short(value)));
        }
    }
    if let Some(c) = obj.get("const") {
        if c != value {
            return Err(format!("{path}: expected const {}", short(c)));
        }
    }
    if let Some(Value::Array(all)) = obj.get("allOf") {
        for s in all {
            validate_at(s, value, path)?;
        }
    }
    if let Some(Value::Array(any)) = obj.get("anyOf") {
        if !any.iter().any(|s| validate_at(s, value, path).is_ok()) {
            return Err(format!("{path}: does not match any allowed shape"));
        }
    }
    if let Some(Value::Array(one)) = obj.get("oneOf") {
        let n = one.iter().filter(|s| validate_at(s, value, path).is_ok()).count();
        if n != 1 {
            return Err(format!("{path}: matches {n} of oneOf shapes (expected 1)"));
        }
    }
    match value {
        Value::Object(map) => validate_object(obj, map, path)?,
        Value::Array(items) => {
            if let Some(min) = obj.get("minItems").and_then(Value::as_u64) {
                if (items.len() as u64) < min {
                    return Err(format!("{path}: expected at least {min} items"));
                }
            }
            if let Some(max) = obj.get("maxItems").and_then(Value::as_u64) {
                if (items.len() as u64) > max {
                    return Err(format!("{path}: expected at most {max} items"));
                }
            }
            if let Some(item_schema) = obj.get("items") {
                for (i, it) in items.iter().enumerate() {
                    validate_at(item_schema, it, &format!("{path}[{i}]"))?;
                }
            }
        }
        Value::String(s) => {
            let n = s.chars().count() as u64;
            if let Some(min) = obj.get("minLength").and_then(Value::as_u64) {
                if n < min {
                    return Err(format!("{path}: string shorter than {min}"));
                }
            }
            if let Some(max) = obj.get("maxLength").and_then(Value::as_u64) {
                if n > max {
                    return Err(format!("{path}: string longer than {max}"));
                }
            }
        }
        Value::Number(num) => {
            let f = num.as_f64().unwrap_or(0.0);
            if let Some(min) = obj.get("minimum").and_then(Value::as_f64) {
                if f < min {
                    return Err(format!("{path}: {f} < minimum {min}"));
                }
            }
            if let Some(max) = obj.get("maximum").and_then(Value::as_f64) {
                if f > max {
                    return Err(format!("{path}: {f} > maximum {max}"));
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_object(schema: &Map<String, Value>, map: &Map<String, Value>, path: &str) -> Result<(), String> {
    if let Some(Value::Array(req)) = schema.get("required") {
        for r in req.iter().filter_map(Value::as_str) {
            if !map.contains_key(r) {
                return Err(format!("{path}: missing required property '{r}'"));
            }
        }
    }
    let props = schema.get("properties").and_then(Value::as_object);
    for (k, v) in map {
        let child = format!("{path}.{k}");
        if let Some(ps) = props.and_then(|p| p.get(k)) {
            validate_at(ps, v, &child)?;
        } else {
            match schema.get("additionalProperties") {
                Some(Value::Bool(false)) => return Err(format!("{path}: unexpected property '{k}'")),
                Some(s @ Value::Object(_)) => validate_at(s, v, &child)?,
                _ => {}
            }
        }
    }
    Ok(())
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.len() > 60 {
        format!("{}…", &s[..s.char_indices().nth(60).map(|(i, _)| i).unwrap_or(s.len())])
    } else {
        s
    }
}

/// Extract a JSON value from model output: plain JSON, a ```json fenced
/// block, or the outermost `{...}` / `[...]` span in surrounding prose.
pub fn extract_json(text: &str) -> Result<Value, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("empty output".into());
    }
    if let Ok(v) = serde_json::from_str::<Value>(t) {
        return Ok(v);
    }
    if let Some(start) = t.find("```") {
        let rest = &t[start + 3..];
        let rest = rest.strip_prefix("json").or_else(|| rest.strip_prefix("JSON")).unwrap_or(rest);
        if let Some(end) = rest.find("```") {
            if let Ok(v) = serde_json::from_str::<Value>(rest[..end].trim()) {
                return Ok(v);
            }
        }
    }
    for (open, close) in [('{', '}'), ('[', ']')] {
        if let (Some(s), Some(e)) = (t.find(open), t.rfind(close)) {
            if s < e {
                if let Ok(v) = serde_json::from_str::<Value>(&t[s..=e]) {
                    return Ok(v);
                }
            }
        }
    }
    match serde_json::from_str::<Value>(t) {
        Ok(v) => Ok(v),
        Err(e) => Err(format!("not valid JSON: {e}")),
    }
}

/// Smallest instance that satisfies the schema subset above: empty arrays,
/// empty strings, zero numbers, `null` where allowed, required properties only.
pub fn minimal_instance(schema: &Value) -> Value {
    let obj = match schema.as_object() {
        Some(o) => o,
        None => return Value::Null,
    };
    if let Some(c) = obj.get("const") {
        return c.clone();
    }
    if let Some(Value::Array(e)) = obj.get("enum") {
        if e.iter().any(Value::is_null) {
            return Value::Null;
        }
        if let Some(first) = e.first() {
            return first.clone();
        }
    }
    if let Some(Value::Array(any)) = obj.get("anyOf").or_else(|| obj.get("oneOf")) {
        if let Some(null_branch) = any.iter().find(|s| s.get("type").and_then(Value::as_str) == Some("null")) {
            return minimal_instance(null_branch);
        }
        if let Some(first) = any.first() {
            return minimal_instance(first);
        }
    }
    let types: Vec<&str> = match obj.get("type") {
        Some(Value::String(s)) => vec![s.as_str()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    };
    if types.contains(&"null") || obj.get("nullable").and_then(Value::as_bool) == Some(true) {
        return Value::Null;
    }
    let t = types.first().copied().unwrap_or(if obj.contains_key("properties") { "object" } else { "null" });
    match t {
        "object" => {
            let mut m = Map::new();
            let props = obj.get("properties").and_then(Value::as_object);
            if let Some(Value::Array(req)) = obj.get("required") {
                for r in req.iter().filter_map(Value::as_str) {
                    let ps = props.and_then(|p| p.get(r)).cloned().unwrap_or(Value::Bool(true));
                    m.insert(r.to_string(), minimal_instance(&ps));
                }
            }
            Value::Object(m)
        }
        "array" => {
            let min = obj.get("minItems").and_then(Value::as_u64).unwrap_or(0);
            let item = obj.get("items").cloned().unwrap_or(Value::Bool(true));
            Value::Array((0..min).map(|_| minimal_instance(&item)).collect())
        }
        "string" => Value::String(String::new()),
        "number" | "integer" => serde_json::json!(obj.get("minimum").and_then(Value::as_f64).unwrap_or(0.0) as i64),
        "boolean" => Value::Bool(false),
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({
            "type": "object", "additionalProperties": false, "required": ["items", "n"],
            "properties": {
                "n": {"type": "integer"},
                "items": {"type": "array", "items": {
                    "type": "object", "additionalProperties": false, "required": ["k", "sev"],
                    "properties": {"k": {"type": "string"}, "sev": {"type": ["string", "null"], "enum": ["high", "low", null]}}
                }}
            }
        })
    }

    #[test]
    fn validates_and_reports_paths() {
        let s = schema();
        assert!(validate(&s, &json!({"n": 1, "items": [{"k": "a", "sev": null}]})).is_ok());
        let e = validate(&s, &json!({"n": 1, "items": [{"k": "a", "sev": "mid"}]})).unwrap_err();
        assert!(e.contains("$.items[0].sev"), "{e}");
        let e = validate(&s, &json!({"n": 1, "items": [], "x": 1})).unwrap_err();
        assert!(e.contains("unexpected property 'x'"));
        assert!(validate(&s, &json!({"items": []})).unwrap_err().contains("missing required property 'n'"));
    }

    #[test]
    fn minimal_instance_validates() {
        let s = schema();
        let m = minimal_instance(&s);
        assert!(validate(&s, &m).is_ok(), "{m}");
    }

    #[test]
    fn extracts_fenced_and_embedded_json() {
        assert_eq!(extract_json("```json\n{\"a\":1}\n```").unwrap(), json!({"a":1}));
        assert_eq!(extract_json("Sure! {\"a\": [1,2]} hope it helps").unwrap(), json!({"a":[1,2]}));
        assert!(extract_json("nope").is_err());
    }
}
