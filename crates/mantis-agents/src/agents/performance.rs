//! **Performance agent.** Responsibility: N+1 queries, blocking work inside
//! async code, unbounded growth (channels/queues).
//!
//! Context expansion: for each candidate, the dependents of the enclosing
//! function (is this a hot path called from many places?) — recorded as
//! relationship evidence. Model role: `performance` (judge).

use super::{common, Agent, AgentInput, AgentOutput, TaskSpec};
use crate::bug_detection::performance;
use crate::orchestrator::workspace::ReviewWorkspace;
use async_trait::async_trait;
use mantis_core::{AgentKind, Evidence, Result, SymbolKind};

pub struct PerformanceAgent;

const RESPONSIBILITY: &str =
    "N+1 queries, queries or awaits inside loops, blocking calls inside async code, unbounded growth and needless quadratic work.";

#[async_trait]
impl Agent for PerformanceAgent {
    fn kind(&self) -> AgentKind {
        AgentKind::Performance
    }

    fn plan(&self, ws: &ReviewWorkspace) -> Vec<TaskSpec> {
        common::file_group_specs(ws, AgentKind::Performance, "Look for performance problems", 50, |f| f.is_code() && !f.is_test)
    }

    async fn investigate(&self, input: AgentInput) -> Result<AgentOutput> {
        let ws = input.ws.clone();
        let files = common::scope_files(&ws, &input.task.scope);
        let mut findings = common::run_static(&input, &files, &performance::analyzers(), |f| f.is_test).await;
        for f in findings.iter_mut() {
            let Some(fc) = ws.analysis.file(&f.location.path) else { continue };
            let enclosing = fc
                .symbols
                .iter()
                .filter(|s| {
                    matches!(s.kind, SymbolKind::Function | SymbolKind::Method) && s.location.lines.contains(f.location.lines.start)
                })
                .min_by_key(|s| s.location.lines.len())
                .cloned();
            if let Some(sym) = enclosing {
                if let Ok(imp) = input.tools.dependents(&sym.id, 1).await {
                    if !imp.dependents.is_empty() {
                        f.evidence.push(Evidence::Relationship {
                            from: sym.id.clone(),
                            to: format!("{} caller(s)", imp.dependents.len()),
                            relation: "is called by".into(),
                        });
                        if imp.dependents.len() >= 3 {
                            f.body.push_str(&format!(
                                " `{}` is called from {} places, so the cost multiplies.",
                                sym.name,
                                imp.dependents.len()
                            ));
                        }
                    }
                }
            }
        }
        let context = common::scoped_context(&input, &files).await;
        let judged = common::judge(&input, "performance", RESPONSIBILITY, findings, &context).await?;
        Ok(AgentOutput { findings: judged, notes: vec![] })
    }
}
