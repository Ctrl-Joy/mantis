//! Review summary (model role `summary`, deterministic template fallback),
//! per-file summaries, merge score and Mermaid diagram.

use crate::orchestrator::analysis::SymbolChange;
use crate::orchestrator::workspace::ReviewWorkspace;
use mantis_ai::{schemas, CompletionRequest, MockProvider};
use mantis_core::{FileSummary, Finding, MergeScore, Severity};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub struct Summary {
    pub summary: String,
    pub file_summaries: Vec<FileSummary>,
}

fn sev_name(s: Severity) -> &'static str {
    match s {
        Severity::Critical => "critical",
        Severity::High => "high",
        Severity::Medium => "medium",
        Severity::Low => "low",
        Severity::Info => "info",
    }
}

/// 5 = none/info only, 4 = only low, 3 = medium, 2 = high, 1 = critical;
/// three or more findings at the top severity lower the score by one.
pub fn merge_score(findings: &[Finding]) -> MergeScore {
    let Some(top) = findings.iter().map(|f| f.severity).max_by_key(|s| s.rank()) else { return MergeScore(5) };
    let base: u8 = match top {
        Severity::Info => 5,
        Severity::Low => 4,
        Severity::Medium => 3,
        Severity::High => 2,
        Severity::Critical => 1,
    };
    let at_top = findings.iter().filter(|f| f.severity == top).count();
    MergeScore(if base < 5 && at_top >= 3 { (base - 1).max(1) } else { base })
}

pub async fn summarize(ws: &ReviewWorkspace, findings: &[Finding], resolved: &[String], cancelled: bool) -> Summary {
    let mut counts = BTreeMap::new();
    for f in findings {
        *counts.entry(sev_name(f.severity)).or_insert(0u64) += 1;
    }
    let files: Vec<Value> = ws
        .analysis
        .files
        .iter()
        .map(|f| json!({"path": f.path, "additions": f.diff.additions, "deletions": f.diff.deletions, "change": format!("{:?}", f.diff.change), "findings": findings.iter().filter(|x| x.location.path == f.path).count()}))
        .collect();
    let top: Vec<Value> = findings
        .iter()
        .take(5)
        .map(|f| json!({"title": f.title, "severity": sev_name(f.severity), "path": f.location.path, "line": f.location.lines.start}))
        .collect();
    let meta = json!({"counts_by_severity": counts, "files": files, "top_findings": top, "title": ws.request.title, "resolved_previous": resolved.len()});
    let req = CompletionRequest::new(
        "review.summary",
        "You are the summary writer of MANTIS, an AI code reviewer. Write a concise, plain-language summary of what the pull request changes and the most important validated findings, plus one sentence per file. Use only the data provided. Reply with JSON only.",
        format!("PR: {}\n{}\n\nData:\n{}", ws.request.title, ws.request.description.chars().take(2000).collect::<String>(), serde_json::to_string_pretty(&meta).unwrap_or_default()),
    )
    .with_schema(schemas::summary_schema())
    .with_metadata(meta.clone());
    let v = if cancelled { None } else { ws.client("summary").complete(req.clone()).await.ok().and_then(|r| r.json) };
    // Template fallback when cancelled or the model failed (same deterministic template as the mock).
    let v = v.unwrap_or_else(|| MockProvider::respond(&req));
    let mut summary = v["summary"].as_str().unwrap_or("").to_string();
    if cancelled {
        summary.push_str("\n\n_Review was cancelled; results are partial._");
    }
    if !resolved.is_empty() {
        summary.push_str(&format!("\n\n{} previously reported finding(s) no longer appear and are considered resolved.", resolved.len()));
    }
    let model_files: BTreeMap<String, String> = v["file_summaries"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| Some((x["path"].as_str()?.to_string(), x["summary"].as_str()?.to_string()))).collect())
        .unwrap_or_default();
    let file_summaries = ws
        .analysis
        .files
        .iter()
        .map(|f| FileSummary {
            path: f.path.clone(),
            summary: model_files.get(&f.path).cloned().unwrap_or_else(|| {
                format!(
                    "{:?}: +{}/-{} lines; {} finding(s).",
                    f.diff.change,
                    f.diff.additions,
                    f.diff.deletions,
                    findings.iter().filter(|x| x.location.path == f.path).count()
                )
            }),
        })
        .collect();
    Summary { summary, file_summaries }
}

fn node(path: &str) -> String {
    path.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
}

fn label(s: &str) -> String {
    s.replace(['"', '<', '>', '{', '}', ';'], "")
}

/// Sequence diagram when ≥2 files have call edges between changed symbols;
/// flowchart for ≥3 changed files otherwise; none for trivial changes.
pub async fn diagram(ws: &ReviewWorkspace) -> Option<String> {
    let changed: Vec<_> = ws.analysis.changed_symbols.iter().filter(|c| c.change != SymbolChange::Removed && c.is_callable()).collect();
    let ids: BTreeSet<&str> = changed.iter().map(|c| c.symbol.id.as_str()).collect();
    let mut edges = vec![];
    for c in &changed {
        for callee in ws.ctx.callees(&c.symbol.id).await.unwrap_or_default() {
            if ids.contains(callee.id.as_str()) && callee.location.path != c.symbol.location.path {
                edges.push((c.symbol.location.path.clone(), callee.location.path.clone(), callee.name.clone()));
            }
        }
    }
    let files: BTreeSet<&str> = edges.iter().flat_map(|(a, b, _)| [a.as_str(), b.as_str()]).collect();
    if !edges.is_empty() && files.len() >= 2 {
        let mut s = String::from("sequenceDiagram\n");
        for f in &files {
            s.push_str(&format!("    participant {} as {}\n", node(f), label(f)));
        }
        for (a, b, name) in edges.iter().take(30) {
            s.push_str(&format!("    {}->>{}: {}()\n", node(a), node(b), label(name)));
        }
        return Some(s);
    }
    let paths: Vec<&str> = ws.analysis.files.iter().filter(|f| f.head.is_some()).map(|f| f.path.as_str()).collect();
    if paths.len() < 3 {
        return None;
    }
    let mut s = String::from("flowchart LR\n");
    for p in &paths {
        s.push_str(&format!("    {}[\"{}\"]\n", node(p), label(p)));
    }
    for p in &paths {
        for imp in ws.ctx.importers(p).await.unwrap_or_default() {
            if paths.contains(&imp.as_str()) {
                s.push_str(&format!("    {} --> {}\n", node(&imp), node(p)));
            }
        }
    }
    Some(s)
}
