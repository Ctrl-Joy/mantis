//! Finding validation: every check is recorded on the finding; failures
//! move it to `rejected` (never silently dropped).

use crate::util::snippet_matches;
use mantis_core::{
    AgentKind, CodeContext, Evidence, FileChangeKind, Finding, FindingCategory as C, ReviewRequest, Severity, Strictness, ValidationCheck,
};
use std::collections::HashMap;

/// Logic and security categories are never suppressed by learning.
pub fn is_protected(c: C) -> bool {
    matches!(
        c,
        C::LogicError
            | C::NullReference
            | C::Concurrency
            | C::ErrorHandling
            | C::EdgeCase
            | C::StateManagement
            | C::Regression
            | C::Injection
            | C::SecretExposure
            | C::InsecureConfig
            | C::VulnerableDependency
            | C::AuthN
            | C::AuthZ
            | C::Database
            | C::ResourceLeak
    )
}

pub struct Validator<'a> {
    ctx: &'a dyn CodeContext,
    req: &'a ReviewRequest,
    files: HashMap<String, Option<String>>,
}

fn check(name: &str, passed: bool, detail: impl Into<String>) -> ValidationCheck {
    ValidationCheck { name: name.into(), passed, detail: detail.into() }
}

impl<'a> Validator<'a> {
    pub fn new(ctx: &'a dyn CodeContext, req: &'a ReviewRequest) -> Self {
        Self { ctx, req, files: HashMap::new() }
    }

    async fn file(&mut self, path: &str) -> Option<String> {
        if !self.files.contains_key(path) {
            let content = self.ctx.read_file(path).await.ok().flatten();
            self.files.insert(path.to_string(), content);
        }
        self.files.get(path).cloned().flatten()
    }

    fn commentable(&self, path: &str, start: u32, end: u32) -> bool {
        self.req
            .changes
            .files
            .iter()
            .filter(|d| d.path.trim_start_matches("./") == path)
            .any(|d| (start..=end).any(|l| d.is_commentable(l)))
    }

    fn deleted_in_change(&self, path: &str) -> bool {
        self.req.changes.files.iter().any(|d| d.path == path && d.change == FileChangeKind::Deleted)
    }

    /// Run all checks; mutates severity for evidence-strength downgrades. Returns passed.
    pub async fn validate(&mut self, f: &mut Finding, mut checks: Vec<ValidationCheck>) -> bool {
        let cfg = &self.req.config;
        // 1. location exists at head
        let path = f.location.path.clone();
        let content = self.file(&path).await;
        let n_lines = content.as_deref().map(|c| c.lines().count() as u32).unwrap_or(0);
        let exists = content.is_some() && f.location.lines.start >= 1 && f.location.lines.end <= n_lines.max(1) && n_lines > 0;
        checks.push(check(
            "location_exists",
            exists,
            if exists {
                format!("{path}:{}-{} exists at head", f.location.lines.start, f.location.lines.end)
            } else if content.is_none() {
                format!("{path} does not exist at head")
            } else {
                format!("lines {}-{} outside file ({n_lines} lines)", f.location.lines.start, f.location.lines.end)
            },
        ));

        // 2. quoted code matches the file
        let mut code_ok = true;
        let mut details = vec![];
        let code_ev: Vec<(String, u32, u32, String)> = f
            .evidence
            .iter()
            .filter_map(|e| match e {
                Evidence::Code { location, snippet } => {
                    Some((location.path.clone(), location.lines.start, location.lines.end, snippet.clone()))
                }
                _ => None,
            })
            .collect();
        for (p, s, e, snippet) in &code_ev {
            let text = self.file(p).await;
            let ok = text.as_deref().is_some_and(|t| {
                let lines: Vec<&str> = t.lines().collect();
                let lo = s.saturating_sub(3) as usize;
                let hi = ((*e + 2) as usize).min(lines.len());
                lo < hi && snippet_matches(snippet, &lines[lo..hi].join("\n"))
            });
            if !ok {
                code_ok = false;
                let shown: String = snippet.chars().take(80).collect();
                details.push(format!("quoted snippet not found at {p}:{s}-{e}: `{shown}`"));
            }
        }
        checks.push(check(
            "snippet_matches",
            code_ok,
            if code_ev.is_empty() {
                "no code evidence".into()
            } else if code_ok {
                format!("{} code quote(s) match the head revision", code_ev.len())
            } else {
                details.join("; ")
            },
        ));

        // 3. anchorable in the diff
        let anchored = self.commentable(&path, f.location.lines.start, f.location.lines.end);
        let related_anchor =
            f.related.iter().any(|r| self.commentable(&r.path, r.lines.start, r.lines.end) || self.deleted_in_change(&r.path));
        checks.push(check(
            "anchorable",
            anchored || related_anchor,
            if anchored {
                "location is visible in the diff".to_string()
            } else if related_anchor {
                "cross-file finding: a related location is in the diff".into()
            } else {
                "neither the location nor a related location is part of the diff".into()
            },
        ));

        // 4. evidence strength
        let strong = f.evidence.iter().any(|e| !matches!(e, Evidence::Reasoning { .. }));
        if f.severity.rank() >= Severity::High.rank() && !strong {
            let was = f.severity;
            f.severity = Severity::Medium;
            checks.push(check("evidence_strength", true, format!("downgraded {was:?} → Medium: only model reasoning supports it")));
        } else {
            checks.push(check(
                "evidence_strength",
                true,
                if strong { "has non-reasoning evidence" } else { "reasoning-only evidence (below High)" },
            ));
        }

        // 5. confidence / severity thresholds per strictness (👍'd kinds of comment get a lower bar)
        let base_conf = match cfg.strictness {
            Strictness::Low => cfg.min_confidence.max(0.7),
            _ => cfg.min_confidence,
        };
        let endorsed = self.req.tuning.endorsed_match(f.category, &f.title).is_some();
        let min_conf = if endorsed { (base_conf - mantis_core::feedback::ENDORSED_CONFIDENCE_BONUS).max(0.0) } else { base_conf };
        let c = f.confidence.value();
        checks.push(check("min_confidence", c + 1e-6 >= min_conf, format!("confidence {c:.2} vs minimum {min_conf:.2}")));
        let min_sev = match cfg.strictness {
            Strictness::High => Severity::Info,
            Strictness::Medium => cfg.min_severity,
            Strictness::Low => {
                if cfg.min_severity.rank() > Severity::Medium.rank() {
                    cfg.min_severity
                } else {
                    Severity::Medium
                }
            }
        };
        checks.push(check(
            "min_severity",
            f.severity.rank() >= min_sev.rank(),
            format!("{:?} vs minimum {min_sev:?} (strictness {:?})", f.severity, cfg.strictness),
        ));

        // 6. learned suppression (never for logic/security; critical findings always surface)
        let critical = f.severity == Severity::Critical;
        let suppressed = self.req.suppressed_categories.contains(&f.category) && !is_protected(f.category) && !critical;
        checks.push(check(
            "suppressed_category",
            !suppressed,
            if suppressed { format!("{:?} is suppressed for this repository", f.category) } else { "not suppressed".to_string() },
        ));
        // 6b. similar to a comment the team downvoted ("stop making these comments")
        let rejected = if is_protected(f.category) || critical { None } else { self.req.tuning.rejected_match(f.category, &f.title) };
        checks.push(check(
            "feedback_memory",
            rejected.is_none(),
            match rejected {
                Some(e) => format!(
                    "similar to a comment your team downvoted: \"{}\"{}",
                    e.title,
                    e.reason.as_deref().map(|r| format!(" ({r})")).unwrap_or_default()
                ),
                None if endorsed => "similar to a comment your team upvoted (confidence bar lowered)".into(),
                None => "no similar downvoted comment".into(),
            },
        ));

        // 7. enabled agents
        let enabled = f.agents.iter().any(|a: &AgentKind| cfg.enabled_agents.contains(a));
        checks.push(check(
            "enabled_agents",
            enabled,
            if enabled { "reported by an enabled agent".to_string() } else { "all reporting agents are disabled".to_string() },
        ));

        let passed = checks.iter().all(|c| c.passed);
        f.validation = Some(mantis_core::ValidationReport { passed, checks });
        passed
    }
}
