use crate::{
    code::CodeLocation,
    ids::TaskId,
    review::{Evidence, Finding},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    Logic,
    Security,
    Performance,
    Architecture,
    Testing,
    Regression,
    Quality,
}

impl AgentKind {
    pub const ALL: [AgentKind; 7] = [
        AgentKind::Logic,
        AgentKind::Security,
        AgentKind::Performance,
        AgentKind::Architecture,
        AgentKind::Testing,
        AgentKind::Regression,
        AgentKind::Quality,
    ];
    pub fn as_str(&self) -> &'static str {
        match self {
            AgentKind::Logic => "logic",
            AgentKind::Security => "security",
            AgentKind::Performance => "performance",
            AgentKind::Architecture => "architecture",
            AgentKind::Testing => "testing",
            AgentKind::Regression => "regression",
            AgentKind::Quality => "quality",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    TimedOut,
    Cancelled,
    /// Not executed because a dependency failed or the scope was empty.
    Skipped,
}

impl TaskStatus {
    pub fn is_terminal(&self) -> bool {
        !matches!(self, TaskStatus::Pending | TaskStatus::Running)
    }
}

/// What a task investigates. Scopes are deliberately small so retrieval stays bounded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TaskScope {
    /// Changed hunks of one or more files.
    Files { paths: Vec<String> },
    /// A changed symbol and its blast radius.
    Symbol { symbol_id: String },
    /// Verify one candidate finding (e.g. runtime reproduction).
    Verify { finding_fingerprint: String },
    /// Whole change set (cross-cutting checks such as dependency manifests).
    ChangeSet,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentTask {
    pub id: TaskId,
    pub agent: AgentKind,
    pub scope: TaskScope,
    /// One-sentence instruction for this task (shown in the UI).
    pub objective: String,
    /// Tasks that must finish first; their findings are visible to this task.
    pub depends_on: Vec<TaskId>,
    pub priority: u8,
    pub attempt: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentStep {
    /// Retrieval call made by the agent (tool use).
    Retrieve { tool: String, query: String, results: u32 },
    /// Deterministic analyzer pass.
    Analyze { analyzer: String, candidates: u32 },
    /// Model call.
    ModelCall { provider: String, model: String, input_tokens: u64, output_tokens: u64, latency_ms: u64 },
    /// Free-form note.
    Note { message: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentEvent {
    pub task_id: TaskId,
    pub agent: AgentKind,
    pub at: DateTime<Utc>,
    pub step: AgentStep,
}

/// Structured output of one task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentResult {
    pub task_id: TaskId,
    pub agent: AgentKind,
    pub status: TaskStatus,
    pub findings: Vec<Finding>,
    /// Observations that are not findings but are useful to other agents
    /// (e.g. "function X is called from 14 handlers").
    pub notes: Vec<AgentNote>,
    pub steps: Vec<AgentEvent>,
    pub error: Option<String>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentNote {
    pub location: Option<CodeLocation>,
    pub text: String,
    pub evidence: Vec<Evidence>,
}

/// Live progress event streamed to the UI (SSE) for indexing and review runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum ProgressEvent {
    Stage { stage: String, message: String },
    TaskStarted { task_id: TaskId, agent: AgentKind, objective: String },
    TaskFinished { task_id: TaskId, agent: AgentKind, status: TaskStatus, findings: u32 },
    Log { level: String, message: String },
    Progress { done: u64, total: u64 },
    Completed { summary: String },
    Failed { error: String },
}
