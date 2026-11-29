//! Scoring: tool-neutral. Any reviewer's output can be scored as long as it
//! is converted to [`ReportedFinding`]s per case.
//!
//! Matching rule (published in `bench/README.md`): a finding *detects* a
//! planted bug when (1) it is on the bug's file and its line range, widened
//! by [`LINE_TOLERANCE`] lines on each side, contains the bug's line, and (2)
//! its category is one of the bug's accepted categories — or it has no
//! category (tools that do not classify are matched on location only).
//! A finding at the location with another category is a *near miss* (it
//! points at the right place for the wrong reason) and counts as a false
//! positive, like every other finding that detects no planted bug. Each bug
//! case contains exactly one defect and clean cases none.

use crate::case::Case;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const LINE_TOLERANCE: u32 = 3;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReportedFinding {
    pub path: String,
    pub line: u32,
    #[serde(default)]
    pub end_line: Option<u32>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub severity: Option<String>,
    #[serde(default)]
    pub title: String,
}

impl ReportedFinding {
    pub fn detects(&self, bug: &crate::case::PlantedBug) -> bool {
        self.matches(&bug.path, bug.line) && self.category.as_ref().is_none_or(|c| bug.categories.contains(c))
    }

    /// Severity at or above `medium` (what MANTIS's default profile posts inline);
    /// findings without a severity are kept.
    pub fn medium_or_higher(&self) -> bool {
        self.severity.as_deref().is_none_or(|s| matches!(s, "critical" | "high" | "medium"))
    }

    pub fn matches(&self, path: &str, line: u32) -> bool {
        let end = self.end_line.unwrap_or(self.line).max(self.line);
        self.path.trim_start_matches("./") == path && self.line.saturating_sub(LINE_TOLERANCE) <= line && line <= end + LINE_TOLERANCE
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseResult {
    pub id: String,
    pub language: String,
    pub kind: String,
    pub categories: Vec<String>,
    pub detected: bool,
    /// A finding at the bug's location with a non-accepted category.
    pub near_miss: bool,
    pub findings: usize,
    pub false_positives: usize,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub matched_title: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Rate {
    pub hit: usize,
    pub total: usize,
}

impl Rate {
    pub fn pct(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            100.0 * self.hit as f64 / self.total as f64
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Metrics {
    /// Planted bugs detected / planted bugs.
    pub recall: Rate,
    /// Findings that detect a planted bug / all findings.
    pub precision: Rate,
    pub f1: f64,
    /// Bug cases where a finding hit the location for the wrong reason.
    pub near_misses: usize,
    /// Clean PRs with at least one finding / clean PRs.
    pub clean_pr_false_alarm: Rate,
    pub findings_per_pr: f64,
    pub errors: usize,
    pub recall_by_language: BTreeMap<String, Rate>,
    pub recall_by_category: BTreeMap<String, Rate>,
}

pub fn score_case(case: &Case, findings: &[ReportedFinding], error: Option<String>) -> CaseResult {
    let mut detected = false;
    let mut near_miss = false;
    let mut matched_title = None;
    if let Some(bug) = case.bugs.first() {
        if let Some(f) = findings.iter().find(|f| f.detects(bug)) {
            detected = true;
            matched_title = Some(f.title.clone());
        } else {
            near_miss = findings.iter().any(|f| f.matches(&bug.path, bug.line));
        }
    }
    // Several findings on the same planted bug are all true positives (duplicates, not noise).
    let false_positives = findings.iter().filter(|f| !case.bugs.iter().any(|b| f.detects(b))).count();
    CaseResult {
        id: case.id.clone(),
        language: case.language.clone(),
        kind: case.kind.clone(),
        categories: case.bugs.first().map(|b| b.categories.clone()).unwrap_or_default(),
        detected,
        near_miss,
        findings: findings.len(),
        false_positives,
        error,
        matched_title,
    }
}

pub fn aggregate(results: &[CaseResult]) -> Metrics {
    let mut m = Metrics::default();
    let mut total_findings = 0;
    for r in results {
        total_findings += r.findings;
        if r.error.is_some() {
            m.errors += 1;
        }
        if r.kind == "clean" {
            m.clean_pr_false_alarm.total += 1;
            if r.findings > 0 {
                m.clean_pr_false_alarm.hit += 1;
            }
        } else {
            m.recall.total += 1;
            let lang = m.recall_by_language.entry(r.language.clone()).or_default();
            lang.total += 1;
            let cat = m.recall_by_category.entry(r.categories.first().cloned().unwrap_or_default()).or_default();
            cat.total += 1;
            if r.detected {
                m.recall.hit += 1;
                lang.hit += 1;
                cat.hit += 1;
            }
            if r.near_miss {
                m.near_misses += 1;
            }
        }
        m.precision.total += r.findings;
        m.precision.hit += r.findings - r.false_positives;
    }
    let (p, rc) = (m.precision.pct() / 100.0, m.recall.pct() / 100.0);
    m.f1 = if p + rc > 0.0 { 2.0 * p * rc / (p + rc) } else { 0.0 };
    m.findings_per_pr = if results.is_empty() { 0.0 } else { total_findings as f64 / results.len() as f64 };
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::{Case, CaseFile, PlantedBug};

    fn case(kind: &str) -> Case {
        Case {
            id: "x".into(),
            language: "python".into(),
            kind: kind.into(),
            title: "t".into(),
            description: String::new(),
            files: vec![CaseFile { path: "a.py".into(), base: None, head: "x\n".into() }],
            bugs: if kind == "bug" {
                vec![PlantedBug {
                    path: "a.py".into(),
                    line_contains: "x".into(),
                    categories: vec!["injection".into()],
                    severity: "high".into(),
                    summary: String::new(),
                    line: 10,
                }]
            } else {
                vec![]
            },
        }
    }

    fn f(path: &str, line: u32, cat: Option<&str>) -> ReportedFinding {
        ReportedFinding { path: path.into(), line, end_line: None, category: cat.map(String::from), severity: None, title: "t".into() }
    }

    #[test]
    fn matching_and_metrics() {
        let c = case("bug");
        // within tolerance, right category → detected; one unrelated finding → 1 FP
        let r = score_case(&c, &[f("a.py", 12, Some("injection")), f("a.py", 40, None)], None);
        assert!(r.detected && !r.near_miss);
        assert_eq!((r.findings, r.false_positives), (2, 1));
        // right place, wrong reason: near miss + false positive; uncategorised findings match on location
        let near = score_case(&c, &[f("a.py", 9, Some("missing_tests"))], None);
        assert!(!near.detected && near.near_miss);
        assert_eq!(near.false_positives, 1);
        assert!(score_case(&c, &[f("a.py", 10, None)], None).detected);
        let miss = score_case(&c, &[f("a.py", 20, None), f("b.py", 10, None)], None);
        assert!(!miss.detected);
        assert_eq!(miss.false_positives, 2);
        let clean = score_case(&case("clean"), &[], None);
        let noisy = score_case(&case("clean"), &[f("a.py", 1, None)], None);
        let m = aggregate(&[r, miss, clean, noisy]);
        assert_eq!((m.recall.hit, m.recall.total), (1, 2));
        assert_eq!((m.precision.hit, m.precision.total), (1, 5));
        assert_eq!((m.clean_pr_false_alarm.hit, m.clean_pr_false_alarm.total), (1, 2));
        assert!((m.f1 - 2.0 * 0.2 * 0.5 / 0.7).abs() < 1e-9);
    }
}
