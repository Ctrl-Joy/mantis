//! Shared agent machinery: task planning helpers, scoped context building,
//! the model `judge` and `investigate` steps.

use super::{AgentInput, TaskSpec};
use crate::bug_detection::{new_finding, run_analyzers, Analyzer, Candidate, FileView};
use crate::orchestrator::analysis::FileChange;
use crate::orchestrator::workspace::ReviewWorkspace;
use mantis_ai::{is_budget_exceeded, schemas, CompletionRequest, CompletionResponse};
use mantis_core::{
    AgentKind, AgentStep, CodeLocation, DiffLineKind, Evidence, Finding, FindingCategory, FindingSource, FindingStatus, LineRange,
    MantisError, Result, Severity, SuggestedFix, SymbolKind, TaskScope, ValidationCheck, ValidationReport,
};
use serde_json::{json, Value};

const MAX_CONTEXT_CHARS: usize = 48_000;

/// File-group task specs: changed files passing `filter`, chunked by `max_files_per_task`.
pub fn file_group_specs(
    ws: &ReviewWorkspace,
    agent: AgentKind,
    objective: &str,
    priority: u8,
    filter: impl Fn(&FileChange) -> bool,
) -> Vec<TaskSpec> {
    let files: Vec<String> =
        ws.analysis.files.iter().filter(|f| f.head.is_some() && !f.added_lines.is_empty() && filter(f)).map(|f| f.path.clone()).collect();
    let per = ws.config.max_files_per_task.max(1);
    files
        .chunks(per)
        .enumerate()
        .map(|(i, chunk)| {
            TaskSpec::new(
                format!("{}:files:{i}", agent.as_str()),
                TaskScope::Files { paths: chunk.to_vec() },
                format!("{objective} ({})", chunk.join(", ")),
                priority,
            )
        })
        .collect()
}

/// Files in a task scope.
pub fn scope_files<'a>(ws: &'a ReviewWorkspace, scope: &TaskScope) -> Vec<&'a FileChange> {
    match scope {
        TaskScope::Files { paths } => ws.analysis.files.iter().filter(|f| paths.contains(&f.path)).collect(),
        TaskScope::Symbol { symbol_id } => ws
            .analysis
            .changed_symbols
            .iter()
            .filter(|c| &c.symbol.id == symbol_id)
            .filter_map(|c| ws.analysis.file(&c.symbol.location.path))
            .collect(),
        TaskScope::ChangeSet | TaskScope::Verify { .. } => ws.analysis.files.iter().collect(),
    }
}

/// Run sync analyzers over files, emit an Analyze step per analyzer, return findings.
pub async fn run_static(
    input: &AgentInput,
    files: &[&FileChange],
    analyzers: &[(&'static str, Analyzer)],
    skip: impl Fn(&FileChange) -> bool,
) -> Vec<Finding> {
    let mut per_analyzer: Vec<(&'static str, Vec<Candidate>)> = analyzers.iter().map(|(n, _)| (*n, vec![])).collect();
    for fc in files.iter().filter(|f| f.head.is_some() && !skip(f)) {
        let view = FileView::from_change(fc);
        for (i, (_, cands)) in run_analyzers(&view, analyzers).into_iter().enumerate() {
            per_analyzer[i].1.extend(cands);
        }
    }
    let mut out = vec![];
    for (name, cands) in per_analyzer {
        input.emitter.emit(AgentStep::Analyze { analyzer: name.to_string(), candidates: cands.len() as u32 }).await;
        out.extend(cands.into_iter().map(|c| c.into_finding(input.task.agent)));
    }
    out
}

/// Diff hunks with head line numbers plus enclosing functions of added lines.
pub async fn scoped_context(input: &AgentInput, files: &[&FileChange]) -> String {
    let mut out = String::new();
    for fc in files {
        if out.len() > MAX_CONTEXT_CHARS {
            out.push_str("\n[context truncated: more files in scope]\n");
            break;
        }
        out.push_str(&format!("\n### {} ({}, {:?})\n", fc.path, fc.language.as_str(), fc.diff.change));
        for h in &fc.diff.hunks {
            out.push_str(&format!("@@ {} @@\n", h.header.trim()));
            for l in &h.lines {
                match l.kind {
                    DiffLineKind::Added => out.push_str(&format!("+{:>5} | {}\n", l.new_line.unwrap_or(0), l.content)),
                    DiffLineKind::Context => out.push_str(&format!(" {:>5} | {}\n", l.new_line.unwrap_or(0), l.content)),
                    DiffLineKind::Removed => out.push_str(&format!("-{:>5} | {}\n", "", l.content)),
                }
            }
        }
        // Enclosing functions of added lines (full bodies, once each).
        let mut seen = std::collections::BTreeSet::new();
        for s in fc.symbols.iter().filter(|s| matches!(s.kind, SymbolKind::Function | SymbolKind::Method)) {
            let r = s.location.lines;
            if r.len() > 200 || !fc.added_lines.iter().any(|l| r.contains(*l)) || !seen.insert(s.id.clone()) {
                continue;
            }
            if let Ok(Some(text)) = input.tools.read_lines(&fc.path, r).await {
                out.push_str(&format!("\n-- enclosing `{}` ({}:{}-{}) --\n", s.name, fc.path, r.start, r.end));
                for (i, l) in text.lines().enumerate() {
                    out.push_str(&format!("{:>6} | {}\n", r.start + i as u32, l));
                }
            }
            if out.len() > MAX_CONTEXT_CHARS {
                break;
            }
        }
    }
    if out.len() > MAX_CONTEXT_CHARS {
        let cut = out.char_indices().nth(MAX_CONTEXT_CHARS).map(|(i, _)| i).unwrap_or(out.len());
        out.truncate(cut);
        out.push_str("\n[context truncated]\n");
    }
    out
}

fn change_header(ws: &ReviewWorkspace) -> String {
    let r = &ws.request;
    let desc: String = r.description.chars().take(1500).collect();
    let mut s = format!("PR title: {}\nAuthor: {}\nDescription:\n{}\n", r.title, r.author, desc);
    if let Some(hint) = r.tuning.prompt_hint() {
        s.push('\n');
        s.push_str(&hint);
    }
    s
}

async fn record_call(input: &AgentInput, resp: &CompletionResponse) {
    input
        .emitter
        .emit(AgentStep::ModelCall {
            provider: resp.provider.clone(),
            model: resp.model.clone(),
            input_tokens: resp.input_tokens,
            output_tokens: resp.output_tokens,
            latency_ms: resp.latency_ms,
        })
        .await;
}

/// Model failure handling shared by judge/investigate: cancellation
/// propagates; budget exhaustion and provider errors become notes.
async fn soft_fail(input: &AgentInput, step: &str, e: MantisError) -> Result<()> {
    if matches!(e, MantisError::Cancelled) || input.cancel.is_cancelled() {
        return Err(MantisError::Cancelled);
    }
    let msg = if is_budget_exceeded(&e) {
        format!("{step} skipped: review token budget exhausted ({e}); static findings kept unjudged")
    } else {
        format!("{step} failed: {e}; static findings kept unjudged")
    };
    tracing::warn!(task_id = %input.task.id, agent = input.task.agent.as_str(), "{msg}");
    input.emitter.note(msg).await;
    Ok(())
}

pub fn parse_severity(s: &str) -> Option<Severity> {
    serde_json::from_value(json!(s.to_ascii_lowercase())).ok()
}

pub fn parse_category(s: &str) -> Option<FindingCategory> {
    serde_json::from_value(json!(s.to_ascii_lowercase())).ok()
}

/// Ask the role model to judge candidates. Rejected candidates are returned
/// with `status = Rejected` and a failed `model_judge` check (never dropped).
pub async fn judge(input: &AgentInput, role: &str, responsibility: &str, candidates: Vec<Finding>, context: &str) -> Result<Vec<Finding>> {
    if candidates.is_empty() {
        return Ok(candidates);
    }
    let ws = &input.ws;
    ws.stash_provisional(input.task.id, &candidates);
    let cands_json: Vec<Value> = candidates
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let snippet = f.evidence.iter().find_map(|e| match e {
                Evidence::Code { snippet, .. } => Some(snippet.clone()),
                _ => None,
            });
            json!({
                "id": format!("c{i}"),
                "title": f.title,
                "category": f.category,
                "severity": f.severity,
                "confidence": f.confidence.value(),
                "path": f.location.path,
                "start_line": f.location.lines.start,
                "end_line": f.location.lines.end,
                "snippet": snippet,
                "explanation": f.body,
            })
        })
        .collect();
    let system = format!(
        "You are the {role} reviewer of MANTIS, an AI code-review system. Responsibility: {responsibility}\n\
         Deterministic analyzers produced the candidate findings below. For EACH candidate return one verdict: \
         \"confirm\" (real problem), \"reject\" (false positive; explain why in rationale) or \"adjust\" (real, but the severity is wrong; give the corrected severity). \
         Give a calibrated confidence in [0,1]. If a minimal, correct fix is obvious, give it as suggested_fix (replacement text for the cited lines); otherwise null. \
         Judge only from the code shown; do not invent context. Reply with JSON only, matching the schema."
    );
    let user = format!(
        "{}\n## Candidates\n{}\n\n## Code in scope (head line numbers)\n{}",
        change_header(ws),
        serde_json::to_string_pretty(&cands_json).unwrap_or_default(),
        context
    );
    let req = CompletionRequest::new(format!("{role}.judge"), system, user)
        .with_schema(schemas::judge_schema())
        .with_metadata(json!({"candidates": cands_json, "task_id": input.task.id}));
    let resp = match ws.client(role).complete(req).await {
        Ok(r) => r,
        Err(e) => {
            soft_fail(input, "model judge", e).await?;
            return Ok(candidates);
        }
    };
    record_call(input, &resp).await;
    let provider = resp.provider_label();
    let verdicts = resp.json.as_ref().and_then(|v| v["verdicts"].as_array()).cloned().unwrap_or_default();
    let mut out = Vec::with_capacity(candidates.len());
    let mut unjudged = 0;
    for (i, mut f) in candidates.into_iter().enumerate() {
        let id = format!("c{i}");
        let Some(v) = verdicts.iter().find(|v| v["id"] == id.as_str()) else {
            unjudged += 1;
            out.push(f);
            continue;
        };
        let rationale = v["rationale"].as_str().unwrap_or("").to_string();
        let model_conf = v["confidence"].as_f64().unwrap_or(f.confidence.value() as f64) as f32;
        f.provider = Some(provider.clone());
        if !rationale.is_empty() {
            f.evidence.push(Evidence::Reasoning { text: format!("{provider}: {rationale}") });
        }
        match v["verdict"].as_str().unwrap_or("confirm") {
            "reject" => {
                f.status = FindingStatus::Rejected;
                f.validation = Some(ValidationReport {
                    passed: false,
                    checks: vec![ValidationCheck {
                        name: "model_judge".into(),
                        passed: false,
                        detail: format!("rejected by {provider}: {rationale}"),
                    }],
                });
            }
            verdict => {
                if verdict == "adjust" {
                    if let Some(s) = v["severity"].as_str().and_then(parse_severity) {
                        f.severity = s;
                    }
                }
                // Blend analyzer and model confidence (identical for the mock).
                f.confidence = mantis_core::Confidence::new((f.confidence.value() + model_conf) / 2.0);
            }
        }
        if f.suggested_fix.is_none() {
            if let Some(fix) = v["suggested_fix"].as_object() {
                f.suggested_fix = Some(SuggestedFix {
                    description: fix.get("description").and_then(Value::as_str).unwrap_or("").to_string(),
                    replacement: fix.get("replacement").and_then(Value::as_str).map(str::to_string),
                    location: f.location.clone(),
                });
            }
        }
        out.push(f);
    }
    if unjudged > 0 {
        input.emitter.note(format!("{unjudged} candidate(s) received no verdict from {provider}; kept as static findings")).await;
    }
    Ok(out)
}

/// Open-ended discovery over the scoped context. Every returned finding must
/// cite a path in scope, lines and an exact quote (validated later).
pub async fn investigate(
    input: &AgentInput,
    role: &str,
    responsibility: &str,
    files: &[&FileChange],
    context: &str,
    existing: &[Finding],
    extra: &str,
) -> Result<Vec<Finding>> {
    let ws = &input.ws;
    let notes: Vec<String> =
        ws.blackboard.entries().into_iter().take(20).map(|e| format!("- [{}] {}", e.agent.as_str(), e.note.text)).collect();
    let system = format!(
        "You are the {role} investigator of MANTIS, an AI code-review system. Responsibility: {responsibility}\n\
         Find real defects in the CHANGED code that the already-reported list does not cover. Precision matters more than recall: \
         report only issues you can justify from the code shown, and return an empty list when there are none. \
         Every finding MUST cite `path` (one of the files shown), `start_line`/`end_line` (head line numbers as shown) and `quote`: \
         text copied exactly from those lines. Findings whose quote does not match the file are discarded automatically. Reply with JSON only, matching the schema."
    );
    let already: Vec<String> = existing.iter().map(|f| format!("- {}:{} {}", f.location.path, f.location.lines.start, f.title)).collect();
    let user = format!(
        "{}\n## Already reported (do not repeat)\n{}\n\n## Notes from other agents\n{}\n{}\n## Code in scope (head line numbers)\n{}",
        change_header(ws),
        if already.is_empty() { "(none)".to_string() } else { already.join("\n") },
        if notes.is_empty() { "(none)".to_string() } else { notes.join("\n") },
        extra,
        context
    );
    let req = CompletionRequest::new(format!("{role}.investigate"), system, user)
        .with_schema(schemas::investigate_schema())
        .with_metadata(json!({"files": files.iter().map(|f| f.path.clone()).collect::<Vec<_>>(), "task_id": input.task.id}));
    let resp = match ws.client(role).complete(req).await {
        Ok(r) => r,
        Err(e) => {
            soft_fail(input, "model investigation", e).await?;
            return Ok(vec![]);
        }
    };
    record_call(input, &resp).await;
    let provider = resp.provider_label();
    let mut out = vec![];
    let mut dropped = 0;
    for item in resp.json.as_ref().and_then(|v| v["findings"].as_array()).cloned().unwrap_or_default() {
        let path = item["path"].as_str().unwrap_or("").trim_start_matches("./").to_string();
        let quote = item["quote"].as_str().unwrap_or("").to_string();
        let (Some(cat), Some(sev)) =
            (item["category"].as_str().and_then(parse_category), item["severity"].as_str().and_then(parse_severity))
        else {
            dropped += 1;
            continue;
        };
        let start = item["start_line"].as_u64().unwrap_or(0) as u32;
        let end = item["end_line"].as_u64().unwrap_or(start as u64) as u32;
        if !files.iter().any(|f| f.path == path) || start == 0 || quote.trim().is_empty() {
            dropped += 1;
            continue;
        }
        let location = CodeLocation { path, lines: LineRange::new(start, end.max(start)) };
        let body = item["body"].as_str().unwrap_or("").to_string();
        let mut f = new_finding(
            input.task.agent,
            item["title"].as_str().unwrap_or("Issue"),
            &body,
            cat,
            sev,
            item["confidence"].as_f64().unwrap_or(0.5) as f32,
            FindingSource::Llm,
            location.clone(),
            vec![Evidence::Code { location: location.clone(), snippet: quote }, Evidence::Reasoning { text: body.clone() }],
        );
        f.provider = Some(provider.clone());
        if let Some(fix) = item["suggested_fix"].as_object() {
            f.suggested_fix = Some(SuggestedFix {
                description: fix.get("description").and_then(Value::as_str).unwrap_or("").to_string(),
                replacement: fix.get("replacement").and_then(Value::as_str).map(str::to_string),
                location,
            });
        }
        out.push(f);
    }
    if dropped > 0 {
        input.emitter.note(format!("dropped {dropped} model finding(s) without a valid path/lines/quote/category")).await;
    }
    input.emitter.note(format!("model investigation by {provider} proposed {} finding(s)", out.len())).await;
    Ok(out)
}
