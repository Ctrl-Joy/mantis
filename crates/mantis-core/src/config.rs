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

/// How much is posted inline (CodeRabbit-style review profiles). Strictness
/// decides what is reported at all; the profile decides what earns an inline
/// comment, everything else goes to collapsed sections of the summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReviewProfile {
    /// Inline only Critical and High findings.
    Quiet,
    /// Critical, High and Medium inline; beyond `maxComments` the rest collapse.
    #[default]
    Chill,
    /// Every severity inline, including Low and Info.
    Assertive,
}

impl ReviewProfile {
    pub fn inline_min_severity(self) -> Severity {
        match self {
            ReviewProfile::Quiet => Severity::High,
            ReviewProfile::Chill => Severity::Medium,
            ReviewProfile::Assertive => Severity::Info,
        }
    }
}

/// How "changed code has no related tests" is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MissingTestsMode {
    /// One "Test coverage" line in the review summary (default): useful
    /// context, but not a comment — it is almost never the bug.
    #[default]
    Summary,
    /// A finding per file (the pre-2026-11 behaviour).
    Comments,
    /// Not reported.
    Off,
}

/// Prefix of the testing agent's coverage notes (collected into the summary).
pub const TEST_COVERAGE_NOTE: &str = "test-coverage: ";

/// Files skipped by default (lock files, generated code, minified/bundled
/// output — the same classes CodeRabbit skips). `linguist-generated` paths
/// from `.gitattributes` are added at review time.
pub fn default_ignore_patterns() -> Vec<String> {
    [
        "**/*.lock",
        "**/package-lock.json",
        "**/yarn.lock",
        "**/pnpm-lock.yaml",
        "**/bun.lockb",
        "**/Package.resolved",
        "**/go.sum",
        "**/generated/**",
        "**/gen/**",
        "**/__generated__/**",
        "**/*.generated.*",
        "**/*.tsbuildinfo",
        "**/dist/**",
        "**/vendor/**",
        "**/*.min.js",
        "**/*.min.css",
        "**/*.map",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReviewConfig {
    /// What is posted inline (see [`ReviewProfile`]).
    pub profile: ReviewProfile,
    pub strictness: Strictness,
    /// Glob patterns excluded from review (still indexed for context).
    pub ignore_patterns: Vec<String>,
    pub enabled_agents: Vec<AgentKind>,
    pub auto_review: bool,
    pub review_drafts: bool,
    /// Re-review on each push to an open PR.
    pub trigger_on_updates: bool,
    /// Maximum inline comments per review (overflow goes to the summary).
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
    /// Allow `@mantis fix` / `@mantis fix all` to push fix commits to the PR's
    /// branch (GitHub; same-repository branches; needs Contents: write).
    pub autofix: bool,
    /// Add "Fix in Cursor" / "Fix in MANTIS" links to comments.
    pub fix_links: bool,
    /// How missing tests are reported (see [`MissingTestsMode`]).
    pub missing_tests: MissingTestsMode,
    /// A PR above this many changed lines (or `largePrFiles` files) gets a
    /// "large PR" note with a suggested split (Graphite: flag > 500 lines / > 10 files).
    pub large_pr_lines: u32,
    pub large_pr_files: u32,
    /// Skip the review (and ask to split) above this many changed lines; 0 = never skip.
    pub skip_review_above_lines: u32,
}

impl Default for ReviewConfig {
    fn default() -> Self {
        Self {
            strictness: Strictness::Medium,
            ignore_patterns: default_ignore_patterns(),
            enabled_agents: AgentKind::ALL.to_vec(),
            auto_review: true,
            review_drafts: false,
            trigger_on_updates: true,
            max_comments: 20,
            min_severity: Severity::Low,
            min_confidence: 0.5,
            post_summary: true,
            update_existing_summary: true,
            include_diagram: true,
            runtime_validation: false,
            rules: vec![],
            resolve_fixed_threads: true,
            autofix: true,
            fix_links: true,
            missing_tests: MissingTestsMode::Summary,
            large_pr_lines: 500,
            large_pr_files: 10,
            skip_review_above_lines: 0,
            profile: ReviewProfile::Chill,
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
