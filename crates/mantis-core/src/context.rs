//! The retrieval contract between repository intelligence (`mantis-intel`)
//! and the agents (`mantis-agents`). Agents never see the whole repository:
//! they pull scoped context through this trait, and every call is logged as
//! an `AgentStep::Retrieve`.

use crate::{
    code::{CodeLocation, Edge, Language, LineRange, Symbol},
    config::{ReviewConfig, ReviewRule},
    diff::ChangeSet,
    error::Result,
    ids::RepoId,
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    pub location: CodeLocation,
    pub snippet: String,
    pub score: f32,
    pub symbol_id: Option<String>,
}

/// A changed symbol plus what depends on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImpactedSymbol {
    pub symbol: Symbol,
    /// Symbols that call/reference this one, up to the configured depth.
    pub dependents: Vec<Symbol>,
    /// Edges walked to reach dependents (for evidence).
    pub paths: Vec<Edge>,
}

/// Repository-level knowledge assembled by the knowledge base.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RepoKnowledge {
    pub overview: String,
    /// Contents of AGENTS.md / CONTRIBUTING.md / .cursorrules etc., keyed by path.
    pub instruction_files: Vec<(String, String)>,
    pub conventions: Vec<String>,
    pub languages: Vec<(Language, u32)>,
    /// Detected test command(s), e.g. "cargo test", "npm test".
    pub test_commands: Vec<String>,
}

/// Read-only code access scoped to one repository at one revision (the PR head).
#[async_trait]
pub trait CodeContext: Send + Sync {
    fn repo_id(&self) -> RepoId;
    /// Head revision being inspected.
    fn revision(&self) -> &str;

    /// Full file contents at head, or None if the path does not exist.
    async fn read_file(&self, path: &str) -> Result<Option<String>>;
    /// Lines of a file at head (inclusive, 1-based), clamped to file length.
    async fn read_lines(&self, path: &str, lines: LineRange) -> Result<Option<String>>;
    /// Same as `read_file` but at the base revision (pre-change).
    async fn read_base_file(&self, path: &str) -> Result<Option<String>>;

    async fn symbols_in_file(&self, path: &str) -> Result<Vec<Symbol>>;
    async fn find_symbols(&self, name: &str, limit: usize) -> Result<Vec<Symbol>>;
    /// Symbols that call / reference `symbol_id`, walking up to `depth` hops.
    async fn dependents(&self, symbol_id: &str, depth: u32) -> Result<ImpactedSymbol>;
    /// Symbols called by `symbol_id` (one hop).
    async fn callees(&self, symbol_id: &str) -> Result<Vec<Symbol>>;
    /// Files that import `path`.
    async fn importers(&self, path: &str) -> Result<Vec<String>>;
    /// Lexical code search (full-text), scoped to head.
    async fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>>;
    /// Test files that likely cover `path` (by naming, imports, and graph).
    async fn related_tests(&self, path: &str) -> Result<Vec<String>>;

    fn knowledge(&self) -> &RepoKnowledge;
}

/// Everything the orchestrator needs to run one review. Owned so it can be
/// shared across Tokio tasks behind an `Arc`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewRequest {
    pub changes: ChangeSet,
    pub title: String,
    pub description: String,
    pub author: String,
    pub config: ReviewConfig,
    pub rules: Vec<ReviewRule>,
    /// Fingerprints of open findings from earlier runs of this PR
    /// (so the orchestrator can mark them as still-present or resolved).
    pub previous_fingerprints: Vec<String>,
    /// Categories the learning system suppresses for this repo (never logic/security).
    pub suppressed_categories: Vec<crate::review::FindingCategory>,
    /// What the team's votes on earlier comments teach this review.
    #[serde(default)]
    pub tuning: crate::feedback::FeedbackTuning,
}

/// Receives orchestration progress. Implemented by the server (persist to DB +
/// publish SSE) and by tests (collect in memory). Must not block.
#[async_trait]
pub trait ReviewSink: Send + Sync {
    async fn task_planned(&self, task: &crate::agent::AgentTask);
    async fn task_started(&self, task: &crate::agent::AgentTask);
    async fn task_event(&self, event: &crate::agent::AgentEvent);
    async fn task_finished(&self, result: &crate::agent::AgentResult);
    async fn stage(&self, stage: &str, message: &str);
}

/// No-op sink for callers that don't need progress.
pub struct NullSink;

#[async_trait]
impl ReviewSink for NullSink {
    async fn task_planned(&self, _: &crate::agent::AgentTask) {}
    async fn task_started(&self, _: &crate::agent::AgentTask) {}
    async fn task_event(&self, _: &crate::agent::AgentEvent) {}
    async fn task_finished(&self, _: &crate::agent::AgentResult) {}
    async fn stage(&self, _: &str, _: &str) {}
}
