//! **Architecture & Dependency agent.** Responsibility: new import cycles,
//! imports that cross configured layers, and public API contract changes.
//!
//! Context expansion: `importers()` walked transitively from each changed
//! file (to see whether a newly imported module already depends on it), the
//! knowledge-base conventions/instruction files (layering rules) and the
//! dependents of changed exported symbols. Model role: `architecture` (judge).

use super::{common, Agent, AgentInput, AgentOutput, TaskSpec};
use crate::bug_detection::new_finding;
use crate::orchestrator::analysis::{FileChange, SymbolChange};
use crate::orchestrator::workspace::ReviewWorkspace;
use crate::util::normalize_ws;
use async_trait::async_trait;
use mantis_core::{
    AgentKind, AgentStep, CodeLocation, Evidence, FindingCategory, FindingSource, Language, LineRange, Result, Severity, TaskScope,
};
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::{BTreeSet, VecDeque};

pub struct ArchitectureAgent;

const RESPONSIBILITY: &str = "layering violations, cyclic dependencies between modules, and changes to public API contracts.";

static JS_IMPORT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?:^\s*import\b[^'"]*['"]([^'"]+)['"]|\brequire\(\s*['"]([^'"]+)['"]\s*\))"#).unwrap());
static PY_IMPORT: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*(?:from\s+([.\w]+)\s+import\b|import\s+([\w.]+))").unwrap());
static RS_USE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*(?:pub\s+)?use\s+(crate|super|self)::([\w:]+)").unwrap());
static GO_IMPORT: Lazy<Regex> = Lazy::new(|| Regex::new(r#"^\s*(?:import\s+)?(?:\w+\s+)?"([\w.\-/]+)"\s*$"#).unwrap());
static LAYER_RULE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)`?([\w/.\-]+)`?\s+(?:must|should|may)\s+not\s+(?:import|depend\s+on|use|reference)\s+(?:from\s+)?`?([\w/.\-]+)`?")
        .unwrap()
});

fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

fn join(dir: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = if dir.is_empty() { vec![] } else { dir.split('/').collect() };
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// Candidate repository paths an import line may refer to.
fn import_targets(fc: &FileChange, line: &str) -> Vec<(String, Vec<String>)> {
    let dir = dir_of(&fc.path);
    let mut out = vec![];
    match fc.language {
        Language::JavaScript | Language::TypeScript | Language::Tsx => {
            if let Some(c) = JS_IMPORT.captures(line) {
                let spec = c.get(1).or(c.get(2)).map(|m| m.as_str()).unwrap_or("");
                if spec.starts_with('.') {
                    let base = join(dir, spec);
                    let cands = ["", ".ts", ".tsx", ".js", ".jsx", ".mjs", "/index.ts", "/index.tsx", "/index.js"]
                        .iter()
                        .map(|e| format!("{base}{e}"))
                        .collect();
                    out.push((spec.to_string(), cands));
                }
            }
        }
        Language::Python => {
            if let Some(c) = PY_IMPORT.captures(line) {
                let module = c.get(1).or(c.get(2)).map(|m| m.as_str()).unwrap_or("");
                let base = if let Some(rel) = module.strip_prefix('.') {
                    let ups = rel.chars().take_while(|ch| *ch == '.').count();
                    let rest = rel.trim_start_matches('.').replace('.', "/");
                    let mut d = dir.to_string();
                    for _ in 0..ups {
                        d = dir_of(&d).to_string();
                    }
                    join(&d, &rest)
                } else {
                    module.replace('.', "/")
                };
                out.push((module.to_string(), vec![format!("{base}.py"), format!("{base}/__init__.py")]));
            }
        }
        Language::Rust => {
            if let Some(c) = RS_USE.captures(line) {
                let root = fc.path.find("src/").map(|i| &fc.path[..i + 4]).unwrap_or("src/");
                let segs: Vec<&str> = c[2].split("::").collect();
                let mut cands = vec![];
                let base_dir = match &c[1] {
                    "crate" => root.trim_end_matches('/').to_string(),
                    _ => dir.to_string(),
                };
                for k in (1..=segs.len()).rev() {
                    let p = segs[..k].join("/");
                    cands.push(format!("{base_dir}/{p}.rs"));
                    cands.push(format!("{base_dir}/{p}/mod.rs"));
                }
                out.push((format!("{}::{}", &c[1], &c[2]), cands));
            }
        }
        Language::Go => {
            if let Some(c) = GO_IMPORT.captures(line) {
                // Internal packages: match on the trailing path segments.
                out.push((c[1].to_string(), vec![]));
            }
        }
        _ => {}
    }
    out
}

#[async_trait]
impl Agent for ArchitectureAgent {
    fn kind(&self) -> AgentKind {
        AgentKind::Architecture
    }

    fn plan(&self, ws: &ReviewWorkspace) -> Vec<TaskSpec> {
        if ws.analysis.files.iter().any(|f| f.is_code() && !f.added_lines.is_empty())
            || ws.analysis.changed_symbols.iter().any(|c| c.symbol.exported)
        {
            vec![TaskSpec::new("architecture:changeset", TaskScope::ChangeSet, "Check import cycles, layering and public API changes", 40)]
        } else {
            vec![]
        }
    }

    async fn investigate(&self, input: AgentInput) -> Result<AgentOutput> {
        let ws = input.ws.clone();
        let mut findings = vec![];
        let rules: Vec<(String, String, String)> = {
            let k = ws.ctx.knowledge();
            k.conventions
                .iter()
                .cloned()
                .chain(k.instruction_files.iter().flat_map(|(_, body)| body.lines().map(str::to_string).collect::<Vec<_>>()))
                .filter_map(|text| LAYER_RULE.captures(&text).map(|c| (c[1].to_string(), c[2].to_string(), text.trim().to_string())))
                .collect()
        };
        let mut cycles = 0;
        let mut layering = 0;
        for fc in ws.analysis.files.iter().filter(|f| f.is_code() && !f.is_test) {
            let lines = fc.head_lines();
            for &n in &fc.added_lines {
                let Some(line) = lines.get(n as usize - 1) else { continue };
                for (spec, cands) in import_targets(fc, line) {
                    let loc = CodeLocation { path: fc.path.clone(), lines: LineRange::single(n) };
                    // Layering conventions.
                    for (from, to, text) in &rules {
                        if fc.path.contains(from.trim_matches('/')) && spec.contains(to.trim_matches('/')) {
                            layering += 1;
                            let mut f = new_finding(
                                AgentKind::Architecture,
                                &format!("Import of `{spec}` violates layering rule"),
                                &format!("This file is in `{from}` and the repository convention says: \"{text}\"."),
                                FindingCategory::Architecture,
                                Severity::Medium,
                                0.7,
                                FindingSource::Static,
                                loc.clone(),
                                vec![
                                    Evidence::Code { location: loc.clone(), snippet: line.to_string() },
                                    Evidence::Rule { rule_id: "architecture/layering".into(), detail: text.clone() },
                                ],
                            );
                            f.rule_id = Some("architecture/layering".into());
                            findings.push(f);
                        }
                    }
                    // Import cycles: does the imported module (transitively) import this file?
                    let mut target = None;
                    for c in &cands {
                        if c != &fc.path && input.tools.read_file(c).await.ok().flatten().is_some() {
                            target = Some(c.clone());
                            break;
                        }
                    }
                    let Some(target) = target else { continue };
                    let mut seen = BTreeSet::new();
                    let mut q = VecDeque::from([(fc.path.clone(), vec![fc.path.clone()])]);
                    let mut cycle_path = None;
                    while let Some((node, path)) = q.pop_front() {
                        if path.len() > 4 {
                            continue;
                        }
                        for imp in input.tools.importers(&node).await.unwrap_or_default() {
                            let mut p = path.clone();
                            p.push(imp.clone());
                            if imp == target {
                                cycle_path = Some(p);
                                break;
                            }
                            if seen.insert(imp.clone()) {
                                q.push_back((imp, p));
                            }
                        }
                        if cycle_path.is_some() {
                            break;
                        }
                    }
                    if let Some(p) = cycle_path {
                        cycles += 1;
                        // p = [this, X, ..., target]: target imports ... imports this.
                        let chain: Vec<String> = std::iter::once(fc.path.clone()).chain(p.iter().rev().cloned()).collect();
                        let mut ev = vec![Evidence::Code { location: loc.clone(), snippet: line.to_string() }];
                        for w in p.windows(2) {
                            ev.push(Evidence::Relationship { from: w[1].clone(), to: w[0].clone(), relation: "imports".into() });
                        }
                        let mut f = new_finding(AgentKind::Architecture, &format!("New import of `{spec}` creates an import cycle"), &format!("`{}` now imports `{target}`, which already depends on it: {}. Cycles make initialization order fragile and couple the modules; move the shared code into a lower-level module.", fc.path, chain.join(" → ")), FindingCategory::Architecture, Severity::Medium, 0.75, FindingSource::Static, loc.clone(), ev);
                        f.related = vec![CodeLocation { path: target.clone(), lines: LineRange::single(1) }];
                        f.rule_id = Some("architecture/import-cycle".into());
                        findings.push(f);
                    }
                }
            }
        }
        input.emitter.emit(AgentStep::Analyze { analyzer: "import_cycles".into(), candidates: cycles }).await;
        input.emitter.emit(AgentStep::Analyze { analyzer: "layering_rules".into(), candidates: layering }).await;

        // Public API contract changes.
        let mut api = 0;
        for cs in ws.analysis.changed_symbols.iter().filter(|c| c.symbol.exported && c.change == SymbolChange::Modified && c.is_callable())
        {
            let (Some(old), Some(new)) = (&cs.old_signature, &cs.new_signature) else { continue };
            let strip = |s: &str| normalize_ws(s.split('{').next().unwrap_or(s).trim_end_matches(':'));
            if strip(old) == strip(new) {
                continue;
            }
            let external: Vec<_> = cs.dependents.iter().filter(|d| d.location.path != cs.symbol.location.path).collect();
            if external.is_empty() {
                continue;
            }
            let Some(fc) = ws.analysis.file(&cs.symbol.location.path) else { continue };
            let r = cs.symbol.location.lines;
            let Some(line_no) = fc.added_lines.iter().copied().find(|l| r.contains(*l)) else { continue };
            let lines = fc.head_lines();
            let loc = CodeLocation { path: fc.path.clone(), lines: LineRange::single(line_no) };
            api += 1;
            let mut f = new_finding(
                AgentKind::Architecture,
                &format!("Public API `{}` signature changed", cs.symbol.name),
                &format!(
                    "The exported signature changed from `{}` to `{}`; {} dependent(s) in other modules rely on this contract.",
                    strip(old),
                    strip(new),
                    external.len()
                ),
                FindingCategory::ApiContract,
                Severity::Low,
                0.6,
                FindingSource::Static,
                loc.clone(),
                vec![Evidence::Code { location: loc, snippet: lines.get(line_no as usize - 1).copied().unwrap_or("").to_string() }],
            );
            f.evidence.extend(external.iter().take(5).map(|d| Evidence::Relationship {
                from: d.id.clone(),
                to: cs.symbol.id.clone(),
                relation: "depends on".into(),
            }));
            f.related = external.iter().take(5).map(|d| d.location.clone()).collect();
            f.rule_id = Some("architecture/public-api-change".into());
            findings.push(f);
        }
        input.emitter.emit(AgentStep::Analyze { analyzer: "public_api_changes".into(), candidates: api }).await;

        let files: Vec<&FileChange> = ws.analysis.files.iter().filter(|f| findings.iter().any(|x| x.location.path == f.path)).collect();
        let context = common::scoped_context(&input, &files).await;
        let judged = common::judge(&input, "architecture", RESPONSIBILITY, findings, &context).await?;
        Ok(AgentOutput { findings: judged, notes: vec![] })
    }
}
