use crate::{agent::AgentKind, code::CodeLocation, ids::FindingId};
use serde::{Deserialize, Serialize};

/// P0 is merge-blocking; `Info` never blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    High,
    Medium,
    Low,
    Info,
}

impl Severity {
    pub fn rank(&self) -> u8 {
        match self {
            Severity::Critical => 4,
            Severity::High => 3,
            Severity::Medium => 2,
            Severity::Low => 1,
            Severity::Info => 0,
        }
    }
}

/// Calibrated confidence in [0, 1]. Constructed via `Confidence::new`, which clamps.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Confidence(f32);

impl Confidence {
    pub fn new(v: f32) -> Self {
        Self(if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) })
    }
    pub fn value(&self) -> f32 {
        self.0
    }
    pub fn band(&self) -> ConfidenceBand {
        match self.0 {
            v if v >= 0.8 => ConfidenceBand::High,
            v if v >= 0.5 => ConfidenceBand::Medium,
            _ => ConfidenceBand::Low,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfidenceBand {
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingCategory {
    LogicError,
    NullReference,
    Concurrency,
    ResourceLeak,
    ErrorHandling,
    ApiContract,
    Database,
    AuthN,
    AuthZ,
    StateManagement,
    Regression,
    EdgeCase,
    Injection,
    SecretExposure,
    InsecureConfig,
    VulnerableDependency,
    Performance,
    Architecture,
    MissingTests,
    CodeQuality,
    Style,
    CustomRule,
}

/// Where a finding's support ultimately comes from. Ordered by evidentiary strength.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingSource {
    /// Produced only by model reasoning.
    Llm,
    /// Produced by a deterministic analyzer (pattern, AST, graph).
    Static,
    /// Static or LLM finding confirmed by executing code in the sandbox.
    RuntimeReproduced,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Evidence {
    /// Exact code at a location; validator checks the snippet still matches.
    Code { location: CodeLocation, snippet: String },
    /// Graph relationship, e.g. "handler X calls changed fn Y".
    Relationship { from: String, to: String, relation: String },
    /// Output of a deterministic rule.
    Rule { rule_id: String, detail: String },
    /// Sandbox execution result.
    Execution { test_run_id: String, command: String, exit_code: i32, excerpt: String },
    /// Model's reasoning text. Weakest evidence; never sufficient alone for High+.
    Reasoning { text: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SuggestedFix {
    pub description: String,
    /// Replacement for `location.lines` in the head revision (GitHub suggestion block).
    pub replacement: Option<String>,
    pub location: CodeLocation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingStatus {
    Open,
    Resolved,
    Dismissed,
    /// Removed by the validator; kept for observability, never posted.
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidationReport {
    pub passed: bool,
    pub checks: Vec<ValidationCheck>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidationCheck {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub id: FindingId,
    pub title: String,
    pub body: String,
    pub category: FindingCategory,
    pub severity: Severity,
    pub confidence: Confidence,
    pub source: FindingSource,
    pub location: CodeLocation,
    /// Additional locations involved (cross-file findings).
    pub related: Vec<CodeLocation>,
    pub evidence: Vec<Evidence>,
    pub suggested_fix: Option<SuggestedFix>,
    /// Agents that reported (or corroborated) this finding.
    pub agents: Vec<AgentKind>,
    /// Model/provider id that contributed, e.g. "mock:deterministic", "anthropic:claude-...".
    pub provider: Option<String>,
    pub rule_id: Option<String>,
    /// Stable hash for cross-run dedup and resolution tracking.
    pub fingerprint: String,
    pub status: FindingStatus,
    pub validation: Option<ValidationReport>,
}

impl Finding {
    /// Fingerprint = category + path + normalized title. Line numbers are excluded so
    /// a finding survives unrelated edits above it across PR updates.
    pub fn compute_fingerprint(category: FindingCategory, path: &str, title: &str) -> String {
        let norm: String = title
            .to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == ' ')
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        crate::code::content_hash(format!("{category:?}|{path}|{norm}").as_bytes())[..16].to_string()
    }
}

/// Merge-readiness score, 1 (do not merge) .. 5 (safe).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MergeScore(pub u8);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileSummary {
    pub path: String,
    pub summary: String,
}

/// The unified output of one review run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewOutcome {
    pub summary: String,
    pub file_summaries: Vec<FileSummary>,
    pub merge_score: MergeScore,
    /// Mermaid sequence diagram of the changed flow, when applicable.
    pub diagram: Option<String>,
    pub findings: Vec<Finding>,
    /// Findings removed during validation/dedup, for transparency.
    pub rejected: Vec<Finding>,
    pub stats: ReviewStats,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReviewStats {
    pub files_reviewed: u32,
    pub agent_tasks: u32,
    pub tasks_failed: u32,
    pub candidates: u32,
    pub duplicates_merged: u32,
    pub rejected_by_validation: u32,
    pub runtime_reproduced: u32,
    pub llm_requests: u32,
    /// Model calls that failed after retries/fallbacks (affected steps used static analysis only).
    #[serde(default)]
    pub llm_failed: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub duration_ms: u64,
}
