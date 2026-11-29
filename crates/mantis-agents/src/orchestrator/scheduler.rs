//! DAG executor: ready tasks run in a `JoinSet` bounded by a semaphore, with
//! a per-attempt timeout, retries with backoff for retryable errors, child
//! cancellation tokens, dependency results passed as `prior`, and
//! `Skipped` propagation when a dependency did not succeed.

use crate::agents::{Agent, AgentInput, AgentOutput};
use crate::orchestrator::workspace::{ReviewWorkspace, TaskEmitter};
use futures::FutureExt;
use mantis_core::{AgentKind, AgentResult, AgentTask, MantisError, TaskId, TaskStatus};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

fn terminal(task: &AgentTask, status: TaskStatus, error: Option<String>) -> AgentResult {
    AgentResult { task_id: task.id, agent: task.agent, status, findings: vec![], notes: vec![], steps: vec![], error, duration_ms: 0 }
}

enum Attempt {
    Done(AgentOutput),
    Err(MantisError),
    TimedOut,
    Cancelled,
}

async fn run_task(
    ws: Arc<ReviewWorkspace>,
    agent: Arc<dyn Agent>,
    mut task: AgentTask,
    prior: Vec<AgentResult>,
    sem: Arc<Semaphore>,
    token: CancellationToken,
) -> AgentResult {
    let permit = tokio::select! {
        biased;
        _ = token.cancelled() => return terminal(&task, TaskStatus::Cancelled, Some("cancelled before start".into())),
        p = sem.acquire_owned() => p,
    };
    let _permit = match permit {
        Ok(p) => p,
        Err(_) => return terminal(&task, TaskStatus::Failed, Some("scheduler semaphore closed".into())),
    };
    let emitter = Arc::new(TaskEmitter::new(task.id, task.agent, ws.sink.clone()));
    ws.sink.task_started(&task).await;
    tracing::info!(objective = %task.objective, "task started");
    let started = Instant::now();
    let cfg = ws.config.clone();
    let (status, output, error) = loop {
        let input = AgentInput {
            task: task.clone(),
            ws: ws.clone(),
            prior: prior.clone(),
            tools: ws.tools(emitter.clone()),
            emitter: emitter.clone(),
            cancel: token.clone(),
        };
        let attempt = tokio::select! {
            biased;
            _ = token.cancelled() => Attempt::Cancelled,
            r = tokio::time::timeout(cfg.task_timeout, agent.investigate(input)) => match r {
                Ok(Ok(o)) => Attempt::Done(o),
                Ok(Err(MantisError::Cancelled)) => Attempt::Cancelled,
                Ok(Err(e)) => Attempt::Err(e),
                Err(_) => Attempt::TimedOut,
            },
        };
        match attempt {
            Attempt::Done(o) => break (TaskStatus::Succeeded, o, None),
            Attempt::Cancelled => break (TaskStatus::Cancelled, AgentOutput::default(), Some("cancelled".into())),
            Attempt::TimedOut => {
                break (TaskStatus::TimedOut, AgentOutput::default(), Some(format!("timed out after {:?}", cfg.task_timeout)))
            }
            Attempt::Err(e) if e.is_retryable() && task.attempt < cfg.max_retries => {
                let delay = Duration::from_millis(200u64 << task.attempt.min(6));
                emitter.note(format!("attempt {} failed with retryable error: {e}; retrying in {delay:?}", task.attempt + 1)).await;
                tracing::warn!(error = %e, attempt = task.attempt, "retrying task");
                tokio::select! {
                    _ = token.cancelled() => break (TaskStatus::Cancelled, AgentOutput::default(), Some("cancelled during backoff".into())),
                    _ = tokio::time::sleep(delay) => {}
                }
                task.attempt += 1;
            }
            Attempt::Err(e) => break (TaskStatus::Failed, AgentOutput::default(), Some(e.to_string())),
        }
    };
    // A slow or failing model must never erase deterministic findings: recover the
    // static candidates the agent stashed before its model step, labelled as unjudged.
    let mut output = output;
    if matches!(status, TaskStatus::TimedOut | TaskStatus::Failed) {
        let recovered = ws.take_provisional(task.id);
        if !recovered.is_empty() {
            let why = error.clone().unwrap_or_default();
            emitter.note(format!("recovered {} static finding(s) after the task ended early ({why})", recovered.len())).await;
            output.findings = recovered
                .into_iter()
                .map(|mut f| {
                    f.body.push_str(&format!(
                        "\n\n_Not model-reviewed: this agent's model step did not complete ({why}); reported from deterministic analysis._"
                    ));
                    f
                })
                .collect();
        }
    }
    if status == TaskStatus::Succeeded {
        for n in &output.notes {
            ws.blackboard.post(task.agent, task.id, n.clone());
        }
    }
    let result = AgentResult {
        task_id: task.id,
        agent: task.agent,
        status,
        findings: output.findings,
        notes: output.notes,
        steps: emitter.steps(),
        error,
        duration_ms: started.elapsed().as_millis() as u64,
    };
    tracing::info!(status = ?result.status, findings = result.findings.len(), duration_ms = result.duration_ms, "task finished");
    ws.sink.task_finished(&result).await;
    result
}

/// Execute the DAG. Always returns one result per task, in planning order.
pub async fn execute(
    ws: Arc<ReviewWorkspace>,
    agents: &[Arc<dyn Agent>],
    tasks: Vec<AgentTask>,
    cancel: CancellationToken,
) -> Vec<AgentResult> {
    let by_kind: HashMap<AgentKind, Arc<dyn Agent>> = agents.iter().map(|a| (a.kind(), a.clone())).collect();
    let sem = Arc::new(Semaphore::new(ws.config.max_parallel_tasks.max(1)));
    let order: Vec<TaskId> = tasks.iter().map(|t| t.id).collect();
    let mut pending: Vec<AgentTask> = tasks;
    let mut status: HashMap<TaskId, TaskStatus> = HashMap::new();
    let mut results: HashMap<TaskId, AgentResult> = HashMap::new();
    let mut running: JoinSet<(TaskId, AgentKind, std::thread::Result<AgentResult>)> = JoinSet::new();
    let mut running_ids = 0usize;

    loop {
        // Cancellation: nothing new starts; pending tasks are cancelled.
        if cancel.is_cancelled() {
            for t in pending.drain(..) {
                let r = terminal(&t, TaskStatus::Cancelled, Some("review cancelled".into()));
                ws.sink.task_finished(&r).await;
                status.insert(t.id, TaskStatus::Cancelled);
                results.insert(t.id, r);
            }
        }
        // Skip propagation (iterate to a fixed point).
        loop {
            let mut changed = false;
            let mut keep = vec![];
            for t in pending.drain(..) {
                // Run with partial input when at least one dependency succeeded (e.g. runtime
                // verification still checks Logic's findings when Security timed out); skip
                // only when every dependency has finished without succeeding.
                let all_deps_done = !t.depends_on.is_empty() && t.depends_on.iter().all(|d| status.get(d).is_some_and(|s| s.is_terminal()));
                let any_ok = t.depends_on.iter().any(|d| status.get(d) == Some(&TaskStatus::Succeeded));
                let failed_dep = if all_deps_done && !any_ok { t.depends_on.first() } else { None };
                if let Some(d) = failed_dep {
                    let r = terminal(&t, TaskStatus::Skipped, Some(format!("dependency {d} did not succeed ({:?})", status[d])));
                    ws.sink.task_finished(&r).await;
                    status.insert(t.id, TaskStatus::Skipped);
                    results.insert(t.id, r);
                    changed = true;
                } else {
                    keep.push(t);
                }
            }
            pending = keep;
            if !changed {
                break;
            }
        }
        // Spawn ready tasks.
        let mut keep = vec![];
        for t in pending.drain(..) {
            let ready = t.depends_on.iter().all(|d| status.get(d).is_some_and(|s| s.is_terminal()))
                && (t.depends_on.is_empty() || t.depends_on.iter().any(|d| status.get(d) == Some(&TaskStatus::Succeeded)));
            if !ready {
                keep.push(t);
                continue;
            }
            let Some(agent) = by_kind.get(&t.agent).cloned() else {
                let r = terminal(&t, TaskStatus::Skipped, Some("agent not available".into()));
                status.insert(t.id, TaskStatus::Skipped);
                results.insert(t.id, r);
                continue;
            };
            let prior: Vec<AgentResult> = t.depends_on.iter().filter_map(|d| results.get(d).cloned()).collect();
            status.insert(t.id, TaskStatus::Running);
            let span = tracing::info_span!("agent_task", run_id = %ws.run_id, task_id = %t.id, agent = t.agent.as_str());
            let (tid, kind) = (t.id, t.agent);
            let fut = run_task(ws.clone(), agent, t, prior, sem.clone(), cancel.child_token()).instrument(span);
            running.spawn(async move { (tid, kind, std::panic::AssertUnwindSafe(fut).catch_unwind().await) });
            running_ids += 1;
        }
        pending = keep;

        if running_ids == 0 {
            // Anything still pending has unsatisfiable dependencies (cycle / unknown ids).
            for t in pending.drain(..) {
                let r = terminal(&t, TaskStatus::Skipped, Some("unsatisfiable dependencies".into()));
                ws.sink.task_finished(&r).await;
                status.insert(t.id, TaskStatus::Skipped);
                results.insert(t.id, r);
            }
            break;
        }
        match running.join_next().await {
            Some(Ok((tid, kind, res))) => {
                running_ids -= 1;
                let r = res.unwrap_or_else(|p| {
                    let msg =
                        p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                    tracing::error!(task_id = %tid, "agent task panicked: {msg}");
                    AgentResult {
                        task_id: tid,
                        agent: kind,
                        status: TaskStatus::Failed,
                        findings: vec![],
                        notes: vec![],
                        steps: vec![],
                        error: Some(format!("agent panicked: {msg}")),
                        duration_ms: 0,
                    }
                });
                status.insert(r.task_id, r.status);
                results.insert(r.task_id, r);
            }
            Some(Err(join_err)) => {
                running_ids -= 1;
                tracing::error!(error = %join_err, "agent task join error");
            }
            None => running_ids = 0,
        }
    }
    order.into_iter().filter_map(|id| results.remove(&id)).collect()
}
