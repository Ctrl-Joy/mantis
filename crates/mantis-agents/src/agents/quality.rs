//! **Code Quality agent.** Responsibility: repository rules and conventions,
//! leftover TODO/FIXME and debug output, very long new functions.
//!
//! Custom rules: rules recognisable as simple banned patterns ("do not use
//! console.log") are enforced statically; all other natural-language rules
//! in scope are checked through the `quality` model role (the mock returns
//! none). Context expansion: conventions and instruction files from the
//! knowledge base. Model role: `quality` (judge + rule investigation).

use super::{common, Agent, AgentInput, AgentOutput, TaskSpec};
use crate::bug_detection::{quality, FileView};
use crate::orchestrator::workspace::ReviewWorkspace;
use crate::util::glob_match;
use async_trait::async_trait;
use mantis_core::{AgentKind, AgentStep, Result};

pub struct QualityAgent;

const RESPONSIBILITY: &str =
    "repository rules and conventions, leftover TODO/FIXME markers and debug output, duplicated or overly long code.";

#[async_trait]
impl Agent for QualityAgent {
    fn kind(&self) -> AgentKind {
        AgentKind::Quality
    }

    fn plan(&self, ws: &ReviewWorkspace) -> Vec<TaskSpec> {
        common::file_group_specs(ws, AgentKind::Quality, "Check rules, conventions and code hygiene", 30, |f| f.is_code())
    }

    async fn investigate(&self, input: AgentInput) -> Result<AgentOutput> {
        let ws = input.ws.clone();
        let files = common::scope_files(&ws, &input.task.scope);
        let mut findings = common::run_static(&input, &files, &quality::analyzers(), |_| false).await;
        let mut n_rules = 0;
        for fc in files.iter().filter(|f| f.head.is_some()) {
            let view = FileView::from_change(fc);
            let cs = quality::custom_rules(&view, &ws.request.rules, &ws.request.config.rules);
            n_rules += cs.len();
            findings.extend(cs.into_iter().map(|c| c.into_finding(AgentKind::Quality)));
        }
        input.emitter.emit(AgentStep::Analyze { analyzer: "custom_rules".into(), candidates: n_rules as u32 }).await;

        let context = common::scoped_context(&input, &files).await;
        let judged = common::judge(&input, "quality", RESPONSIBILITY, findings, &context).await?;

        // Natural-language rules that are not simple banned patterns go to the model.
        let rules: Vec<String> = ws
            .request
            .rules
            .iter()
            .filter(|r| r.enabled && quality::banned_pattern(&r.text).is_none())
            .filter(|r| r.scope.is_empty() || files.iter().any(|f| r.scope.iter().any(|g| glob_match(g, &f.path))))
            .map(|r| format!("- [{}] ({:?}) {}", r.id, r.severity, r.text))
            .chain(ws.request.config.rules.iter().filter(|t| quality::banned_pattern(t).is_none()).map(|t| format!("- [config] {t}")))
            .collect();
        let mut extra = vec![];
        if !rules.is_empty() {
            let conventions: Vec<String> = ws.ctx.knowledge().conventions.iter().take(20).map(|c| format!("- {c}")).collect();
            let prompt = format!(
                "## Repository rules to enforce (report violations as category custom_rule)\n{}\n\n## Conventions\n{}\n",
                rules.join("\n"),
                conventions.join("\n")
            );
            extra = common::investigate(&input, "quality", RESPONSIBILITY, &files, &context, &judged, &prompt).await?;
        }
        let mut all = judged;
        all.extend(extra);
        Ok(AgentOutput { findings: all, notes: vec![] })
    }
}
