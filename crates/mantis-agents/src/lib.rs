//! MANTIS multi-agent review engine.
//!
//! * [`orchestrator`] — change analysis, task DAG planning, bounded parallel
//!   scheduling with timeouts / retries / cancellation, shared workspace.
//! * [`agents`] — the seven review agents (Logic, Security, Performance,
//!   Architecture, Testing, Regression, Quality).
//! * [`bug_detection`] / [`security`] — deterministic analyzers that produce
//!   evidence-backed candidates (precision over recall).
//! * [`testing`] — sandbox test coordination (spec building, verdict mapping).
//! * [`review_engine`] — normalize → dedupe → conflict resolution →
//!   validation → summary / merge score / diagram.
//! * [`test_support`] — in-memory `CodeContext`, recording sink and fake
//!   executor for tests and local tooling.

pub mod agents;
pub mod bug_detection;
pub mod orchestrator;
pub mod review_engine;
pub mod security;
pub mod test_support;
pub mod testing;
pub mod util;

pub use agents::{default_agents, Agent, AgentInput, AgentOutput, TaskSpec};
pub use orchestrator::{
    analysis::{ChangeAnalysis, ChangedSymbol, FileChange, SymbolChange},
    workspace::{Blackboard, RetrievalCache, ReviewWorkspace, TaskEmitter, Tools, Verification},
    Orchestrator, OrchestratorConfig, ReviewReport,
};
