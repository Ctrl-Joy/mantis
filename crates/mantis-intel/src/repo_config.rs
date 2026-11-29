//! Repository-level configuration (`mantis.json` / `.mantis/config.json`)
//! and glob matching for scoped rules and ignore patterns.

use globset::{Glob, GlobBuilder, GlobMatcher, GlobSet, GlobSetBuilder};
use mantis_core::{content_hash, MantisError, Result, ReviewConfig, ReviewRule, RuleId, Severity};
use mantis_git::GitRepo;
use serde_json::{Map, Value};

/// Config file locations, in priority order.
pub const CONFIG_PATHS: &[&str] = &["mantis.json", ".mantis/config.json"];

/// Keys that are valid in the file but not part of `ReviewConfig`.
const PASSTHROUGH_KEYS: &[&str] = &["$schema", "comment", "comments"];

/// Read the repository config at `sha`. `Ok(None)` when no file exists;
/// `Err(Invalid)` when the file is not a JSON object.
pub fn load_repo_config(git: &GitRepo, sha: &str) -> Result<Option<Value>> {
    for path in CONFIG_PATHS {
        let Some(bytes) = git.read_file(sha, path)? else { continue };
        let value: Value = serde_json::from_slice(&bytes).map_err(|e| MantisError::Invalid(format!("{path}: invalid JSON: {e}")))?;
        if !value.is_object() {
            return Err(MantisError::Invalid(format!("{path}: top level must be a JSON object")));
        }
        return Ok(Some(value));
    }
    Ok(None)
}

fn camelize(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    let mut upper = false;
    for c in key.chars() {
        if c == '_' || c == '-' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

fn rule_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Value::Object(o) => {
            o.get("rule").or_else(|| o.get("text")).and_then(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
        }
        _ => None,
    }
}

/// Merge a repository config overlay onto `base` (later wins). Keys may be
/// camelCase or snake_case. Returns the merged config and human-readable
/// warnings for unknown keys and invalid values (which are ignored).
pub fn merge_config(base: &ReviewConfig, overlay: &Value) -> (ReviewConfig, Vec<String>) {
    let mut warnings = Vec::new();
    let Some(obj) = overlay.as_object() else {
        warnings.push("config must be a JSON object; ignored".to_string());
        return (base.clone(), warnings);
    };
    let mut current = match serde_json::to_value(base) {
        Ok(Value::Object(m)) => m,
        _ => return (base.clone(), vec!["internal: cannot serialize base config".into()]),
    };
    for (raw_key, value) in obj {
        let key = camelize(raw_key);
        if PASSTHROUGH_KEYS.contains(&raw_key.as_str()) {
            continue;
        }
        if key == "rules" {
            let Some(items) = value.as_array() else {
                warnings.push(format!("{raw_key}: expected an array; ignored"));
                continue;
            };
            let mut texts = Vec::new();
            for (i, item) in items.iter().enumerate() {
                match rule_text(item) {
                    Some(t) => texts.push(Value::String(t)),
                    None => warnings.push(format!("rules[{i}]: expected a string or {{\"rule\": ...}} object; ignored")),
                }
            }
            current.insert(key, Value::Array(texts));
            continue;
        }
        if !current.contains_key(&key) {
            warnings.push(format!("unknown config field `{raw_key}` ignored"));
            continue;
        }
        let mut candidate: Map<String, Value> = current.clone();
        candidate.insert(key.clone(), value.clone());
        match serde_json::from_value::<ReviewConfig>(Value::Object(candidate.clone())) {
            Ok(_) => current = candidate,
            Err(e) => warnings.push(format!("invalid value for `{raw_key}` ignored: {e}")),
        }
    }
    let mut merged: ReviewConfig = serde_json::from_value(Value::Object(current)).unwrap_or_else(|_| base.clone());
    if !(0.0..=1.0).contains(&merged.min_confidence) || merged.min_confidence.is_nan() {
        warnings.push(format!("minConfidence {} out of range [0, 1]; clamped", merged.min_confidence));
        merged.min_confidence = if merged.min_confidence.is_nan() { base.min_confidence } else { merged.min_confidence.clamp(0.0, 1.0) };
    }
    (merged, warnings)
}

fn deterministic_rule_id(text: &str, scope: &[String]) -> RuleId {
    let hash = content_hash(format!("config_file|{text}|{}", scope.join(",")).as_bytes());
    let mut bytes = [0u8; 16];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(hash.get(i * 2..i * 2 + 2).unwrap_or("00"), 16).unwrap_or(0);
    }
    RuleId(uuid::Builder::from_random_bytes(bytes).into_uuid())
}

fn parse_severity(s: &str) -> Option<Severity> {
    serde_json::from_value(Value::String(s.to_ascii_lowercase())).ok()
}

/// Scoped rules from the config's `rules` array as `ReviewRule`s
/// (origin `config_file`, ids stable across runs). Entries may be strings or
/// `{ "rule": "...", "scope": "glob" | ["glob"], "severity": "high" }`.
pub fn parse_config_rules(overlay: &Value) -> Vec<ReviewRule> {
    let Some(items) = overlay.get("rules").and_then(Value::as_array) else { return vec![] };
    items
        .iter()
        .filter_map(|item| {
            let text = rule_text(item)?;
            let scope: Vec<String> = match item.get("scope") {
                Some(Value::String(s)) => vec![s.clone()],
                Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                _ => vec![],
            };
            let severity = item.get("severity").and_then(Value::as_str).and_then(parse_severity).unwrap_or(Severity::Medium);
            let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            Some(ReviewRule { id: deterministic_rule_id(&text, &scope), text, scope, severity, enabled, origin: "config_file".into() })
        })
        .collect()
}

fn normalize_pattern(pattern: &str) -> Option<String> {
    let p = pattern.trim();
    if p.is_empty() {
        return None;
    }
    let p = p.strip_prefix("./").unwrap_or(p);
    let anchored = p.starts_with('/');
    let p = p.trim_start_matches('/');
    let p = if let Some(dir) = p.strip_suffix('/') { format!("{dir}/**") } else { p.to_string() };
    // Gitignore-like: a pattern without `/` matches at any depth.
    if !anchored && !p.contains('/') {
        Some(format!("**/{p}"))
    } else {
        Some(p)
    }
}

fn build_glob(pattern: &str) -> Option<Glob> {
    let p = normalize_pattern(pattern)?;
    GlobBuilder::new(&p).literal_separator(true).build().ok()
}

/// Match a repository path against a glob (`*` does not cross `/`, `**`
/// does; patterns without `/` match the file name at any depth; a trailing
/// `/` matches everything under a directory). Invalid patterns never match.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let matcher: Option<GlobMatcher> = build_glob(pattern).map(|g| g.compile_matcher());
    matcher.is_some_and(|m| m.is_match(path.trim_start_matches("./")))
}

/// A compiled set of globs (e.g. `ignore_patterns`, rule scopes).
#[derive(Debug, Clone)]
pub struct PathMatcher {
    set: GlobSet,
    empty: bool,
    /// Patterns that failed to compile.
    pub invalid: Vec<String>,
}

impl PathMatcher {
    pub fn new<S: AsRef<str>>(patterns: &[S]) -> Self {
        let mut b = GlobSetBuilder::new();
        let mut invalid = Vec::new();
        let mut n = 0;
        for p in patterns {
            match build_glob(p.as_ref()) {
                Some(g) => {
                    b.add(g);
                    n += 1;
                }
                None => invalid.push(p.as_ref().to_string()),
            }
        }
        let set = b.build().unwrap_or_else(|_| GlobSet::empty());
        Self { set, empty: n == 0, invalid }
    }

    pub fn is_match(&self, path: &str) -> bool {
        !self.empty && self.set.is_match(path.trim_start_matches("./"))
    }

    pub fn is_empty(&self) -> bool {
        self.empty
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mantis_core::{AgentKind, Strictness};
    use serde_json::json;

    #[test]
    fn globs() {
        assert!(glob_match("**/*.lock", "Cargo.lock"));
        assert!(glob_match("**/*.lock", "a/b/yarn.lock"));
        assert!(glob_match("*.md", "docs/guide.md"));
        assert!(glob_match("src/*.rs", "src/lib.rs"));
        assert!(!glob_match("src/*.rs", "src/a/lib.rs"));
        assert!(glob_match("src/**/*.rs", "src/a/b/lib.rs"));
        assert!(glob_match("vendor/", "vendor/x/y.go"));
        assert!(glob_match("/README.md", "README.md"));
        assert!(!glob_match("/README.md", "docs/README.md"));
        assert!(glob_match("**/dist/**", "web/dist/app.js"));
        assert!(!glob_match("[", "x"));
        let m = PathMatcher::new(&["**/*.min.js", "docs/"]);
        assert!(m.is_match("a/b.min.js"));
        assert!(m.is_match("docs/a.md"));
        assert!(!m.is_match("src/a.js"));
        assert!(!PathMatcher::new::<&str>(&[]).is_match("x"));
    }

    #[test]
    fn merges_known_fields_and_warns_on_unknown() {
        let base = ReviewConfig::default();
        let overlay = json!({
            "$schema": "https://example.invalid/schema.json",
            "strictness": "high",
            "max_comments": 5,
            "ignorePatterns": ["gen/**"],
            "enabledAgents": ["logic", "security"],
            "minConfidence": 1.7,
            "reviewDrafts": "yes",
            "rules": ["No println in libraries", {"rule": "Use the repo layer", "scope": "src/db/**", "severity": "high"}, 42],
            "frobnicate": true
        });
        let (cfg, warnings) = merge_config(&base, &overlay);
        assert_eq!(cfg.strictness, Strictness::High);
        assert_eq!(cfg.max_comments, 5);
        assert_eq!(cfg.ignore_patterns, vec!["gen/**"]);
        assert_eq!(cfg.enabled_agents, vec![AgentKind::Logic, AgentKind::Security]);
        assert_eq!(cfg.min_confidence, 1.0);
        assert!(!cfg.review_drafts, "invalid value keeps base");
        assert_eq!(cfg.rules, vec!["No println in libraries", "Use the repo layer"]);
        assert_eq!(warnings.len(), 4, "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("frobnicate")));
        assert!(warnings.iter().any(|w| w.contains("reviewDrafts")));
        assert!(warnings.iter().any(|w| w.contains("rules[2]")));
        assert!(warnings.iter().any(|w| w.contains("minConfidence")));

        let rules = parse_config_rules(&overlay);
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[1].scope, vec!["src/db/**"]);
        assert_eq!(rules[1].severity, Severity::High);
        assert_eq!(rules[0].origin, "config_file");
        assert_eq!(rules[0].id, parse_config_rules(&overlay)[0].id, "ids are stable");

        let (same, w) = merge_config(&base, &json!([1]));
        assert_eq!(same, base);
        assert_eq!(w.len(), 1);
    }
}
