//! `ReviewSink` that persists agent tasks/events and publishes progress, plus a
//! `TestExecutor` wrapper that records every sandbox run in `test_runs`.

use crate::{events, state::AppState};
use async_trait::async_trait;
use mantis_core::{
    AgentEvent, AgentResult, AgentTask, ProgressEvent, Result, ReviewSink, TestExecution, TestExecutor, TestSpec,
};
use std::sync::Arc;
use uuid::Uuid;

pub struct DbSink {
    pub state: AppState,
    pub review_id: Uuid,
    pub org_id: Uuid,
}

impl DbSink {
    async fn emit(&self, ev: ProgressEvent) {
        self.state.events.publish(&events::review_channel(self.review_id), Some(self.org_id), "review", self.review_id, &ev).await;
    }
}

fn log_err<T>(what: &str, r: Result<T>) {
    if let Err(e) = r {
        tracing::warn!(error = %e, "review sink: {what} failed");
    }
}

#[async_trait]
impl ReviewSink for DbSink {
    async fn task_planned(&self, task: &AgentTask) {
        log_err("insert task", self.state.db.insert_agent_task(self.review_id, task).await);
    }
    async fn task_started(&self, task: &AgentTask) {
        log_err("start task", self.state.db.mark_agent_task_started(self.review_id, task).await);
        self.emit(ProgressEvent::TaskStarted { task_id: task.id, agent: task.agent, objective: task.objective.clone() }).await;
    }
    async fn task_event(&self, event: &AgentEvent) {
        log_err("insert event", self.state.db.insert_agent_event(event).await);
    }
    async fn task_finished(&self, r: &AgentResult) {
        log_err("finish task", self.state.db.finish_agent_task(r).await);
        self.emit(ProgressEvent::TaskFinished { task_id: r.task_id, agent: r.agent, status: r.status, findings: r.findings.len() as u32 })
            .await;
    }
    async fn stage(&self, stage: &str, message: &str) {
        self.emit(ProgressEvent::Stage { stage: stage.into(), message: message.into() }).await;
    }
}

/// Records each sandbox execution as a `test_runs` row (blocked/failed included).
pub struct RecordingExecutor {
    pub inner: Arc<dyn TestExecutor>,
    pub state: AppState,
    pub review_id: Uuid,
    pub repo_id: Uuid,
}

#[async_trait]
impl TestExecutor for RecordingExecutor {
    async fn available(&self) -> bool {
        self.inner.available().await
    }
    async fn run(&self, spec: TestSpec) -> Result<TestExecution> {
        let generated = (!spec.files.is_empty())
            .then(|| spec.files.iter().map(|(p, c)| format!("// {p}\n{c}")).collect::<Vec<_>>().join("\n\n"));
        let row = self
            .state
            .db
            .create_test_run(
                Some(self.review_id),
                self.repo_id,
                spec.kind,
                &spec.image,
                &spec.command,
                generated.as_deref(),
                spec.finding_fingerprint.as_deref(),
            )
            .await;
        let result = self.inner.run(spec.clone()).await;
        if let Ok(row) = &row {
            let exec = match &result {
                Ok(x) => x.clone(),
                Err(e) => TestExecution {
                    outcome: mantis_core::TestOutcome::Error,
                    exit_code: None,
                    stdout: String::new(),
                    stderr: e.to_string(),
                    duration_ms: 0,
                    blocker: Some(e.to_string()),
                    image: spec.image.clone(),
                    command: spec.command.clone(),
                },
            };
            log_err("finish test run", self.state.db.finish_test_run(row.id, &exec).await);
        }
        result
    }
}
