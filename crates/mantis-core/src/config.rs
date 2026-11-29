//! Repository review configuration. Resolution order (later wins):
//! defaults -> org settings -> repo settings (DB) -> `mantis.json` / `.mantis/config.json` in repo.

use crate::{agent::AgentKind, ids::RuleId, review::Severity};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Strictness {
    /// Only high-confidence, Medium+ findings.
    Low,
    Medium,
    /// Everything that passes validation, including Low/Info.
    High,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReviewConfig {
    pub strictness: Strictness,
    /// Glob patterns excluded from review (still indexed for context).
    pub ignore_patterns: Vec<String>,
    pub enabled_agents: Vec<AgentKind>,
    pub auto_review: bool,
    pub review_drafts: bool,
    /// Re-review on each push to an open PR.
    pub trigger_on_updates: bool,
    pub max_comments: u32,
    pub min_severity: Severity,
    /// Findings below this confidence are dropped.
    pub min_confidence: f32,
    pub post_summary: bool,
    pub update_existing_summary: bool,
    pub include_diagram: bool,
    /// Run generated/existing tests in the sandbox to validate findings.
    pub runtime_validation: bool,
    /// Natural-language rules embedded directly in the config file.
    pub rules: Vec<String>,
    /// Resolve our inline-comment threads on the SCM once their finding is
    /// fixed by a later push (GitHub: GraphQL `resolveReviewThread`).
    pub resolve_fixed_threads: bool,
}

impl Default for ReviewConfig {
    fn default() -> Self {
        Self {
            strictness: Strictness::Medium,
            ignore_patterns: vec![
                "**/*.lock".into(),
                "**/package-lock.json".into(),
                "**/dist/**".into(),
                "**/vendor/**".into(),
                "**/*.min.js".into(),
            ],
            enabled_agents: AgentKind::ALL.to_vec(),
            auto_review: true,
            review_drafts: false,
            trigger_on_updates: true,
            max_comments: 25,
            min_severity: Severity::Low,
            min_confidence: 0.5,
            post_summary: true,
            update_existing_summary: true,
            include_diagram: true,
            runtime_validation: false,
            rules: vec![],
            resolve_fixed_threads: true,
        }
    }
}

/// A custom natural-language review rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewRule {
    pub id: RuleId,
    /// Human-readable rule, e.g. "All DB queries must go through the repository layer".
    pub text: String,
    /// Glob scope; empty = whole repo.
    pub scope: Vec<String>,
    pub severity: Severity,
    pub enabled: bool,
    /// Where it came from: "user", "config_file", "instruction_file", "learned".
    pub origin: String,
}
