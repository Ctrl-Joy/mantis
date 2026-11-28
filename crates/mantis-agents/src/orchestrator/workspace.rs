//! Shared state of one review run: request, code context, change analysis,
//! a blackboard of notes agents publish for each other, a retrieval cache
//! (identical tool calls are served once), the token budget, the model call
//! log and the event emitter.

use crate::orchestrator::{analysis::ChangeAnalysis, OrchestratorConfig};
use mantis_ai::{Budget, CallLog, ProviderRouter, RoleClient};
use mantis_core::{
    AgentEvent, AgentKind, AgentNote, AgentStep, CodeContext, Evidence, ImpactedSymbol, LineRange, Result, ReviewId,
    ReviewRequest, ReviewSink, SearchHit, Symbol, TaskId, TestExecutor, TestOutcome,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Runtime verification outcome for a finding (produced by the Testing agent,
/// consumed by conflict resolution).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verification {
    pub fingerprint: String,
    pub outcome: TestOutcome,
    pub evidence: Option<Evidence>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlackboardEntry {
    pub agent: AgentKind,
    pub task_id: TaskId,
    pub note: AgentNote,
}

/// Notes agents publish for other agents (e.g. "fn X is called from 14 handlers").
#[derive(Debug, Default)]
pub struct Blackboard {
    entries: Mutex<Vec<BlackboardEntry>>,
}

impl Blackboard {
    pub fn post(&self, agent: AgentKind, task_id: TaskId, note: AgentNote) {
        if let Ok(mut g) = self.entries.lock() {
            g.push(BlackboardEntry { agent, task_id, note });
        }
    }
    pub fn entries(&self) -> Vec<BlackboardEntry> {
        self.entries.lock().map(|g| g.clone()).unwrap_or_default()
    }
    pub fn by_agent(&self, agent: AgentKind) -> Vec<AgentNote> {
        self.entries().into_iter().filter(|e| e.agent == agent).map(|e| e.note).collect()
    }
}

/// Dedupes identical retrieval calls across all agents of a review.
#[derive(Debug, Default)]
pub struct RetrievalCache {
    map: Mutex<HashMap<String, serde_json::Value>>,
    hits: AtomicU64,
    misses: AtomicU64,
}

impl RetrievalCache {
    pub fn hits(&self) -> u64 {
        self.hits.load(Ordering::Relaxed)
    }
    pub fn misses(&self) -> u64 {
        self.misses.load(Ordering::Relaxed)
    }
    fn get(&self, key: &str) -> Option<serde_json::Value> {
        let v = self.map.lock().ok()?.get(key).cloned();
        if v.is_some() {
            self.hits.fetch_add(1, Ordering::Relaxed);
        }
        v
    }
    fn put(&self, key: String, v: serde_json::Value) {
        self.misses.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut g) = self.map.lock() {
            g.insert(key, v);
        }
    }
}

/// Per-task event emitter: every step is recorded on the task and streamed to the sink.
pub struct TaskEmitter {
    pub task_id: TaskId,
    pub agent: AgentKind,
    sink: Arc<dyn ReviewSink>,
    steps: Mutex<Vec<AgentEvent>>,
}

impl TaskEmitter {
    pub fn new(task_id: TaskId, agent: AgentKind, sink: Arc<dyn ReviewSink>) -> Self {
        Self { task_id, agent, sink, steps: Mutex::new(Vec::new()) }
    }
    pub async fn emit(&self, step: AgentStep) {
        let ev = AgentEvent { task_id: self.task_id, agent: self.agent, at: chrono::Utc::now(), step };
        tracing::debug!(task_id = %self.task_id, agent = self.agent.as_str(), step = ?ev.step, "agent step");
        if let Ok(mut g) = self.steps.lock() {
            g.push(ev.clone());
        }
        self.sink.task_event(&ev).await;
    }
    pub async fn note(&self, message: impl Into<String>) {
        self.emit(AgentStep::Note { message: message.into() }).await;
    }
    pub fn steps(&self) -> Vec<AgentEvent> {
        self.steps.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

pub struct ReviewWorkspace {
    pub run_id: ReviewId,
    pub request: Arc<ReviewRequest>,
    pub ctx: Arc<dyn CodeContext>,
    pub router: Arc<ProviderRouter>,
    pub budget: Arc<Budget>,
    pub call_log: Arc<CallLog>,
    pub sink: Arc<dyn ReviewSink>,
    pub analysis: ChangeAnalysis,
    pub blackboard: Blackboard,
    pub cache: Arc<RetrievalCache>,
    pub verifications: Mutex<Vec<Verification>>,
    pub executor: Option<Arc<dyn TestExecutor>>,
    pub sandbox_workdir: Option<PathBuf>,
    pub config: OrchestratorConfig,
    /// Static candidates per task, stashed before model steps so they can be
    /// recovered if the task times out or fails.
    pub provisional: Mutex<std::collections::HashMap<mantis_core::TaskId, Vec<mantis_core::Finding>>>,
}

impl ReviewWorkspace {
    pub fn stash_provisional(&self, task: mantis_core::TaskId, findings: &[mantis_core::Finding]) {
        if let Ok(mut g) = self.provisional.lock() {
            g.entry(task).or_default().extend(findings.iter().cloned());
        }
    }
    pub fn take_provisional(&self, task: mantis_core::TaskId) -> Vec<mantis_core::Finding> {
        self.provisional.lock().ok().and_then(|mut g| g.remove(&task)).unwrap_or_default()
    }
    /// Role client bound to this review's budget and call log.
    pub fn client(&self, role: &str) -> RoleClient {
        self.router.client(role).with_budget(self.budget.clone()).with_log(self.call_log.clone())
    }
    pub fn tools(&self, emitter: Arc<TaskEmitter>) -> Tools {
        Tools { ctx: self.ctx.clone(), cache: self.cache.clone(), emitter }
    }
    pub fn add_verification(&self, v: Verification) {
        if let Ok(mut g) = self.verifications.lock() {
            g.push(v);
        }
    }
    pub fn verifications(&self) -> Vec<Verification> {
        self.verifications.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

/// Retrieval tools for agents: thin wrappers over `CodeContext` that log an
/// `AgentStep::Retrieve` for every call and share a per-review cache.
#[derive(Clone)]
pub struct Tools {
    ctx: Arc<dyn CodeContext>,
    cache: Arc<RetrievalCache>,
    emitter: Arc<TaskEmitter>,
}

trait Countable {
    fn count(&self) -> u32;
}
impl<T> Countable for Vec<T> {
    fn count(&self) -> u32 {
        self.len() as u32
    }
}
impl<T> Countable for Option<T> {
    fn count(&self) -> u32 {
        self.is_some() as u32
    }
}
impl Countable for ImpactedSymbol {
    fn count(&self) -> u32 {
        self.dependents.len() as u32
    }
}

impl Tools {
    pub fn ctx(&self) -> &Arc<dyn CodeContext> {
        &self.ctx
    }

    async fn cached<T, F>(&self, tool: &str, query: String, f: F) -> Result<T>
    where
        T: Serialize + DeserializeOwned + Countable,
        F: std::future::Future<Output = Result<T>>,
    {
        let key = format!("{tool}\u{1f}{query}");
        if let Some(v) = self.cache.get(&key) {
            if let Ok(t) = serde_json::from_value::<T>(v) {
                self.emitter.emit(AgentStep::Retrieve { tool: format!("{tool} (cached)"), query, results: t.count() }).await;
                return Ok(t);
            }
        }
        let t = f.await?;
        if let Ok(v) = serde_json::to_value(&t) {
            self.cache.put(key, v);
        }
        self.emitter.emit(AgentStep::Retrieve { tool: tool.to_string(), query, results: t.count() }).await;
        Ok(t)
    }

    pub async fn read_file(&self, path: &str) -> Result<Option<String>> {
        self.cached("read_file", path.to_string(), self.ctx.read_file(path)).await
    }
    pub async fn read_base_file(&self, path: &str) -> Result<Option<String>> {
        self.cached("read_base_file", path.to_string(), self.ctx.read_base_file(path)).await
    }
    pub async fn read_lines(&self, path: &str, lines: LineRange) -> Result<Option<String>> {
        self.cached("read_lines", format!("{path}:{}-{}", lines.start, lines.end), self.ctx.read_lines(path, lines)).await
    }
    pub async fn symbols_in_file(&self, path: &str) -> Result<Vec<Symbol>> {
        self.cached("symbols_in_file", path.to_string(), self.ctx.symbols_in_file(path)).await
    }
    pub async fn find_symbols(&self, name: &str, limit: usize) -> Result<Vec<Symbol>> {
        self.cached("find_symbols", format!("{name}#{limit}"), self.ctx.find_symbols(name, limit)).await
    }
    pub async fn dependents(&self, symbol_id: &str, depth: u32) -> Result<ImpactedSymbol> {
        self.cached("dependents", format!("{symbol_id}@{depth}"), self.ctx.dependents(symbol_id, depth)).await
    }
    pub async fn callees(&self, symbol_id: &str) -> Result<Vec<Symbol>> {
        self.cached("callees", symbol_id.to_string(), self.ctx.callees(symbol_id)).await
    }
    pub async fn importers(&self, path: &str) -> Result<Vec<String>> {
        self.cached("importers", path.to_string(), self.ctx.importers(path)).await
    }
    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        self.cached("search", format!("{query}#{limit}"), self.ctx.search(query, limit)).await
    }
    pub async fn related_tests(&self, path: &str) -> Result<Vec<String>> {
        self.cached("related_tests", path.to_string(), self.ctx.related_tests(path)).await
    }
}
