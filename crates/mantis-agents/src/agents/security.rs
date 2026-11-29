//! **Security agent.** Responsibility: injection (SQL, command, path),
//! hardcoded secrets, authentication/authorization gaps, insecure
//! configuration (TLS, CORS, weak hashing), dynamic code evaluation and
//! vulnerable dependencies.
//!
//! Context expansion: changed hunks + enclosing handlers; for routes missing
//! auth, the middleware symbol and its usages across the repo (graph +
//! search) to confirm siblings really use it; for manifests, the declared
//! dependency set. Model role: `security` (judge + investigate).

use super::{common, Agent, AgentInput, AgentOutput, TaskSpec};
use crate::bug_detection::FileView;
use crate::orchestrator::workspace::ReviewWorkspace;
use crate::security::{self as sec, deps};
use async_trait::async_trait;
use mantis_core::{AgentKind, AgentNote, AgentStep, Evidence, Result, TaskScope};

pub struct SecurityAgent;

const RESPONSIBILITY: &str = "injection (SQL, command, path traversal), hardcoded secrets, authentication and authorization gaps, insecure configuration (TLS verification, CORS, weak password hashing), dynamic code evaluation and vulnerable dependencies.";

#[async_trait]
impl Agent for SecurityAgent {
    fn kind(&self) -> AgentKind {
        AgentKind::Security
    }

    fn plan(&self, ws: &ReviewWorkspace) -> Vec<TaskSpec> {
        let mut specs =
            common::file_group_specs(ws, AgentKind::Security, "Look for security issues", 90, |f| !f.is_manifest() && !f.diff.is_binary);
        if ws.analysis.files.iter().any(|f| f.is_manifest() && f.head.is_some() && !f.added_lines.is_empty()) {
            specs.push(TaskSpec::new(
                "security:deps",
                TaskScope::ChangeSet,
                "Check added/updated dependencies against known advisories",
                85,
            ));
        }
        specs
    }

    async fn investigate(&self, input: AgentInput) -> Result<AgentOutput> {
        let ws = input.ws.clone();
        if matches!(input.task.scope, TaskScope::ChangeSet) {
            let manifests: Vec<_> = ws.analysis.files.iter().filter(|f| f.is_manifest() && f.head.is_some()).collect();
            let mut findings = vec![];
            let mut n_deps = 0;
            for fc in &manifests {
                let view = FileView::from_change(fc);
                n_deps += deps::added_dependencies(&view).len();
                findings.extend(deps::vulnerable_dependencies(&view).into_iter().map(|c| c.into_finding(AgentKind::Security)));
            }
            input.emitter.emit(AgentStep::Analyze { analyzer: "vulnerable_dependencies".into(), candidates: findings.len() as u32 }).await;
            let note = AgentNote {
                location: None,
                text: format!(
                    "Checked {n_deps} added/updated dependency declaration(s) in {} manifest(s) against {} sample advisories. {}",
                    manifests.len(),
                    deps::ADVISORIES.len(),
                    deps::OSV_NOTE
                ),
                evidence: vec![],
            };
            input.emitter.note(note.text.clone()).await;
            let context = common::scoped_context(&input, &manifests).await;
            let judged = common::judge(&input, "security", RESPONSIBILITY, findings, &context).await?;
            return Ok(AgentOutput { findings: judged, notes: vec![note] });
        }

        let files = common::scope_files(&ws, &input.task.scope);
        let mut findings = common::run_static(&input, &files, &sec::analyzers(), |_| false).await;

        // Corroborate "route missing auth" with the graph: does the middleware exist and where is it used?
        for f in findings.iter_mut().filter(|f| f.rule_id.as_deref() == Some("security/route-missing-auth")) {
            let token = f.body.split("protected by `").nth(1).and_then(|s| s.split('`').next()).unwrap_or("").to_string();
            let name = token.split(['(', '.']).next().unwrap_or("").to_string();
            if name.is_empty() {
                continue;
            }
            if let Some(sym) = input.tools.find_symbols(&name, 3).await.unwrap_or_default().into_iter().next() {
                f.evidence.push(Evidence::Relationship {
                    from: format!("{}:{}", f.location.path, f.location.lines.start),
                    to: sym.id.clone(),
                    relation: "sibling routes are guarded by".into(),
                });
            }
            let uses = input.tools.search(&name, 30).await.unwrap_or_default();
            if !uses.is_empty() {
                f.evidence.push(Evidence::Rule {
                    rule_id: "security/route-missing-auth".into(),
                    detail: format!("`{name}` appears {} time(s) in the repository", uses.len()),
                });
            }
        }

        let context = common::scoped_context(&input, &files).await;
        let judged = common::judge(&input, "security", RESPONSIBILITY, findings, &context).await?;
        let extra = common::investigate(&input, "security", RESPONSIBILITY, &files, &context, &judged, "").await?;
        let mut all = judged;
        all.extend(extra);
        Ok(AgentOutput { findings: all, notes: vec![] })
    }
}
