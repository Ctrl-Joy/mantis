//! **Regression agent.** Responsibility: changes that break dependents —
//! signature/arity changes whose call sites still use the old shape, and
//! removed exported symbols that are still referenced.
//!
//! Context expansion: dependents (graph walk, `dependents_depth`) of each
//! changed public symbol with the code at every call site; for removed
//! symbols, a repository search for remaining references. Evidence is a
//! `Relationship` (caller → changed symbol) plus `Code` at the call site.
//! Model role: `regression` (judge + investigate).

use super::{common, Agent, AgentInput, AgentOutput, TaskSpec};
use crate::bug_detection::new_finding;
use crate::orchestrator::analysis::{definition_on_line, ChangedSymbol, SymbolChange};
use crate::orchestrator::workspace::ReviewWorkspace;
use crate::util::{call_arg_count, find_word};
use async_trait::async_trait;
use mantis_core::{
    AgentKind, AgentNote, AgentStep, CodeLocation, EdgeKind, Evidence, Finding, FindingCategory, FindingSource, Language, LineRange,
    Result, Severity, SymbolKind, TaskScope,
};

pub struct RegressionAgent;

const RESPONSIBILITY: &str = "changes that break dependents: removed or renamed exported symbols that are still used, signature/arity changes versus their call sites, and changed return types or nullability.";

fn needs_symbol_task(c: &ChangedSymbol) -> bool {
    c.change == SymbolChange::Modified
        && c.is_callable()
        && !c.dependents.is_empty()
        && (c.arity_changed()
            || c.old_signature.as_deref().map(crate::util::normalize_ws) != c.new_signature.as_deref().map(crate::util::normalize_ws))
}

/// Anchor (head line in the diff) for a changed symbol: its first added line, else its start.
fn anchor(ws: &ReviewWorkspace, cs: &ChangedSymbol) -> (CodeLocation, String) {
    let path = cs.symbol.location.path.clone();
    let fc = ws.analysis.file(&path);
    let line = match cs.change {
        SymbolChange::Removed => cs.anchor_line,
        _ => fc
            .and_then(|f| f.added_lines.iter().copied().find(|l| cs.symbol.location.lines.contains(*l)))
            .unwrap_or(cs.symbol.location.lines.start),
    };
    let text = fc.map(|f| f.head_lines().get(line as usize - 1).copied().unwrap_or("").to_string()).unwrap_or_default();
    (CodeLocation { path, lines: LineRange::single(line) }, text)
}

#[async_trait]
impl Agent for RegressionAgent {
    fn kind(&self) -> AgentKind {
        AgentKind::Regression
    }

    fn plan(&self, ws: &ReviewWorkspace) -> Vec<TaskSpec> {
        let mut specs: Vec<TaskSpec> = ws
            .analysis
            .changed_symbols
            .iter()
            .filter(|c| needs_symbol_task(c))
            .map(|c| {
                TaskSpec::new(
                    format!("regression:symbol:{}", c.symbol.id),
                    TaskScope::Symbol { symbol_id: c.symbol.id.clone() },
                    format!("Check {} dependent(s) of changed `{}`", c.dependents.len(), c.symbol.name),
                    85,
                )
            })
            .collect();
        if ws.analysis.changed_symbols.iter().any(|c| c.change == SymbolChange::Removed && c.symbol.exported) {
            specs.push(TaskSpec::new(
                "regression:removed",
                TaskScope::ChangeSet,
                "Find remaining references to removed exported symbols",
                85,
            ));
        }
        specs
    }

    async fn investigate(&self, input: AgentInput) -> Result<AgentOutput> {
        let ws = input.ws.clone();
        let mut findings: Vec<Finding> = vec![];
        let mut notes = vec![];
        let mut context = String::new();
        match &input.task.scope {
            TaskScope::Symbol { symbol_id } => {
                let Some(cs) = ws.analysis.changed_symbols.iter().find(|c| &c.symbol.id == symbol_id).cloned() else {
                    return Ok(AgentOutput::default());
                };
                let name = cs.symbol.name.clone();
                let imp = input.tools.dependents(&cs.symbol.id, ws.config.dependents_depth).await?;
                context.push_str(&format!(
                    "## Changed symbol `{}` ({})\nOld signature: {}\nNew signature: {}\n\n## Call sites\n",
                    name,
                    cs.symbol.location.path,
                    cs.old_signature.clone().unwrap_or_default(),
                    cs.new_signature.clone().unwrap_or_default()
                ));
                let mut broken: Vec<(CodeLocation, String, String, u32)> = vec![];
                let direct: Vec<_> =
                    imp.paths.iter().filter(|e| e.to == cs.symbol.id && matches!(e.kind, EdgeKind::Calls | EdgeKind::References)).collect();
                for e in &direct {
                    let Some(site) = &e.site else { continue };
                    let Some(text) = input.tools.read_lines(&site.path, LineRange::new(site.lines.start, site.lines.start + 4)).await?
                    else {
                        continue;
                    };
                    let first = text.lines().next().unwrap_or("").to_string();
                    context.push_str(&format!("- {} at {}:{}: {}\n", e.from, site.path, site.lines.start, first.trim()));
                    // Only a genuine signature change can break callers; a mismatch on an
                    // unchanged arity is either pre-existing or a mis-resolved call.
                    if !cs.arity_changed() {
                        continue;
                    }
                    // Name-based resolution can link `obj.get(x)` to an unrelated free
                    // function `get`: require the call shape to match the symbol kind.
                    if !call_shape_matches(&first, &name, cs.symbol.kind, cs.symbol.parent.is_some()) {
                        continue;
                    }
                    let (Some(new), Some(n)) = (cs.new_arity, call_arg_count(&text, &name)) else { continue };
                    if !new.accepts(n) && find_word(&first, &name).is_some() {
                        broken.push((
                            CodeLocation { path: site.path.clone(), lines: LineRange::single(site.lines.start) },
                            first,
                            e.from.clone(),
                            n,
                        ));
                    }
                }
                input.emitter.emit(AgentStep::Analyze { analyzer: "arity_vs_call_sites".into(), candidates: broken.len() as u32 }).await;
                if !broken.is_empty() {
                    let (loc, text) = anchor(&ws, &cs);
                    let new = cs.new_arity.map(|a| a.to_string()).unwrap_or_default();
                    let old = cs.old_arity.map(|a| a.to_string()).unwrap_or_else(|| "?".into());
                    let sites: Vec<String> = broken.iter().map(|(l, _, _, n)| format!("{}:{} ({n} args)", l.path, l.lines.start)).collect();
                    let mut ev = vec![Evidence::Code { location: loc.clone(), snippet: text }];
                    for (l, t, from, n) in &broken {
                        ev.push(Evidence::Relationship {
                            from: from.clone(),
                            to: cs.symbol.id.clone(),
                            relation: format!("calls with {n} argument(s)"),
                        });
                        ev.push(Evidence::Code { location: l.clone(), snippet: t.clone() });
                    }
                    let mut f = new_finding(AgentKind::Regression, &format!("Call sites still use the old signature of `{name}`"),
                        &format!("`{name}` now takes {new} argument(s) (previously {old}), but {} call site(s) were not updated: {}. These calls will fail to compile or misbehave at runtime.", broken.len(), sites.join(", ")),
                        FindingCategory::Regression, Severity::High, 0.85, FindingSource::Static, loc, ev);
                    f.related = broken.iter().map(|b| b.0.clone()).collect();
                    f.rule_id = Some("regression/arity-mismatch".into());
                    findings.push(f);
                }
                notes.push(AgentNote {
                    location: Some(cs.symbol.location.clone()),
                    text: format!(
                        "`{name}` changed signature; {} direct call site(s), {} dependent(s) within depth {}",
                        direct.len(),
                        imp.dependents.len(),
                        ws.config.dependents_depth
                    ),
                    evidence: direct
                        .iter()
                        .take(10)
                        .map(|e| Evidence::Relationship { from: e.from.clone(), to: e.to.clone(), relation: "calls".into() })
                        .collect(),
                });
            }
            _ => {
                for cs in ws.analysis.changed_symbols.iter().filter(|c| c.change == SymbolChange::Removed && c.symbol.exported) {
                    let name = &cs.symbol.name;
                    if name.len() < 3 {
                        continue;
                    }
                    let still_defined = input.tools.find_symbols(name, 5).await?.into_iter().any(|s| s.name == *name);
                    let hits = input.tools.search(name, 50).await?;
                    let mut refs = vec![];
                    for h in hits {
                        let line_text = h.snippet.lines().next().unwrap_or("").to_string();
                        let lang = Language::from_path(&h.location.path);
                        if find_word(&line_text, name).is_none() || definition_on_line(&line_text, lang).is_some_and(|(n, _)| &n == name) {
                            continue;
                        }
                        if crate::util::is_comment_line(&line_text, lang) {
                            continue;
                        }
                        refs.push((h.location.clone(), line_text));
                    }
                    context.push_str(&format!("## Removed `{name}` from {}\nReferences: {}\n", cs.symbol.location.path, refs.len()));
                    if refs.is_empty() {
                        continue;
                    }
                    if still_defined {
                        notes.push(AgentNote { location: None, text: format!("`{name}` was removed from {} but a definition with that name still exists elsewhere (moved?); {} reference(s) not flagged", cs.symbol.location.path, refs.len()), evidence: vec![] });
                        continue;
                    }
                    let deleted_file = ws.analysis.file(&cs.symbol.location.path).is_some_and(|f| f.head.is_none());
                    let (loc, text) = if deleted_file { (refs[0].0.clone(), refs[0].1.clone()) } else { anchor(&ws, cs) };
                    let mut ev = vec![Evidence::Code { location: loc.clone(), snippet: text }];
                    for (l, t) in refs.iter().take(8) {
                        ev.push(Evidence::Relationship {
                            from: l.path.clone(),
                            to: cs.symbol.id.clone(),
                            relation: "still references removed symbol".into(),
                        });
                        if l != &loc {
                            ev.push(Evidence::Code { location: l.clone(), snippet: t.clone() });
                        }
                    }
                    let mut f = new_finding(
                        AgentKind::Regression,
                        &format!("Removed exported `{name}` is still referenced"),
                        &format!(
                            "`{name}` was removed from `{}`, but {} reference(s) remain: {}.",
                            cs.symbol.location.path,
                            refs.len(),
                            refs.iter().take(5).map(|(l, _)| format!("{}:{}", l.path, l.lines.start)).collect::<Vec<_>>().join(", ")
                        ),
                        FindingCategory::Regression,
                        Severity::High,
                        0.8,
                        FindingSource::Static,
                        loc,
                        ev,
                    );
                    f.related = refs.iter().map(|r| r.0.clone()).take(8).collect();
                    if deleted_file {
                        f.related.push(CodeLocation { path: cs.symbol.location.path.clone(), lines: LineRange::single(1) });
                    }
                    f.rule_id = Some("regression/removed-symbol-referenced".into());
                    findings.push(f);
                }
                input
                    .emitter
                    .emit(AgentStep::Analyze { analyzer: "removed_symbol_references".into(), candidates: findings.len() as u32 })
                    .await;
            }
        }
        let files = common::scope_files(&ws, &input.task.scope);
        let mut ctx_full = common::scoped_context(&input, &files).await;
        ctx_full.push_str(&context);
        let judged = common::judge(&input, "regression", RESPONSIBILITY, findings, &ctx_full).await?;
        let extra = common::investigate(&input, "regression", RESPONSIBILITY, &files, &ctx_full, &judged, "").await?;
        let mut all = judged;
        all.extend(extra);
        Ok(AgentOutput { findings: all, notes })
    }
}

/// Does the call on `line` have a shape compatible with the changed symbol?
/// - a free function (no enclosing type) is never called as `recv.name(..)`;
/// - a method is called as `recv.name(..)` or `Type::name(..)`, never bare `name(..)`.
///
/// Unknown shapes (name not found) are treated as compatible.
fn call_shape_matches(line: &str, name: &str, kind: SymbolKind, has_parent: bool) -> bool {
    let Some(pos) = find_word(line, name) else { return true };
    let before = line[..pos].trim_end();
    let method_call = before.ends_with('.') || before.ends_with("?.");
    let path_call = before.ends_with("::");
    let is_method = kind == SymbolKind::Method || (has_parent && kind == SymbolKind::Function);
    if is_method {
        method_call || path_call
    } else {
        !method_call
    }
}

#[cfg(test)]
mod shape_tests {
    use super::call_shape_matches;
    use mantis_core::SymbolKind;

    #[test]
    fn method_calls_do_not_match_free_functions() {
        assert!(!call_shape_matches("let r = state.db.get_review(id).await?;", "get_review", SymbolKind::Function, false));
        assert!(call_shape_matches("return applyDiscount(price, pct);", "applyDiscount", SymbolKind::Function, false));
        assert!(call_shape_matches("let x = billing::apply(a);", "apply", SymbolKind::Function, false));
    }

    #[test]
    fn methods_need_a_receiver_or_path() {
        assert!(call_shape_matches("self.pool.get(id)", "get", SymbolKind::Method, true));
        assert!(call_shape_matches("Pool::get(&p, id)", "get", SymbolKind::Method, true));
        assert!(!call_shape_matches("get(id)", "get", SymbolKind::Method, true));
    }
}
