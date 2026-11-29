//! **Testing agent.** Responsibility: coverage gaps for changed code and
//! runtime validation of High+ candidates.
//!
//! * Coverage task: changed functions with no related test file and no test
//!   referencing them → `missing_tests` (Info/Low).
//! * Verify task (depends on Logic/Security/Regression): for High+ candidates,
//!   runs the existing suite and — via the `testing` model role — a generated
//!   reproduction test through the [`TestExecutor`](mantis_core::TestExecutor).
//!   A failing reproduction upgrades the finding to `runtime_reproduced` with
//!   `Execution` evidence; a passing one is recorded so conflict resolution
//!   lowers confidence. No executor / disabled / no command / no checkout →
//!   a `blocked: <reason>` note. A pass is never claimed without a run.
//!
//! Context expansion: `related_tests(path)` and a repository search for the
//! symbol name in test files. Model role: `testing` (reproduction generation).

use super::{Agent, AgentInput, AgentOutput, TaskSpec};
use crate::bug_detection::new_finding;
use crate::orchestrator::analysis::SymbolChange;
use crate::orchestrator::workspace::{ReviewWorkspace, Verification};
use crate::testing as tc;
use crate::util::is_test_path;
use async_trait::async_trait;
use mantis_ai::{schemas, CompletionRequest};
use mantis_core::{
    AgentKind, AgentNote, AgentStep, CodeLocation, Evidence, Finding, FindingCategory, FindingSource, FindingStatus, LineRange, Result,
    Severity, TaskScope, TestOutcome, TestRunKind,
};
use serde_json::json;

pub struct TestingAgent;

const MAX_VERIFY: usize = 3;
/// Verify-scope marker: validate all High+ candidates of the dependency tasks.
pub const VERIFY_ALL: &str = "*high+";

fn note(text: impl Into<String>) -> AgentNote {
    AgentNote { location: None, text: text.into(), evidence: vec![] }
}

#[async_trait]
impl Agent for TestingAgent {
    fn kind(&self) -> AgentKind {
        AgentKind::Testing
    }

    fn plan(&self, ws: &ReviewWorkspace) -> Vec<TaskSpec> {
        let mut specs = vec![];
        if ws.analysis.changed_symbols.iter().any(|c| c.change != SymbolChange::Removed && c.is_callable()) {
            specs.push(TaskSpec::new("testing:coverage", TaskScope::ChangeSet, "Find changed code without related tests", 40));
        }
        if ws.analysis.files.iter().any(|f| f.is_code() && !f.added_lines.is_empty()) {
            specs.push(
                TaskSpec::new(
                    "testing:verify",
                    TaskScope::Verify { finding_fingerprint: VERIFY_ALL.into() },
                    "Validate High+ candidates at runtime in the sandbox",
                    20,
                )
                .after_agents(&[AgentKind::Logic, AgentKind::Security, AgentKind::Regression]),
            );
        }
        specs
    }

    async fn investigate(&self, input: AgentInput) -> Result<AgentOutput> {
        if matches!(input.task.scope, TaskScope::Verify { .. }) {
            return verify(&input).await;
        }
        coverage(&input).await
    }
}

/// Untested symbols of one file: `(name, first added line, "new"|"changed")` and whether any is exported.
type UntestedFile = (Vec<(String, u32, &'static str)>, bool);

async fn coverage(input: &AgentInput) -> Result<AgentOutput> {
    let ws = &input.ws;
    let mut per_file: std::collections::BTreeMap<String, UntestedFile> = Default::default();
    for cs in ws.analysis.changed_symbols.iter().filter(|c| c.change != SymbolChange::Removed && c.is_callable()) {
        let path = &cs.symbol.location.path;
        let Some(fc) = ws.analysis.file(path) else { continue };
        if fc.is_test || !fc.is_code() {
            continue;
        }
        let name = &cs.symbol.name;
        if inline_test_mentions(&fc.head_lines(), fc.language, name) {
            continue;
        }
        let related = input.tools.related_tests(path).await.unwrap_or_default();
        let referenced = input
            .tools
            .search(name, 30)
            .await
            .unwrap_or_default()
            .iter()
            .any(|h| is_test_path(&h.location.path) && crate::util::find_word(&h.snippet, name).is_some());
        if !related.is_empty() || referenced {
            continue;
        }
        let r = cs.symbol.location.lines;
        let Some(line) = fc.added_lines.iter().copied().find(|l| r.contains(*l)) else { continue };
        let verb = if cs.change == SymbolChange::Added { "new" } else { "changed" };
        let e = per_file.entry(path.clone()).or_default();
        e.0.push((name.clone(), line, verb));
        e.1 |= cs.symbol.exported;
    }
    let mode = ws.request.config.missing_tests;
    if mode == mantis_core::MissingTestsMode::Off {
        return Ok(AgentOutput::default());
    }
    let mut findings = vec![];
    let mut coverage_notes = vec![];
    for (path, (syms, exported)) in per_file {
        let Some(fc) = ws.analysis.file(&path) else { continue };
        let line = syms[0].1;
        let loc = CodeLocation { path: path.clone(), lines: LineRange::single(line) };
        let snippet = fc.head_lines().get(line as usize - 1).copied().unwrap_or("").to_string();
        let names: Vec<String> = syms.iter().map(|(n, l, v)| format!("`{n}` ({v}, line {l})")).collect();
        if mode == mantis_core::MissingTestsMode::Summary {
            let short: Vec<String> = syms.iter().map(|(n, _, _)| format!("`{n}`")).collect();
            coverage_notes.push(AgentNote {
                location: Some(CodeLocation { path: path.clone(), lines: LineRange::single(line) }),
                text: format!("{}`{path}`: {}", mantis_core::TEST_COVERAGE_NOTE, short.join(", ")),
                evidence: vec![],
            });
            continue;
        }
        let title = if syms.len() == 1 {
            format!("{} function `{}` has no related tests", if syms[0].2 == "new" { "New" } else { "Changed" }, syms[0].0)
        } else {
            format!("{} changed functions in `{}` have no related tests", syms.len(), path.rsplit('/').next().unwrap_or(&path))
        };
        let mut f = new_finding(
            AgentKind::Testing,
            &title,
            &format!(
                "No test file is associated with `{path}` and no test references: {}. Add tests covering the changed behaviour.",
                names.join(", ")
            ),
            FindingCategory::MissingTests,
            if exported { Severity::Low } else { Severity::Info },
            0.6,
            FindingSource::Static,
            loc.clone(),
            vec![
                Evidence::Code { location: loc, snippet },
                Evidence::Rule {
                    rule_id: "testing/no-related-tests".into(),
                    detail: format!("related_tests({path}) is empty and no test file mentions these functions"),
                },
            ],
        );
        f.rule_id = Some("testing/no-related-tests".into());
        findings.push(f);
    }
    input
        .emitter
        .emit(AgentStep::Analyze { analyzer: "missing_tests".into(), candidates: (findings.len() + coverage_notes.len()) as u32 })
        .await;
    Ok(AgentOutput { findings, notes: coverage_notes })
}

/// Same-file tests: Rust `#[cfg(test)]` modules that mention `name`.
fn inline_test_mentions(lines: &[&str], lang: mantis_core::Language, name: &str) -> bool {
    if lang != mantis_core::Language::Rust {
        return false;
    }
    let Some(start) = lines.iter().position(|l| l.trim_start().starts_with("#[cfg(test)]")) else { return false };
    lines[start..].iter().any(|l| crate::util::find_word(l, name).is_some())
}

async fn blocked(input: &AgentInput, targets: &[Finding], reason: &str) -> Result<AgentOutput> {
    let text = format!("blocked: {reason}; {} High+ candidate(s) not runtime-validated", targets.len());
    input.emitter.note(text.clone()).await;
    for t in targets {
        input.ws.add_verification(Verification {
            fingerprint: t.fingerprint.clone(),
            outcome: TestOutcome::Blocked,
            evidence: None,
            detail: reason.to_string(),
        });
    }
    Ok(AgentOutput { findings: vec![], notes: vec![note(text)] })
}

async fn verify(input: &AgentInput) -> Result<AgentOutput> {
    let ws = &input.ws;
    let mut seen = std::collections::BTreeSet::new();
    let mut targets: Vec<Finding> = input
        .prior
        .iter()
        .flat_map(|r| r.findings.iter())
        .filter(|f| {
            f.status == FindingStatus::Open && f.severity.rank() >= Severity::High.rank() && f.source != FindingSource::RuntimeReproduced
        })
        .filter(|f| seen.insert(f.fingerprint.clone()))
        .cloned()
        .collect();
    targets.sort_by(|a, b| b.severity.rank().cmp(&a.severity.rank()).then(b.confidence.value().total_cmp(&a.confidence.value())));
    targets.truncate(MAX_VERIFY);
    if targets.is_empty() {
        input.emitter.note("no High+ candidates to validate at runtime").await;
        return Ok(AgentOutput::default());
    }
    if !ws.request.config.runtime_validation {
        return blocked(input, &targets, "runtime validation is disabled in the review config").await;
    }
    let Some(executor) = ws.executor.clone() else {
        return blocked(input, &targets, "no sandbox executor configured").await;
    };
    if !executor.available().await {
        return blocked(input, &targets, "sandbox executor unavailable (e.g. Docker daemon not reachable)").await;
    }
    let Some(workdir) = ws.sandbox_workdir.clone() else {
        return blocked(input, &targets, "no checkout of the PR head available for the sandbox").await;
    };
    let knowledge = ws.ctx.knowledge();
    let Some(command) = knowledge.test_commands.first().cloned() else {
        return blocked(input, &targets, "no test command detected for this repository").await;
    };
    let lang = ws.analysis.files.iter().find(|f| f.is_code()).map(|f| f.language).unwrap_or(mantis_core::Language::Unknown);
    let image = tc::image_for(knowledge, lang);
    let mut notes = vec![];

    // 1. Existing suite at head. A failure is attributed to a finding only when a
    //    stack frame of the failing output lies inside the symbol the finding points at.
    let mut findings = vec![];
    let mut reproduced = std::collections::BTreeSet::new();
    let suite = executor.run(tc::spec(TestRunKind::ExistingSuite, &workdir, &image, &command, vec![], None)).await;
    match suite {
        Ok(exec) if exec.outcome == TestOutcome::Blocked => {
            let reason = exec.blocker.clone().unwrap_or_else(|| "executor reported blocked".into());
            return blocked(input, &targets, &reason).await;
        }
        Ok(exec) => {
            let t = format!("existing suite `{command}`: {:?} (exit {:?}, {} ms)", exec.outcome, exec.exit_code, exec.duration_ms);
            input.emitter.note(t.clone()).await;
            notes.push(AgentNote { location: None, text: t, evidence: vec![tc::execution_evidence(&exec)] });
            if exec.outcome == TestOutcome::Failed {
                let frames = tc::stack_frames(&format!("{}\n{}", exec.stdout, exec.stderr));
                for t in &targets {
                    let Some((sym, frame)) = tc::frame_in_finding(ws.ctx.as_ref(), t, &frames).await else { continue };
                    let ev = tc::execution_evidence(&exec);
                    let mut f = t.clone();
                    f.id = mantis_core::FindingId::new();
                    f.source = FindingSource::RuntimeReproduced;
                    f.agents = vec![AgentKind::Testing];
                    f.confidence = mantis_core::Confidence::new(t.confidence.value().max(0.9));
                    f.evidence.push(ev.clone());
                    f.body = format!(
                        "{}\n\nRuntime evidence: the existing test suite (`{command}`) fails at the PR head with a stack frame inside `{sym}` ({}:{}).",
                        t.body, frame.0, frame.1
                    );
                    let msg = format!("existing-suite failure traced into `{sym}` ({}:{}) for `{}`", frame.0, frame.1, t.title);
                    input.emitter.note(msg.clone()).await;
                    ws.add_verification(Verification {
                        fingerprint: t.fingerprint.clone(),
                        outcome: TestOutcome::Failed,
                        evidence: Some(ev),
                        detail: msg,
                    });
                    reproduced.insert(t.fingerprint.clone());
                    findings.push(f);
                }
            }
        }
        Err(e) => return blocked(input, &targets, &format!("executor error: {e}")).await,
    }

    // 2. Reproduction per remaining target.
    for t in targets.iter().filter(|t| !reproduced.contains(&t.fingerprint)) {
        let code = ws
            .ctx
            .read_lines(&t.location.path, LineRange::new(t.location.lines.start.saturating_sub(20).max(1), t.location.lines.end + 20))
            .await?
            .unwrap_or_default();
        let system = "You are the testing agent of MANTIS. Write ONE minimal test that FAILS if the reported defect is real and PASSES once it is fixed. \
            Use the repository's existing test framework; put the file at a new path. Give the exact shell command that runs only this test (or null to use the default suite command). \
            If a meaningful reproduction is not possible, return an empty files list. Reply with JSON only.";
        let user = format!(
            "Test command: {command}\nFinding: {} ({:?}, {:?})\n{}\nLocation: {}:{}-{}\n\nCode:\n{code}",
            t.title, t.category, t.severity, t.body, t.location.path, t.location.lines.start, t.location.lines.end
        );
        let req = CompletionRequest::new("testing.generate_test", system, user)
            .with_schema(schemas::generate_test_schema())
            .with_metadata(json!({"fingerprint": t.fingerprint, "title": t.title}));
        let resp = match ws.client("testing").complete(req).await {
            Ok(r) => r,
            Err(e) => {
                input.emitter.note(format!("no reproduction for `{}`: test generation failed ({e})", t.title)).await;
                continue;
            }
        };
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
        let v = resp.json.clone().unwrap_or_default();
        let files: Vec<(String, String)> = v["files"]
            .as_array()
            .map(|a| a.iter().filter_map(|f| Some((f["path"].as_str()?.to_string(), f["content"].as_str()?.to_string()))).collect())
            .unwrap_or_default();
        if files.is_empty() {
            let msg =
                format!("no reproduction test generated for `{}` ({}); finding not runtime-validated", t.title, resp.provider_label());
            input.emitter.note(msg.clone()).await;
            notes.push(note(msg));
            continue;
        }
        let cmd = v["command"].as_str().map(str::to_string).unwrap_or_else(|| command.clone());
        let exec = match executor.run(tc::spec(TestRunKind::Reproduction, &workdir, &image, &cmd, files, Some(t.fingerprint.clone()))).await
        {
            Ok(e) => e,
            Err(e) => {
                input.emitter.note(format!("reproduction for `{}` could not run: {e}", t.title)).await;
                continue;
            }
        };
        let ev = tc::execution_evidence(&exec);
        let msg = format!("reproduction for `{}`: {:?} (exit {:?})", t.title, exec.outcome, exec.exit_code);
        input.emitter.note(msg.clone()).await;
        match exec.outcome {
            TestOutcome::Failed => {
                let mut f = t.clone();
                f.id = mantis_core::FindingId::new();
                f.source = FindingSource::RuntimeReproduced;
                f.agents = vec![AgentKind::Testing];
                f.confidence = mantis_core::Confidence::new(t.confidence.value().max(0.9));
                f.evidence.push(ev.clone());
                f.body = format!("{}\n\nReproduced at runtime: a generated test fails against the PR head (`{cmd}`).", t.body);
                findings.push(f);
                ws.add_verification(Verification {
                    fingerprint: t.fingerprint.clone(),
                    outcome: TestOutcome::Failed,
                    evidence: Some(ev),
                    detail: msg.clone(),
                });
            }
            outcome => {
                let detail = match outcome {
                    TestOutcome::Blocked => format!("blocked: {}", exec.blocker.clone().unwrap_or_default()),
                    _ => msg.clone(),
                };
                ws.add_verification(Verification { fingerprint: t.fingerprint.clone(), outcome, evidence: Some(ev), detail });
            }
        }
        notes.push(note(msg));
    }
    Ok(AgentOutput { findings, notes })
}
