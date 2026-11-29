//! Deterministic bug detectors. Each analyzer looks at *added* lines (with
//! surrounding head context) of one file and produces [`Candidate`]s that
//! carry exact code evidence. Language awareness comes from the file
//! extension plus regex/line heuristics; when in doubt analyzers stay quiet
//! (precision over recall).

pub mod concurrency;
pub mod logic;
pub mod performance;
pub mod quality;

use crate::orchestrator::analysis::FileChange;
use crate::util::mask_strings;
use mantis_core::{
    AgentKind, CodeLocation, Confidence, Evidence, Finding, FindingCategory, FindingId, FindingSource, FindingStatus, Language, LineRange,
    Severity, SuggestedFix, Symbol, SymbolKind,
};
use std::collections::BTreeSet;

/// A static-analysis candidate before model judgment.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub analyzer: &'static str,
    pub rule_id: String,
    pub category: FindingCategory,
    pub severity: Severity,
    pub confidence: f32,
    pub title: String,
    pub body: String,
    pub path: String,
    pub lines: LineRange,
    /// Exact head text of `lines` (secrets replaced by `[REDACTED]`).
    pub snippet: String,
    pub related: Vec<CodeLocation>,
    pub extra_evidence: Vec<Evidence>,
    pub fix: Option<SuggestedFix>,
}

impl Candidate {
    pub fn with_fix(mut self, description: &str, replacement: Option<String>) -> Self {
        self.fix = Some(SuggestedFix {
            description: description.to_string(),
            replacement,
            location: CodeLocation { path: self.path.clone(), lines: self.lines },
        });
        self
    }

    pub fn into_finding(self, agent: AgentKind) -> Finding {
        let location = CodeLocation { path: self.path.clone(), lines: self.lines };
        let mut evidence = vec![
            Evidence::Code { location: location.clone(), snippet: self.snippet.clone() },
            Evidence::Rule { rule_id: self.rule_id.clone(), detail: format!("analyzer `{}`", self.analyzer) },
        ];
        evidence.extend(self.extra_evidence);
        let mut f = new_finding(
            agent,
            &self.title,
            &self.body,
            self.category,
            self.severity,
            self.confidence,
            FindingSource::Static,
            location,
            evidence,
        );
        f.related = self.related;
        f.suggested_fix = self.fix;
        f.rule_id = Some(self.rule_id);
        f
    }
}

/// Build an open finding with a computed fingerprint.
#[allow(clippy::too_many_arguments)]
pub fn new_finding(
    agent: AgentKind,
    title: &str,
    body: &str,
    category: FindingCategory,
    severity: Severity,
    confidence: f32,
    source: FindingSource,
    location: CodeLocation,
    evidence: Vec<Evidence>,
) -> Finding {
    Finding {
        id: FindingId::new(),
        fingerprint: Finding::compute_fingerprint(category, &location.path, title),
        title: title.to_string(),
        body: body.to_string(),
        category,
        severity,
        confidence: Confidence::new(confidence),
        source,
        location,
        related: vec![],
        evidence,
        suggested_fix: None,
        agents: vec![agent],
        provider: None,
        rule_id: None,
        status: FindingStatus::Open,
        validation: None,
    }
}

/// Read-only view of one changed file for analyzers.
pub struct FileView<'a> {
    pub path: &'a str,
    pub lang: Language,
    pub lines: Vec<&'a str>,
    pub added: &'a BTreeSet<u32>,
    pub symbols: &'a [Symbol],
    pub is_test: bool,
}

impl<'a> FileView<'a> {
    pub fn from_change(fc: &'a FileChange) -> Self {
        Self {
            path: &fc.path,
            lang: fc.language,
            lines: fc.head.as_deref().map(|h| h.lines().collect()).unwrap_or_default(),
            added: &fc.added_lines,
            symbols: &fc.symbols,
            is_test: fc.is_test,
        }
    }

    pub fn len(&self) -> u32 {
        self.lines.len() as u32
    }
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
    /// 1-based line text ("" when out of range).
    pub fn line(&self, n: u32) -> &'a str {
        if n == 0 {
            return "";
        }
        self.lines.get(n as usize - 1).copied().unwrap_or("")
    }
    pub fn is_added(&self, n: u32) -> bool {
        self.added.contains(&n)
    }
    /// Added lines that exist at head, with their text.
    pub fn added_lines(&self) -> Vec<(u32, &'a str)> {
        self.added.iter().filter(|n| **n >= 1 && **n <= self.len()).map(|n| (*n, self.line(*n))).collect()
    }
    /// Added, non-comment lines.
    pub fn added_code(&self) -> Vec<(u32, &'a str)> {
        self.added_lines().into_iter().filter(|(_, l)| !crate::util::is_comment_line(l, self.lang) && !l.trim().is_empty()).collect()
    }
    pub fn text(&self, r: LineRange) -> String {
        (r.start..=r.end.min(self.len())).map(|n| self.line(n)).collect::<Vec<_>>().join("\n")
    }
    /// Innermost function/method containing line `n`.
    pub fn enclosing_fn(&self, n: u32) -> Option<&'a Symbol> {
        self.symbols
            .iter()
            .filter(|s| matches!(s.kind, SymbolKind::Function | SymbolKind::Method) && s.location.lines.contains(n))
            .min_by_key(|s| s.location.lines.len())
    }
    pub fn in_async_fn(&self, n: u32) -> bool {
        match self.enclosing_fn(n) {
            Some(s) => {
                let sig = s.signature.clone().unwrap_or_else(|| self.line(s.location.lines.start).to_string());
                sig.contains("async ") || sig.starts_with("async")
            }
            None => false,
        }
    }
    /// Last line of the block opened on `start` (brace or indentation based), capped at 300 lines.
    pub fn block_end(&self, start: u32) -> u32 {
        let cap = (start + 300).min(self.len());
        if self.lang == Language::Python {
            let indent = |s: &str| s.len() - s.trim_start().len();
            let base = indent(self.line(start));
            let mut end = start;
            for n in start + 1..=cap {
                let l = self.line(n);
                if l.trim().is_empty() {
                    continue;
                }
                if indent(l) <= base {
                    break;
                }
                end = n;
            }
            return end;
        }
        let mut depth = 0i32;
        let mut opened = false;
        for n in start..=cap {
            for c in mask_strings(self.line(n)).chars() {
                match c {
                    '{' => {
                        depth += 1;
                        opened = true;
                    }
                    '}' => depth -= 1,
                    _ => {}
                }
            }
            if opened && depth <= 0 {
                return n;
            }
        }
        if opened {
            cap
        } else {
            start
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn candidate(
        &self,
        analyzer: &'static str,
        rule_id: &str,
        category: FindingCategory,
        severity: Severity,
        confidence: f32,
        lines: LineRange,
        title: impl Into<String>,
        body: impl Into<String>,
    ) -> Candidate {
        Candidate {
            analyzer,
            rule_id: rule_id.to_string(),
            category,
            severity,
            confidence,
            title: title.into(),
            body: body.into(),
            path: self.path.to_string(),
            lines,
            snippet: self.text(lines),
            related: vec![],
            extra_evidence: vec![],
            fix: None,
        }
    }

    pub fn is_c_like(&self) -> bool {
        matches!(self.lang, Language::JavaScript | Language::TypeScript | Language::Tsx | Language::Java)
    }
    pub fn is_js(&self) -> bool {
        matches!(self.lang, Language::JavaScript | Language::TypeScript | Language::Tsx)
    }
}

pub type Analyzer = fn(&FileView) -> Vec<Candidate>;

/// Run analyzers and drop exact duplicates (same rule + line).
pub fn run_analyzers(view: &FileView, analyzers: &[(&'static str, Analyzer)]) -> Vec<(&'static str, Vec<Candidate>)> {
    analyzers
        .iter()
        .map(|(name, a)| {
            let mut cs = a(view);
            let mut seen = BTreeSet::new();
            cs.retain(|c| seen.insert((c.rule_id.clone(), c.lines.start)));
            (*name, cs)
        })
        .collect()
}
