//! Review orchestration: analyze the change, plan a task DAG across the
//! enabled agents, execute it with bounded parallelism, then aggregate.

pub mod analysis;
pub mod planner;
pub mod scheduler;
pub mod workspace;

use crate::agents::{default_agents, Agent};
use crate::review_engine;
use mantis_ai::{Budget, CallLog, ModelCallRecord, ProviderRouter};
use mantis_core::{AgentResult, AgentTask, CodeContext, Result, ReviewId, ReviewOutcome, ReviewRequest, ReviewSink, TestExecutor};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use tracing::Instrument;
use workspace::{BlackboardEntry, ReviewWorkspace, Verification};

#[derive(Debug, Clone, PartialEq)]
pub struct OrchestratorConfig {
    /// Global cap on concurrently running agent tasks.
    pub max_parallel_tasks: usize,
    /// Wall-clock limit per task attempt.
    pub task_timeout: Duration,
    /// Retries per task for retryable errors.
    pub max_retries: u32,
    pub max_files_per_task: usize,
    /// Graph depth for dependents of changed symbols.
    pub dependents_depth: u32,
    /// Max model tokens (input + output) for the whole review; 0 = unlimited.
    pub token_budget: u64,
}

impl Default for OrchestratorConfig {
    fn default() -> Self {
        Self {
            max_parallel_tasks: 6,
            task_timeout: Duration::from_secs(300),
            max_retries: 2,
            max_files_per_task: 8,
            dependents_depth: 2,
            token_budget: 400_000,
        }
    }
}

/// Everything a review run produced, including observability data that
/// `ReviewOutcome` has no field for.
#[derive(Debug, Clone)]
pub struct ReviewReport {
    pub run_id: ReviewId,
    pub outcome: ReviewOutcome,
    pub tasks: Vec<AgentTask>,
    pub task_results: Vec<AgentResult>,
    pub model_calls: Vec<ModelCallRecord>,
    pub verifications: Vec<Verification>,
    /// `previous_fingerprints` not reported by this run (treat as resolved).
    pub resolved_fingerprints: Vec<String>,
    /// `previous_fingerprints` still present in this run.
    pub still_open_fingerprints: Vec<String>,
    /// `provider:model` labels that served model calls.
    pub providers: Vec<String>,
    /// True when any model call was served by the mock provider.
    pub is_mock: bool,
    pub cancelled: bool,
    pub blackboard: Vec<BlackboardEntry>,
    pub retrieval_cache_hits: u64,
}

pub struct Orchestrator {
    router: Arc<ProviderRouter>,
    executor: Option<Arc<dyn TestExecutor>>,
    cfg: OrchestratorConfig,
    agents: Vec<Arc<dyn Agent>>,
}

impl Orchestrator {
    pub fn new(router: Arc<ProviderRouter>, executor: Option<Arc<dyn TestExecutor>>, cfg: OrchestratorConfig) -> Self {
        Self { router, executor, cfg, agents: default_agents() }
    }

    /// Replace the agent set (custom agents, tests). Agents are still filtered by `enabled_agents`.
    pub fn with_agents(mut self, agents: Vec<Arc<dyn Agent>>) -> Self {
        self.agents = agents;
        self
    }

    pub fn config(&self) -> &OrchestratorConfig {
        &self.cfg
    }

    pub async fn run(
        &self,
        ctx: Arc<dyn CodeContext>,
        req: Arc<ReviewRequest>,
        sink: Arc<dyn ReviewSink>,
        cancel: CancellationToken,
        sandbox_workdir: Option<PathBuf>,
    ) -> Result<ReviewOutcome> {
        Ok(self.run_detailed(ctx, req, sink, cancel, sandbox_workdir).await?.outcome)
    }

    pub async fn run_detailed(
        &self,
        ctx: Arc<dyn CodeContext>,
        req: Arc<ReviewRequest>,
        sink: Arc<dyn ReviewSink>,
        cancel: CancellationToken,
        sandbox_workdir: Option<PathBuf>,
    ) -> Result<ReviewReport> {
        let run_id = ReviewId::new();
        let span = tracing::info_span!("review", run_id = %run_id, revision = %ctx.revision(), files = req.changes.files.len());
        self.run_inner(run_id, ctx, req, sink, cancel, sandbox_workdir).instrument(span).await
    }

    async fn run_inner(
        &self,
        run_id: ReviewId,
        ctx: Arc<dyn CodeContext>,
        req: Arc<ReviewRequest>,
        sink: Arc<dyn ReviewSink>,
        cancel: CancellationToken,
        sandbox_workdir: Option<PathBuf>,
    ) -> Result<ReviewReport> {
        let started = Instant::now();
        sink.stage("analyze", &format!("analyzing {} changed file(s)", req.changes.files.len())).await;
        let analysis = analysis::analyze(ctx.as_ref(), &req, self.cfg.dependents_depth).await?;
        tracing::info!(
            files = analysis.files.len(),
            ignored = analysis.ignored_files.len(),
            changed_symbols = analysis.changed_symbols.len(),
            "change analysis done"
        );

        let ws = Arc::new(ReviewWorkspace {
            run_id,
            request: req.clone(),
            ctx,
            router: self.router.clone(),
            budget: Arc::new(Budget::new(self.cfg.token_budget)),
            call_log: Arc::new(CallLog::new()),
            sink: sink.clone(),
            analysis,
            blackboard: Default::default(),
            cache: Default::default(),
            verifications: Default::default(),
            executor: self.executor.clone(),
            sandbox_workdir,
            config: self.cfg.clone(),
            provisional: Default::default(),
        });

        let enabled: Vec<Arc<dyn Agent>> = self.agents.iter().filter(|a| req.config.enabled_agents.contains(&a.kind())).cloned().collect();
        let tasks = planner::plan(&ws, &enabled);
        sink.stage("plan", &format!("planned {} task(s) across {} agent(s)", tasks.len(), enabled.len())).await;
        for t in &tasks {
            sink.task_planned(t).await;
        }

        sink.stage("execute", "running agents").await;
        let results = scheduler::execute(ws.clone(), &enabled, tasks.clone(), cancel.clone()).await;

        let cancelled = cancel.is_cancelled();
        sink.stage("aggregate", "merging, validating and summarizing findings").await;
        let agg = review_engine::aggregate(&ws, &results, cancelled).await;
        let mut outcome = agg.outcome;

        let calls = ws.call_log.records();
        let s = &mut outcome.stats;
        s.agent_tasks = results.len() as u32;
        s.tasks_failed =
            results.iter().filter(|r| matches!(r.status, mantis_core::TaskStatus::Failed | mantis_core::TaskStatus::TimedOut)).count()
                as u32;
        s.llm_requests = calls.len() as u32;
        s.llm_failed = calls.iter().filter(|c| !c.ok).count() as u32;
        if s.llm_failed > 0 || s.tasks_failed > 0 {
            // Never let a review that lost part of its analysis look like a full review.
            let mut parts = vec![];
            if s.llm_failed > 0 {
                parts.push(format!("{} of {} model call(s) failed after retries and fallbacks", s.llm_failed, s.llm_requests));
            }
            if s.tasks_failed > 0 {
                parts.push(format!(
                    "{} of {} agent task(s) timed out or failed (their static findings were kept, unjudged)",
                    s.tasks_failed, s.agent_tasks
                ));
            }
            let notice = format!(
                "> **Analysis degraded:** {}. Affected steps used MANTIS's deterministic analysis only; check provider configuration, quotas and connectivity.\n\n",
                parts.join("; ")
            );
            outcome.summary = format!("{notice}{}", outcome.summary);
        }
        // Missing tests (summary mode): one "Test coverage" line instead of comments.
        let coverage: Vec<String> = results
            .iter()
            .filter(|r| r.agent == mantis_core::AgentKind::Testing)
            .flat_map(|r| r.notes.iter())
            .filter_map(|n| n.text.strip_prefix(mantis_core::TEST_COVERAGE_NOTE).map(str::to_string))
            .collect();
        if !coverage.is_empty() {
            outcome.summary.push_str(&format!(
                "\n\n**Test coverage:** changed code without related tests — {}.",
                coverage.iter().take(8).cloned().collect::<Vec<_>>().join("; ")
            ));
            if coverage.len() > 8 {
                outcome.summary.push_str(&format!(" (and {} more files)", coverage.len() - 8));
            }
        }
        s.input_tokens = calls.iter().map(|c| c.input_tokens).sum();
        s.output_tokens = calls.iter().map(|c| c.output_tokens).sum();
        s.files_reviewed = ws.analysis.files.len() as u32;
        s.duration_ms = started.elapsed().as_millis() as u64;

        let mut providers: Vec<String> = calls.iter().filter(|c| c.ok).map(|c| format!("{}:{}", c.provider, c.model)).collect();
        providers.sort();
        providers.dedup();
        let is_mock = calls.iter().any(|c| c.is_mock);
        sink.stage(
            "done",
            &format!("{} finding(s), {} rejected, merge score {}", outcome.findings.len(), outcome.rejected.len(), outcome.merge_score.0),
        )
        .await;
        tracing::info!(
            findings = outcome.findings.len(),
            rejected = outcome.rejected.len(),
            llm_requests = s.llm_requests,
            is_mock,
            cancelled,
            "review finished"
        );

        Ok(ReviewReport {
            run_id,
            outcome,
            tasks,
            task_results: results,
            model_calls: calls,
            verifications: ws.verifications(),
            resolved_fingerprints: agg.resolved_fingerprints,
            still_open_fingerprints: agg.still_open_fingerprints,
            providers,
            is_mock,
            cancelled,
            blackboard: ws.blackboard.entries(),
            retrieval_cache_hits: ws.cache.hits(),
        })
    }
}
