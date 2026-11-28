//! The seven review agents and the [`Agent`] contract.
//!
//! Every agent: (a) runs deterministic analyzers over its scope to produce
//! evidence-backed candidates (`source = static`), (b) expands context
//! through [`Tools`](crate::Tools) (every retrieval is logged), (c) asks its
//! model role to *judge* the candidates (confirm / reject / adjust severity,
//! suggest a fix) with a strict JSON schema, and — for Logic, Security and
//! Regression — to *investigate* the scoped context for additional findings,
//! each of which must cite path + lines + an exact quote (`source = llm`).

pub mod architecture;
pub mod common;
pub mod logic;
pub mod performance;
pub mod quality;
pub mod regression;
pub mod security;
pub mod testing;

use crate::orchestrator::workspace::{ReviewWorkspace, TaskEmitter, Tools};
use async_trait::async_trait;
use mantis_core::{AgentKind, AgentNote, AgentResult, AgentTask, Finding, Result, TaskScope};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// A task an agent wants scheduled. Dependencies are by agent kind (all of
/// that agent's tasks) and/or by `key` of another spec.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskSpec {
    pub key: String,
    pub scope: TaskScope,
    pub objective: String,
    pub priority: u8,
    pub depends_on_agents: Vec<AgentKind>,
    pub depends_on_keys: Vec<String>,
}

impl TaskSpec {
    pub fn new(key: impl Into<String>, scope: TaskScope, objective: impl Into<String>, priority: u8) -> Self {
        Self { key: key.into(), scope, objective: objective.into(), priority, depends_on_agents: vec![], depends_on_keys: vec![] }
    }
    pub fn after_agents(mut self, agents: &[AgentKind]) -> Self {
        self.depends_on_agents.extend_from_slice(agents);
        self
    }
}

pub struct AgentInput {
    pub task: AgentTask,
    pub ws: Arc<ReviewWorkspace>,
    /// Results of the tasks this one depends on.
    pub prior: Vec<AgentResult>,
    pub tools: Tools,
    pub emitter: Arc<TaskEmitter>,
    pub cancel: CancellationToken,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentOutput {
    pub findings: Vec<Finding>,
    pub notes: Vec<AgentNote>,
}

#[async_trait]
pub trait Agent: Send + Sync {
    fn kind(&self) -> AgentKind;
    /// Tasks for this review (empty = nothing in scope).
    fn plan(&self, ws: &ReviewWorkspace) -> Vec<TaskSpec>;
    async fn investigate(&self, input: AgentInput) -> Result<AgentOutput>;
}

/// The seven built-in agents.
pub fn default_agents() -> Vec<Arc<dyn Agent>> {
    vec![
        Arc::new(logic::LogicAgent),
        Arc::new(security::SecurityAgent),
        Arc::new(performance::PerformanceAgent),
        Arc::new(architecture::ArchitectureAgent),
        Arc::new(testing::TestingAgent),
        Arc::new(regression::RegressionAgent),
        Arc::new(quality::QualityAgent),
    ]
}
