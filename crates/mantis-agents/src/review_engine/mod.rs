//! Aggregation pipeline: normalize → dedupe → conflict resolution →
//! validation → max_comments cap → resolution tracking → summary, per-file
//! summaries, merge score and Mermaid diagram.

pub mod dedupe;
pub mod summary;
pub mod validate;

use crate::orchestrator::workspace::ReviewWorkspace;
use mantis_core::{
    AgentResult, Confidence, Finding, FindingSource, FindingStatus, ReviewOutcome, ReviewStats, TestOutcome, ValidationCheck,
    ValidationReport,
};

pub struct Aggregated {
    pub outcome: ReviewOutcome,
    pub resolved_fingerprints: Vec<String>,
    pub still_open_fingerprints: Vec<String>,
}

pub async fn aggregate(ws: &ReviewWorkspace, results: &[AgentResult], cancelled: bool) -> Aggregated {
    let mut stats = ReviewStats::default();
    let raw: Vec<Finding> = results.iter().flat_map(|r| r.findings.iter().cloned()).map(dedupe::normalize).collect();
    stats.candidates = raw.len() as u32;
    let (merged, dups) = dedupe::dedupe(raw);
    stats.duplicates_merged = dups;

    // Conflict resolution with runtime verdicts.
    let verifications = ws.verifications();
    let mut accepted = vec![];
    let mut rejected = vec![];
    let mut validator = validate::Validator::new(ws.ctx.as_ref(), &ws.request);
    for mut f in merged {
        if f.status == FindingStatus::Rejected {
            if f.validation.is_none() {
                f.validation = Some(ValidationReport {
                    passed: false,
                    checks: vec![ValidationCheck { name: "model_judge".into(), passed: false, detail: "rejected by model judge".into() }],
                });
            }
            rejected.push(f);
            continue;
        }
        let mut pre = vec![];
        if f.source == FindingSource::RuntimeReproduced {
            f.confidence = Confidence::new(f.confidence.value().max(0.9));
            pre.push(ValidationCheck {
                name: "runtime_reproduction".into(),
                passed: true,
                detail: "reproduced: generated test fails at head".into(),
            });
        } else {
            for v in verifications.iter().filter(|v| v.fingerprint == f.fingerprint) {
                match v.outcome {
                    TestOutcome::Passed => {
                        f.confidence = Confidence::new(f.confidence.value() * 0.5);
                        if let Some(e) = &v.evidence {
                            f.evidence.push(e.clone());
                        }
                        pre.push(ValidationCheck {
                            name: "runtime_reproduction".into(),
                            passed: true,
                            detail: "reproduction test PASSED at head (not reproduced); confidence ×0.5".into(),
                        });
                    }
                    TestOutcome::Failed => {}
                    other => pre.push(ValidationCheck {
                        name: "runtime_reproduction".into(),
                        passed: true,
                        detail: format!("not validated ({other:?}): {}", v.detail),
                    }),
                }
            }
        }
        if validator.validate(&mut f, pre).await {
            accepted.push(f);
        } else {
            f.status = FindingStatus::Rejected;
            stats.rejected_by_validation += 1;
            rejected.push(f);
        }
    }

    // Rank and cap.
    accepted.sort_by(|a, b| {
        let ka = a.severity.rank() as f32 * a.confidence.value() + a.severity.rank() as f32;
        let kb = b.severity.rank() as f32 * b.confidence.value() + b.severity.rank() as f32;
        kb.total_cmp(&ka)
    });
    let cap = ws.request.config.max_comments as usize;
    if accepted.len() > cap {
        for mut f in accepted.split_off(cap) {
            f.status = FindingStatus::Rejected;
            if let Some(v) = f.validation.as_mut() {
                v.passed = false;
                v.checks.push(ValidationCheck {
                    name: "max_comments".into(),
                    passed: false,
                    detail: format!("beyond the max_comments cap of {cap}"),
                });
            }
            stats.rejected_by_validation += 1;
            rejected.push(f);
        }
    }
    stats.runtime_reproduced = accepted.iter().filter(|f| f.source == FindingSource::RuntimeReproduced).count() as u32;

    let current: std::collections::BTreeSet<&str> = accepted.iter().map(|f| f.fingerprint.as_str()).collect();
    let (still, resolved): (Vec<String>, Vec<String>) =
        ws.request.previous_fingerprints.iter().cloned().partition(|p| current.contains(p.as_str()));

    let s = summary::summarize(ws, &accepted, &resolved, cancelled).await;
    Aggregated {
        outcome: ReviewOutcome {
            summary: s.summary,
            file_summaries: s.file_summaries,
            merge_score: summary::merge_score(&accepted),
            diagram: if ws.request.config.include_diagram { summary::diagram(ws).await } else { None },
            findings: accepted,
            rejected,
            stats,
        },
        resolved_fingerprints: resolved,
        still_open_fingerprints: still,
    }
}
