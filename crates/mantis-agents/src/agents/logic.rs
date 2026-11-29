//! **Logic & Correctness agent.** Responsibility: wrong conditions,
//! null/None/undefined handling, error handling, off-by-one, state bugs,
//! edge cases, plus concurrency/resource hazards (locks across await,
//! leaked handles, unmanaged goroutines).
//!
//! Context expansion: the changed hunks, the full enclosing function of every
//! added line, and the signatures of the changed functions' callees (to judge
//! nullability/fallibility of what is called). For high fan-in changed
//! symbols a dedicated symbol task also reads the dependents' call sites.
//! Model role: `logic` (judge + investigate).

use super::{common, Agent, AgentInput, AgentOutput, TaskSpec};
use crate::bug_detection::{concurrency, logic, FileView};
use crate::orchestrator::analysis::SymbolChange;
use crate::orchestrator::workspace::ReviewWorkspace;
use async_trait::async_trait;
use mantis_core::{AgentKind, AgentNote, AgentStep, Evidence, Language, LineRange, Result, SymbolKind, TaskScope};
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::{BTreeSet, HashSet};

pub struct LogicAgent;

const RESPONSIBILITY: &str = "wrong conditions, null/None/undefined handling, error handling, off-by-one errors, state bugs, edge cases, concurrency hazards and resource leaks.";
const HIGH_FAN_IN: usize = 3;

static CALL: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:^|[^\w$])([A-Za-z_$][\w$]*)\s*\(").unwrap());

/// Names called on added lines that resolve (in the code context) only to async functions.
async fn async_callees(input: &AgentInput, view: &FileView<'_>) -> HashSet<String> {
    let mut names = BTreeSet::new();
    for (_, l) in view.added_code() {
        for c in CALL.captures_iter(&crate::util::mask_strings(l)) {
            let n = c[1].to_string();
            if !matches!(
                n.as_str(),
                "if" | "for" | "while" | "switch" | "return" | "await" | "function" | "catch" | "print" | "len" | "super" | "require"
            ) {
                names.insert(n);
            }
        }
    }
    let mut out = HashSet::new();
    for name in names.into_iter().take(40) {
        let local: Vec<_> = view
            .symbols
            .iter()
            .filter(|s| s.name == name && matches!(s.kind, SymbolKind::Function | SymbolKind::Method))
            .cloned()
            .collect();
        let found = if local.is_empty() { input.tools.find_symbols(&name, 5).await.unwrap_or_default() } else { local };
        let fns: Vec<_> = found.iter().filter(|s| matches!(s.kind, SymbolKind::Function | SymbolKind::Method)).collect();
        if !fns.is_empty()
            && fns.iter().all(|s| {
                s.signature
                    .as_deref()
                    .is_some_and(|sig| sig.trim_start().starts_with("async ") || sig.contains(" async ") || sig.starts_with("export async"))
            })
        {
            out.insert(name);
        }
    }
    out
}

#[async_trait]
impl Agent for LogicAgent {
    fn kind(&self) -> AgentKind {
        AgentKind::Logic
    }

    fn plan(&self, ws: &ReviewWorkspace) -> Vec<TaskSpec> {
        let mut specs = common::file_group_specs(ws, AgentKind::Logic, "Check logic, error handling and edge cases", 80, |f| f.is_code());
        let mut hot: Vec<_> = ws
            .analysis
            .changed_symbols
            .iter()
            .filter(|c| c.change == SymbolChange::Modified && c.is_callable() && c.dependents.len() >= HIGH_FAN_IN)
            .collect();
        hot.sort_by_key(|c| std::cmp::Reverse(c.dependents.len()));
        for cs in hot.into_iter().take(5) {
            specs.push(TaskSpec::new(
                format!("logic:symbol:{}", cs.symbol.id),
                TaskScope::Symbol { symbol_id: cs.symbol.id.clone() },
                format!("Check `{}` against its {} callers", cs.symbol.name, cs.dependents.len()),
                70,
            ));
        }
        specs
    }

    async fn investigate(&self, input: AgentInput) -> Result<AgentOutput> {
        let ws = input.ws.clone();
        let files = common::scope_files(&ws, &input.task.scope);
        match &input.task.scope {
            TaskScope::Symbol { symbol_id } => {
                let Some(cs) = ws.analysis.changed_symbols.iter().find(|c| &c.symbol.id == symbol_id) else {
                    return Ok(AgentOutput::default());
                };
                let mut context = common::scoped_context(&input, &files).await;
                context.push_str(&format!("\n## Callers of `{}`\n", cs.symbol.name));
                let mut notes = vec![];
                for e in cs.dependent_edges.iter().take(12) {
                    if let Some(site) = &e.site {
                        let r = LineRange::new(site.lines.start.saturating_sub(2).max(1), site.lines.end + 2);
                        if let Ok(Some(t)) = input.tools.read_lines(&site.path, r).await {
                            context.push_str(&format!("\n-- {} ({}:{}) --\n{}\n", e.from, site.path, site.lines.start, t));
                        }
                    }
                }
                notes.push(AgentNote {
                    location: Some(cs.symbol.location.clone()),
                    text: format!(
                        "`{}` (changed) has {} dependents; behaviour changes propagate to them",
                        cs.symbol.name,
                        cs.dependents.len()
                    ),
                    evidence: cs
                        .dependents
                        .iter()
                        .take(10)
                        .map(|d| Evidence::Relationship { from: d.id.clone(), to: cs.symbol.id.clone(), relation: "depends on".into() })
                        .collect(),
                });
                let found = common::investigate(
                    &input,
                    "logic",
                    RESPONSIBILITY,
                    &files,
                    &context,
                    &[],
                    "Focus on whether the change breaks assumptions of the callers shown.\n",
                )
                .await?;
                Ok(AgentOutput { findings: found, notes })
            }
            _ => {
                let mut analyzers = logic::analyzers();
                analyzers.extend(concurrency::analyzers());
                let mut findings = common::run_static(&input, &files, &analyzers, |_| false).await;
                // missing-await needs the code context (async declarations elsewhere).
                let mut n_await = 0;
                for fc in files.iter().filter(|f| {
                    f.head.is_some() && matches!(f.language, Language::JavaScript | Language::TypeScript | Language::Tsx | Language::Python)
                }) {
                    let view = FileView::from_change(fc);
                    let names = async_callees(&input, &view).await;
                    let cands = logic::missing_await(&view, &names);
                    n_await += cands.len();
                    findings.extend(cands.into_iter().map(|c| c.into_finding(AgentKind::Logic)));
                }
                input.emitter.emit(AgentStep::Analyze { analyzer: "missing_await".into(), candidates: n_await as u32 }).await;

                let mut context = common::scoped_context(&input, &files).await;
                // Callee signatures of changed functions in scope.
                let mut sigs = BTreeSet::new();
                for cs in ws
                    .analysis
                    .changed_symbols
                    .iter()
                    .filter(|c| {
                        c.change != SymbolChange::Removed && c.is_callable() && files.iter().any(|f| f.path == c.symbol.location.path)
                    })
                    .take(15)
                {
                    for callee in input.tools.callees(&cs.symbol.id).await.unwrap_or_default().into_iter().take(10) {
                        if let Some(sig) = callee.signature {
                            sigs.insert(format!("{} ({}): {}", callee.name, callee.location.path, sig));
                        }
                    }
                }
                if !sigs.is_empty() {
                    context.push_str("\n## Signatures of called functions\n");
                    for s in sigs {
                        context.push_str(&format!("- {s}\n"));
                    }
                }
                let judged = common::judge(&input, "logic", RESPONSIBILITY, findings, &context).await?;
                let extra = common::investigate(&input, "logic", RESPONSIBILITY, &files, &context, &judged, "").await?;
                let mut all = judged;
                all.extend(extra);
                Ok(AgentOutput { findings: all, notes: vec![] })
            }
        }
    }
}
