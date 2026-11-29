//! Result files: `<label>.json` (everything, including every finding) and
//! `<label>.md` (human-readable summary).

use crate::score::{CaseResult, Metrics, Rate, LINE_TOLERANCE};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meta {
    pub tool: String,
    pub label: String,
    pub started_at: String,
    pub cases: usize,
    pub cases_digest: String,
    pub mantis_commit: Option<String>,
    pub providers: Vec<String>,
    pub mock_only: bool,
    pub line_tolerance: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub meta: Meta,
    /// Every finding the tool reported.
    pub metrics: Metrics,
    /// Only findings of severity medium or higher (MANTIS's default inline profile).
    pub metrics_medium_plus: Metrics,
    pub results: Vec<CaseResult>,
    /// Raw findings per case, exactly as scored.
    pub findings: BTreeMap<String, Vec<crate::score::ReportedFinding>>,
}

fn rate(r: &Rate) -> String {
    format!("{:.1}% ({}/{})", r.pct(), r.hit, r.total)
}

pub fn markdown(r: &Report) -> String {
    let m = &r.metrics;
    let mut s = format!("# Planted-bug benchmark — {}\n\n", r.meta.label);
    if r.meta.mock_only {
        s.push_str(
            "> **Deterministic mock provider — not real model analysis.** Every model role ran on MANTIS's mock provider, \
             so these numbers measure the static analyzers only.\n\n",
        );
    }
    s.push_str(&format!(
        "Tool `{}` · {} cases (digest `{}`) · started {} · providers: {} · MANTIS commit {}\n\n",
        r.meta.tool,
        r.meta.cases,
        r.meta.cases_digest,
        r.meta.started_at,
        if r.meta.providers.is_empty() { "n/a".into() } else { r.meta.providers.join(", ") },
        r.meta.mantis_commit.as_deref().unwrap_or("n/a")
    ));
    let mm = &r.metrics_medium_plus;
    s.push_str("| Metric | All findings | Medium+ only |\n|---|---|---|\n");
    s.push_str(&format!("| Recall (planted bugs found) | {} | {} |\n", rate(&m.recall), rate(&mm.recall)));
    s.push_str(&format!("| Precision (findings that detect a planted bug) | {} | {} |\n", rate(&m.precision), rate(&mm.precision)));
    s.push_str(&format!("| F1 | {:.3} | {:.3} |\n", m.f1, mm.f1));
    s.push_str(&format!("| Near misses (right line, wrong reason) | {} | {} |\n", m.near_misses, mm.near_misses));
    s.push_str(&format!("| Clean PRs with any finding | {} | {} |\n", rate(&m.clean_pr_false_alarm), rate(&mm.clean_pr_false_alarm)));
    s.push_str(&format!("| Findings per PR | {:.2} | {:.2} |\n", m.findings_per_pr, mm.findings_per_pr));
    s.push_str(&format!("| Cases that errored | {} | {} |\n\n", m.errors, mm.errors));
    s.push_str(&format!(
        "Matching: a finding detects a bug when it is on the bug's file, its line range ±{} lines contains the bug's line, \
         and its category is one of the bug's accepted categories (uncategorised findings match on location). \
         Every other finding is a false positive. *Medium+ only* drops low/info findings, which MANTIS's default profile \
         does not post inline. See `bench/README.md`.\n\n",
        r.meta.line_tolerance
    ));
    s.push_str("## Recall by language\n\n| Language | Recall |\n|---|---|\n");
    for (k, v) in &m.recall_by_language {
        s.push_str(&format!("| {k} | {} |\n", rate(v)));
    }
    s.push_str("\n## Recall by category (primary ground-truth category)\n\n| Category | Recall |\n|---|---|\n");
    for (k, v) in &m.recall_by_category {
        s.push_str(&format!("| {k} | {} |\n", rate(v)));
    }
    s.push_str(
        "\n## Per case (all findings)\n\n| Case | Kind | Detected | Near miss | Findings | False positives |\n|---|---|---|---|---|---|\n",
    );
    for c in &r.results {
        s.push_str(&format!(
            "| `{}` | {} | {} | {} | {} | {}{} |\n",
            c.id,
            c.kind,
            if c.kind == "clean" {
                "—"
            } else if c.detected {
                "yes"
            } else {
                "no"
            },
            if c.near_miss { "yes" } else { "—" },
            c.findings,
            c.false_positives,
            c.error.as_deref().map(|e| format!(" · error: {}", e.chars().take(80).collect::<String>())).unwrap_or_default()
        ));
    }
    s
}

pub fn line_tolerance() -> u32 {
    LINE_TOLERANCE
}
