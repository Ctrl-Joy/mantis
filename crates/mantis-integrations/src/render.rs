//! Markdown rendering for SCM review comments.
//!
//! ## Severity → badge mapping
//!
//! | MANTIS severity | Badge | Meaning |
//! |---|---|---|
//! | `critical` | **P0** | must fix before merge (security, data loss, crash) |
//! | `high`     | **P1** | real bug / broken edge case; should fix |
//! | `medium`   | **P2** | likely problem or important quality issue |
//! | `low`      | **P3** | minor / polish |
//! | `info`     | **Note** | informational, never blocking |
//!
//! Only findings whose lines are visible in the diff are posted inline; the
//! rest are listed in the summary comment. The summary carries the hidden
//! marker [`SUMMARY_MARKER`] so it can be found and updated in place.

use crate::InlineComment;
use mantis_core::{ChangeSet, Evidence, FileDiff, Finding, FindingCategory, FindingSource, MergeScore, Severity};

pub const SUMMARY_MARKER: &str = "<!-- mantis:summary -->";

pub fn severity_badge(s: Severity) -> &'static str {
    match s {
        Severity::Critical => "P0",
        Severity::High => "P1",
        Severity::Medium => "P2",
        Severity::Low => "P3",
        Severity::Info => "Note",
    }
}

pub fn category_label(c: FindingCategory) -> &'static str {
    use FindingCategory::*;
    match c {
        LogicError => "Logic error",
        NullReference => "Null reference",
        Concurrency => "Concurrency",
        ResourceLeak => "Resource leak",
        ErrorHandling => "Error handling",
        ApiContract => "API contract",
        Database => "Database",
        AuthN => "Authentication",
        AuthZ => "Authorization",
        StateManagement => "State management",
        Regression => "Regression",
        EdgeCase => "Edge case",
        Injection => "Injection",
        SecretExposure => "Secret exposure",
        InsecureConfig => "Insecure configuration",
        VulnerableDependency => "Vulnerable dependency",
        Performance => "Performance",
        Architecture => "Architecture",
        MissingTests => "Missing tests",
        CodeQuality => "Code quality",
        Style => "Style",
        CustomRule => "Custom rule",
    }
}

pub fn is_mock_provider(p: Option<&str>) -> bool {
    p.is_some_and(|p| p.starts_with("mock:"))
}

/// e.g. "static analysis", "model analysis", "reproduced in sandbox · mock analysis".
/// The model's name is deliberately not shown in posted comments.
pub fn source_label(f: &Finding) -> String {
    let base = match f.source {
        FindingSource::Static => "static analysis".to_string(),
        FindingSource::Llm => "model analysis".to_string(),
        FindingSource::RuntimeReproduced => "reproduced in sandbox".to_string(),
    };
    if is_mock_provider(f.provider.as_deref()) {
        format!("{base} · mock analysis")
    } else {
        base
    }
}

pub fn merge_score_label(s: MergeScore) -> &'static str {
    match s.0 {
        5.. => "safe to merge",
        4 => "minor polish only",
        3 => "issues worth addressing",
        2 => "significant bugs",
        _ => "critical issues — do not merge",
    }
}

/// A fenced code block whose fence is longer than any backtick run in `content`.
pub fn fence(lang: &str, content: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in content.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    let f = "`".repeat((longest + 1).max(3));
    let body = content.strip_suffix('\n').unwrap_or(content);
    format!("{f}{lang}\n{body}\n{f}")
}

/// Inline code span safe for arbitrary content (single line, truncated).
fn code_span(s: &str, max: usize) -> String {
    let one_line: String = s.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    let mut t: String = one_line.chars().take(max).collect();
    if one_line.chars().count() > max {
        t.push('…');
    }
    if t.is_empty() {
        return String::new();
    }
    let ticks = if t.contains('`') { "``" } else { "`" };
    let pad = if t.starts_with('`') || t.ends_with('`') { " " } else { "" };
    format!("{ticks}{pad}{t}{pad}{ticks}")
}

/// Escape characters that break markdown table cells.
fn cell(s: &str) -> String {
    s.replace('|', "\\|").replace(['\n', '\r'], " ")
}

fn loc(path: &str, start: u32, end: u32) -> String {
    if start == end {
        format!("{path}:{start}")
    } else {
        format!("{path}:{start}-{end}")
    }
}

pub fn evidence_bullets(f: &Finding) -> Vec<String> {
    f.evidence
        .iter()
        .map(|e| match e {
            Evidence::Code { location, snippet } => {
                format!("Code at `{}`: {}", loc(&location.path, location.lines.start, location.lines.end), code_span(snippet, 160))
            }
            Evidence::Relationship { from, to, relation } => {
                format!("Graph: {} {} {}", code_span(from, 120), cell(relation), code_span(to, 120))
            }
            Evidence::Rule { rule_id, detail } => format!("Rule {}: {}", code_span(rule_id, 80), cell(detail)),
            Evidence::Execution { command, exit_code, excerpt, .. } => format!(
                "Sandbox run {} exited with {exit_code}{}",
                code_span(command, 120),
                if excerpt.trim().is_empty() { String::new() } else { format!(": {}", code_span(excerpt, 200)) }
            ),
            Evidence::Reasoning { text } => format!("Reasoning: {}", text.replace('\n', " ")),
        })
        .collect()
}

/// Body of one inline comment. `suggestion_applies` = the comment is anchored to
/// exactly the lines the suggested replacement covers (GitHub suggestion semantics).
/// Fix hand-off links rendered under a comment.
#[derive(Debug, Clone, Default)]
pub struct FixLinks {
    /// `https://cursor.com/link/prompt?text=…`
    pub cursor: Option<String>,
    /// MANTIS finding page (copy prompt, Claude Code command, patch).
    pub mantis: Option<String>,
}

pub fn render_finding_comment(f: &Finding, suggestion_applies: bool) -> String {
    render_finding_comment_with(f, suggestion_applies, None, &[])
}

/// Inline comment body. `also_at`: other locations of the same issue (a
/// repeated pattern is mentioned once). `links`: fix hand-off links.
pub fn render_finding_comment_with(f: &Finding, suggestion_applies: bool, links: Option<&FixLinks>, also_at: &[&Finding]) -> String {
    let mut s = String::new();
    s.push_str(&format!("<!-- mantis:finding:{} -->\n", f.fingerprint));
    s.push_str(&format!(
        "**{}** · {} · confidence {}% · {}\n\n",
        severity_badge(f.severity),
        category_label(f.category),
        (f.confidence.value() * 100.0).round() as u32,
        source_label(f)
    ));
    s.push_str(&format!("**{}**\n\n", f.title.trim()));
    if !f.body.trim().is_empty() {
        s.push_str(f.body.trim());
        s.push_str("\n\n");
    }
    if !f.related.is_empty() {
        let rel: Vec<String> = f.related.iter().map(|l| format!("`{}`", loc(&l.path, l.lines.start, l.lines.end))).collect();
        s.push_str(&format!("Related: {}\n\n", rel.join(", ")));
    }
    let ev = evidence_bullets(f);
    if !ev.is_empty() {
        s.push_str("<details><summary>Evidence</summary>\n\n");
        for b in ev {
            s.push_str(&format!("- {b}\n"));
        }
        s.push_str("\n</details>\n\n");
    }
    if let Some(fix) = &f.suggested_fix {
        if !fix.description.trim().is_empty() {
            s.push_str(&format!("**Suggested fix:** {}\n\n", fix.description.trim()));
        }
        if let Some(rep) = &fix.replacement {
            if suggestion_applies {
                s.push_str(&fence("suggestion", rep));
            } else {
                s.push_str(&format!(
                    "Replacement for `{}`:\n\n{}",
                    loc(&fix.location.path, fix.location.lines.start, fix.location.lines.end),
                    fence("", rep)
                ));
            }
            s.push_str("\n\n");
        }
    }
    if !also_at.is_empty() {
        let locs: Vec<String> =
            also_at.iter().take(10).map(|o| format!("`{}`", loc(&o.location.path, o.location.lines.start, o.location.lines.end))).collect();
        let more = also_at.len().saturating_sub(10);
        s.push_str(&format!(
            "**Same issue also at:** {}{}\n\n",
            locs.join(", "),
            if more > 0 { format!(" and {more} more") } else { String::new() }
        ));
    }
    if let Some(l) = links {
        let mut parts = Vec::new();
        if let Some(c) = &l.cursor {
            parts.push(format!("[Fix in Cursor]({c})"));
        }
        if let Some(m) = &l.mantis {
            parts.push(format!("[Fix with your agent]({m})"));
        }
        if !parts.is_empty() {
            s.push_str(&format!("{}\n\n", parts.join(" · ")));
        }
    }
    let agents: Vec<&str> = f.agents.iter().map(|a| a.as_str()).collect();
    s.push_str(&format!(
        "<sub>MANTIS{} · react :+1: / :-1: to tune future reviews</sub>",
        if agents.is_empty() { String::new() } else { format!(" · agents: {}", agents.join(", ")) }
    ));
    s
}

fn range_commentable(fd: &FileDiff, start: u32, end: u32) -> bool {
    // Every line in range visible, and all inside one hunk (GitHub requirement).
    fd.hunks
        .iter()
        .any(|h| (start..=end).all(|l| h.lines.iter().any(|dl| dl.new_line == Some(l) && dl.kind != mantis_core::DiffLineKind::Removed)))
}

/// Where a finding can be anchored in the diff: `(start, end, suggestion_applies)`.
fn anchor(f: &Finding, changes: &ChangeSet) -> Option<(u32, u32, bool)> {
    let fd = changes.files.iter().find(|d| d.path == f.location.path)?;
    let (start, end) = (f.location.lines.start, f.location.lines.end);
    let fix_range = f
        .suggested_fix
        .as_ref()
        .filter(|x| x.replacement.is_some() && x.location.path == f.location.path)
        .map(|x| (x.location.lines.start, x.location.lines.end));
    if let Some((fs, fe)) = fix_range.filter(|(fs, fe)| range_commentable(fd, *fs, *fe)) {
        Some((fs, fe, true))
    } else if range_commentable(fd, start, end) {
        Some((start, end, false))
    } else if fd.is_commentable(end) {
        Some((end, end, false))
    } else if fd.is_commentable(start) {
        Some((start, start, false))
    } else {
        None
    }
}

/// Options for [`select_for_review`].
pub struct SelectOptions<'a> {
    pub profile: mantis_core::ReviewProfile,
    /// Inline-comment budget; overflow moves to the collapsed section.
    pub max_inline: usize,
    /// Fingerprints already commented on this PR (never re-posted).
    pub already_posted: &'a std::collections::HashSet<String>,
    /// Fix hand-off links per finding.
    pub links: &'a dyn Fn(&Finding) -> Option<FixLinks>,
}

/// Low-noise selection (CodeRabbit-style profiles):
/// * findings are ranked by severity, then confidence;
/// * the same issue in several places becomes one comment listing the others;
/// * only severities the profile allows are posted inline, at most
///   `max_inline`; the rest go to a collapsed *Minor notes* section;
/// * findings that cannot be anchored in the diff go to *Outside the diff*.
pub struct Selection<'a> {
    pub inline: Vec<InlineComment>,
    pub collapsed: Vec<&'a Finding>,
    pub outside: Vec<&'a Finding>,
}

fn pattern_key(f: &Finding) -> (mantis_core::FindingCategory, String) {
    let t: String = f.title.to_lowercase().chars().filter(|c| !c.is_ascii_digit()).collect();
    (f.category, t.split_whitespace().collect::<Vec<_>>().join(" "))
}

pub fn select_for_review<'a>(findings: &'a [Finding], changes: &ChangeSet, opts: &SelectOptions<'_>) -> Selection<'a> {
    let mut ranked: Vec<&Finding> = findings.iter().collect();
    ranked.sort_by(|a, b| {
        b.severity
            .rank()
            .cmp(&a.severity.rank())
            .then(b.confidence.value().partial_cmp(&a.confidence.value()).unwrap_or(std::cmp::Ordering::Equal))
    });
    // Group repeats of one pattern behind its highest-ranked instance.
    let mut groups: Vec<(&Finding, Vec<&Finding>)> = Vec::new();
    for f in ranked {
        let key = pattern_key(f);
        match groups.iter_mut().find(|(p, _)| pattern_key(p) == key) {
            Some((_, others)) => others.push(f),
            None => groups.push((f, vec![])),
        }
    }
    let min = opts.profile.inline_min_severity();
    let mut sel = Selection { inline: vec![], collapsed: vec![], outside: vec![] };
    for (f, others) in groups {
        if opts.already_posted.contains(&f.fingerprint) {
            continue;
        }
        if f.severity.rank() < min.rank() {
            sel.collapsed.push(f);
            sel.collapsed.extend(others);
            continue;
        }
        match anchor(f, changes) {
            Some((s, e, suggestion)) if sel.inline.len() < opts.max_inline => sel.inline.push(InlineComment {
                path: f.location.path.clone(),
                line: e,
                start_line: (s != e).then_some(s),
                body: render_finding_comment_with(f, suggestion, (opts.links)(f).as_ref(), &others),
                fingerprint: Some(f.fingerprint.clone()),
            }),
            Some(_) => {
                sel.collapsed.push(f);
                sel.collapsed.extend(others);
            }
            None => {
                sel.outside.push(f);
                sel.outside.extend(others);
            }
        }
    }
    sel
}

/// Decide where each finding goes: an inline comment (anchored to commentable
/// lines in the diff) or the summary. Returns (inline comments, summary-only findings).
pub fn partition_findings<'a>(findings: &'a [Finding], changes: &ChangeSet) -> (Vec<InlineComment>, Vec<&'a Finding>) {
    let mut inline = Vec::new();
    let mut summary_only = Vec::new();
    for f in findings {
        let Some(fd) = changes.files.iter().find(|d| d.path == f.location.path) else {
            summary_only.push(f);
            continue;
        };
        let (start, end) = (f.location.lines.start, f.location.lines.end);
        // Prefer anchoring to the suggestion's range so the suggestion block applies.
        let fix_range = f
            .suggested_fix
            .as_ref()
            .filter(|x| x.replacement.is_some() && x.location.path == f.location.path)
            .map(|x| (x.location.lines.start, x.location.lines.end));
        let anchor = if let Some((fs, fe)) = fix_range.filter(|(fs, fe)| range_commentable(fd, *fs, *fe)) {
            Some((fs, fe, true))
        } else if range_commentable(fd, start, end) {
            Some((start, end, false))
        } else if fd.is_commentable(end) {
            Some((end, end, false))
        } else if fd.is_commentable(start) {
            Some((start, start, false))
        } else {
            None
        };
        match anchor {
            Some((s, e, suggestion)) => inline.push(InlineComment {
                path: f.location.path.clone(),
                line: e,
                start_line: (s != e).then_some(s),
                body: render_finding_comment(f, suggestion),
                fingerprint: Some(f.fingerprint.clone()),
            }),
            None => summary_only.push(f),
        }
    }
    (inline, summary_only)
}

/// Inputs for the summary comment.
#[derive(Debug, Clone)]
pub struct SummaryInput<'a> {
    pub summary: &'a str,
    pub merge_score: MergeScore,
    pub findings: &'a [Finding],
    /// Findings not anchorable in the diff (rendered in full in the summary).
    pub summary_only: &'a [&'a Finding],
    pub diagram: Option<&'a str>,
    /// How many reviews of this PR MANTIS has completed (including this one).
    pub review_count: u32,
    pub reviewed_sha: &'a str,
    pub providers: &'a [String],
    pub details_url: Option<&'a str>,
    pub bot_handle: &'a str,
    /// Findings below the profile or over the inline budget (collapsed "Minor notes").
    pub collapsed: &'a [&'a Finding],
    /// PR size report (Graphite-style small-PR nudge).
    pub size: Option<&'a mantis_core::PrSizeReport>,
    /// Findings hidden this review because of the team's feedback.
    pub hidden_by_feedback: usize,
    /// "Fix all" hand-off link (Cursor prompt deeplink).
    pub fix_all: Option<&'a str>,
}

fn render_size(s: &mut String, r: &mantis_core::PrSizeReport) {
    let excluded =
        if r.excluded_files > 0 { format!(" ({} generated/ignored files not counted)", r.excluded_files) } else { String::new() };
    s.push_str(&format!(
        "**Size:** {} · {} changed lines (+{} −{}) in {} files{}\n\n",
        r.bucket.as_str(),
        r.lines,
        r.additions,
        r.deletions,
        r.files,
        excluded
    ));
    if !r.large {
        return;
    }
    s.push_str(
        "> 📦 **Large pull request.** Smaller PRs get faster and better reviews — from people and from MANTIS. \
         Pull requests under ~200 changed lines merge much faster, and ~50 lines is the sweet spot; \
         consider splitting this one into a stack of smaller PRs.\n\n",
    );
    if r.split.is_empty() {
        return;
    }
    s.push_str(&format!("<details><summary>Suggested split ({} PRs, merge in this order)</summary>\n\n", r.split.len()));
    for (i, p) in r.split.iter().enumerate() {
        let deps = if p.depends_on.is_empty() {
            String::new()
        } else {
            format!(" · builds on {}", p.depends_on.iter().map(|d| format!("#{}", d + 1)).collect::<Vec<_>>().join(", "))
        };
        s.push_str(&format!("{}. **{}** — {} lines, {} files{}\n", i + 1, p.title, p.lines, p.files.len(), deps));
        for f in p.files.iter().take(12) {
            s.push_str(&format!("   - `{f}`\n"));
        }
        if p.files.len() > 12 {
            s.push_str(&format!("   - … and {} more\n", p.files.len() - 12));
        }
    }
    s.push_str("\nWith the [Graphite CLI](https://graphite.com/docs/squash-fold-split), split off each part from the top of the branch:\n\n```bash\n");
    for p in r.split.iter().take(r.split.len().saturating_sub(1)) {
        s.push_str(&mantis_core::PrSizeReport::gt_command(p));
        s.push('\n');
    }
    s.push_str("```\n\n</details>\n\n");
}

pub fn render_summary(i: &SummaryInput<'_>) -> String {
    let mut s = String::new();
    s.push_str(SUMMARY_MARKER);
    s.push_str("\n## MANTIS review\n\n");
    let mock = i.providers.is_empty() || i.providers.iter().any(|p| p.starts_with("mock:"));
    if mock {
        s.push_str(
            "> **Mock AI — not real model analysis.** Findings below come from deterministic static analyzers; \
                    the summary is template-generated. Configure a model provider for full reviews.\n\n",
        );
    }
    s.push_str("### Summary\n\n");
    s.push_str(if i.summary.trim().is_empty() { "_No summary produced._" } else { i.summary.trim() });
    s.push_str("\n\n");
    s.push_str(&format!("### Merge confidence: **{}/5** — {}\n\n", i.merge_score.0.clamp(1, 5), merge_score_label(i.merge_score)));
    if let Some(r) = i.size {
        render_size(&mut s, r);
    }

    let mut sorted: Vec<&Finding> = i.findings.iter().collect();
    sorted.sort_by(|a, b| {
        b.severity
            .rank()
            .cmp(&a.severity.rank())
            .then(b.confidence.value().partial_cmp(&a.confidence.value()).unwrap_or(std::cmp::Ordering::Equal))
    });
    if sorted.is_empty() {
        s.push_str("### Findings\n\nNo issues found.\n\n");
    } else {
        s.push_str(&format!("### Findings ({})\n\n", sorted.len()));
        s.push_str("| Sev | Category | Location | Finding | Confidence |\n|---|---|---|---|---|\n");
        for f in &sorted {
            let inline = !i.summary_only.iter().any(|x| x.fingerprint == f.fingerprint);
            s.push_str(&format!(
                "| {} | {} | `{}` | {}{} | {}% |\n",
                severity_badge(f.severity),
                category_label(f.category),
                cell(&loc(&f.location.path, f.location.lines.start, f.location.lines.end)),
                cell(f.title.trim()),
                if inline { "" } else { " _(outside diff)_" },
                (f.confidence.value() * 100.0).round() as u32
            ));
        }
        s.push('\n');
    }
    if !i.summary_only.is_empty() {
        s.push_str(&format!("<details><summary>Findings outside the diff ({})</summary>\n\n", i.summary_only.len()));
        for f in i.summary_only {
            s.push_str(&format!("#### `{}`\n\n", loc(&f.location.path, f.location.lines.start, f.location.lines.end)));
            s.push_str(&render_finding_comment(f, false));
            s.push_str("\n\n");
        }
        s.push_str("</details>\n\n");
    }
    if !i.collapsed.is_empty() {
        s.push_str(&format!("<details><summary>Minor notes ({})</summary>\n\n", i.collapsed.len()));
        for f in i.collapsed {
            s.push_str(&format!(
                "- **{}** `{}` — {}\n",
                severity_badge(f.severity),
                loc(&f.location.path, f.location.lines.start, f.location.lines.end),
                f.title.trim()
            ));
        }
        s.push_str("\n</details>\n\n");
    }
    if let Some(u) = i.fix_all {
        s.push_str(&format!(
            "🛠️ **[Fix all in Cursor]({u})** — opens Cursor with every open issue as one prompt (you confirm before it runs).\n\n"
        ));
    }
    if i.hidden_by_feedback > 0 {
        s.push_str(&format!(
            "🧠 {} comment{} hidden based on your team's 👍/👎 feedback on earlier reviews.\n\n",
            i.hidden_by_feedback,
            if i.hidden_by_feedback == 1 { "" } else { "s" }
        ));
    }
    if let Some(d) = i.diagram.filter(|d| !d.trim().is_empty()) {
        s.push_str("<details><summary>Change diagram</summary>\n\n");
        s.push_str(&fence("mermaid", d.trim()));
        s.push_str("\n\n</details>\n\n");
    }
    let short = &i.reviewed_sha[..i.reviewed_sha.len().min(7)];
    s.push_str("---\n");
    s.push_str(&format!(
        "<sub>MANTIS · review #{} · last reviewed commit `{}`{}{} · comment `@{} review` to re-run</sub>\n",
        i.review_count.max(1),
        short,
        // Only the mock provider is named (it is a disclosure); real model names are not shown.
        if mock { " · mock AI" } else { "" },
        i.details_url.map(|u| format!(" · [details]({u})")).unwrap_or_default(),
        i.bot_handle.trim_start_matches('@'),
    ));
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use mantis_core::*;

    pub(crate) fn sample(sev: Severity, line: u32, replacement: Option<&str>, provider: &str) -> Finding {
        Finding {
            id: FindingId(uuid::Uuid::nil()),
            title: "Unchecked `unwrap()` on user lookup".into(),
            body: "`find_user` returns `None` for unknown ids; this panics.".into(),
            category: FindingCategory::NullReference,
            severity: sev,
            confidence: Confidence::new(0.874),
            source: FindingSource::Static,
            location: CodeLocation { path: "src/user.rs".into(), lines: LineRange::single(line) },
            related: vec![CodeLocation { path: "src/db.rs".into(), lines: LineRange::new(10, 12) }],
            evidence: vec![
                Evidence::Code {
                    location: CodeLocation { path: "src/user.rs".into(), lines: LineRange::single(line) },
                    snippet: "let u = find_user(id).unwrap();".into(),
                },
                Evidence::Relationship { from: "handlers::get".into(), to: "find_user".into(), relation: "calls".into() },
            ],
            suggested_fix: replacement.map(|r| SuggestedFix {
                description: "Propagate the missing user as an error.".into(),
                replacement: Some(r.into()),
                location: CodeLocation { path: "src/user.rs".into(), lines: LineRange::single(line) },
            }),
            agents: vec![AgentKind::Logic, AgentKind::Regression],
            provider: Some(provider.into()),
            rule_id: None,
            fingerprint: "fp0123456789abcd".into(),
            status: FindingStatus::Open,
            validation: None,
        }
    }

    pub(crate) fn changes() -> ChangeSet {
        let lines = (1..=5)
            .map(|n| DiffLine {
                kind: if n == 3 { DiffLineKind::Added } else { DiffLineKind::Context },
                old_line: if n == 3 { None } else { Some(n) },
                new_line: Some(n),
                content: format!("line {n}"),
            })
            .collect();
        ChangeSet {
            base_sha: "base".into(),
            head_sha: "0123456789abcdef".into(),
            files: vec![FileDiff {
                path: "src/user.rs".into(),
                old_path: None,
                change: FileChangeKind::Modified,
                is_binary: false,
                additions: 1,
                deletions: 0,
                hunks: vec![Hunk { old_start: 1, old_lines: 4, new_start: 1, new_lines: 5, header: "@@".into(), lines }],
            }],
        }
    }

    #[test]
    fn badges() {
        assert_eq!(severity_badge(Severity::Critical), "P0");
        assert_eq!(severity_badge(Severity::High), "P1");
        assert_eq!(severity_badge(Severity::Medium), "P2");
        assert_eq!(severity_badge(Severity::Low), "P3");
        assert_eq!(severity_badge(Severity::Info), "Note");
    }

    #[test]
    fn inline_comment_snapshot() {
        let f = sample(Severity::High, 3, Some("let u = find_user(id).ok_or(Error::NotFound)?;"), "mock:deterministic");
        let got = render_finding_comment(&f, true);
        let expected = "<!-- mantis:finding:fp0123456789abcd -->
**P1** · Null reference · confidence 87% · static analysis · mock analysis

**Unchecked `unwrap()` on user lookup**

`find_user` returns `None` for unknown ids; this panics.

Related: `src/db.rs:10-12`

<details><summary>Evidence</summary>

- Code at `src/user.rs:3`: `let u = find_user(id).unwrap();`
- Graph: `handlers::get` calls `find_user`

</details>

**Suggested fix:** Propagate the missing user as an error.

```suggestion
let u = find_user(id).ok_or(Error::NotFound)?;
```

<sub>MANTIS · agents: logic, regression · react :+1: / :-1: to tune future reviews</sub>";
        assert_eq!(got, expected, "\n--- got ---\n{got}\n");
    }

    #[test]
    fn llm_source_label_real_provider() {
        let mut f = sample(Severity::Low, 3, None, "anthropic:claude-x");
        f.source = FindingSource::Llm;
        assert_eq!(source_label(&f), "model analysis");
        f.provider = Some("mock:deterministic".into());
        assert_eq!(source_label(&f), "model analysis · mock analysis");
    }

    #[test]
    fn partition_respects_diff() {
        let inside = sample(Severity::High, 3, Some("x"), "mock:deterministic");
        let mut outside = sample(Severity::Medium, 40, None, "mock:deterministic");
        outside.fingerprint = "outside".into();
        let mut other_file = sample(Severity::Low, 1, None, "mock:deterministic");
        other_file.location.path = "src/other.rs".into();
        other_file.fingerprint = "other".into();
        let mut multi = sample(Severity::Low, 2, None, "mock:deterministic");
        multi.location.lines = LineRange::new(2, 4);
        multi.fingerprint = "multi".into();
        let all = vec![inside, outside, other_file, multi];
        let (inline, summary) = partition_findings(&all, &changes());
        assert_eq!(inline.len(), 2);
        assert_eq!((inline[0].line, inline[0].start_line), (3, None));
        assert!(inline[0].body.contains("```suggestion"));
        assert_eq!((inline[1].line, inline[1].start_line), (4, Some(2)));
        assert_eq!(summary.iter().map(|f| f.fingerprint.as_str()).collect::<Vec<_>>(), vec!["outside", "other"]);
    }

    #[test]
    fn summary_snapshot() {
        let f1 = sample(Severity::Critical, 3, None, "mock:deterministic");
        let mut f2 = sample(Severity::Low, 40, None, "mock:deterministic");
        f2.fingerprint = "fp2".into();
        f2.title = "Pipe | in title".into();
        let findings = vec![f2.clone(), f1];
        let only = vec![&findings[0]];
        let providers = vec!["mock:deterministic".to_string()];
        let s = render_summary(&SummaryInput {
            summary: "Adds user lookup.",
            merge_score: MergeScore(2),
            findings: &findings,
            summary_only: &only,
            diagram: Some("sequenceDiagram\n  A->>B: call"),
            review_count: 3,
            reviewed_sha: "0123456789abcdef",
            providers: &providers,
            details_url: Some("http://localhost:5173/reviews/1"),
            bot_handle: "mantis",
            collapsed: &[],
            size: None,
            hidden_by_feedback: 0,
            fix_all: None,
        });
        assert!(s.starts_with(SUMMARY_MARKER));
        assert!(s.contains("**Mock AI — not real model analysis.**"));
        assert!(s.contains("### Merge confidence: **2/5** — significant bugs"));
        assert!(s.contains("| Sev | Category | Location | Finding | Confidence |"));
        // critical sorted first; pipes escaped; outside-diff marked
        let p0 = s.find("| P0 |").unwrap();
        let p3 = s.find("| P3 |").unwrap();
        assert!(p0 < p3);
        assert!(s.contains("Pipe \\| in title _(outside diff)_"));
        assert!(s.contains("<details><summary>Findings outside the diff (1)</summary>"));
        assert!(s.contains("```mermaid\nsequenceDiagram\n  A->>B: call\n```"));
        assert!(s.contains("review #3 · last reviewed commit `0123456` · mock AI · [details](http://localhost:5173/reviews/1) · comment `@mantis review` to re-run"));
    }

    #[test]
    fn fence_escapes_backticks() {
        assert_eq!(fence("", "a ``` b"), "````\na ``` b\n````");
        assert_eq!(fence("rust", "x\n"), "```rust\nx\n```");
    }

    #[test]
    fn low_noise_selection_profiles_grouping_and_links() {
        use std::collections::HashSet;
        let mut crit = sample(Severity::Critical, 3, None, "anthropic");
        crit.fingerprint = "crit".into();
        let mut repeat = crit.clone();
        repeat.fingerprint = "crit-2".into();
        repeat.location.lines = LineRange::single(4);
        let mut minor = sample(Severity::Low, 3, None, "anthropic");
        minor.title = "Rename variable".into();
        minor.category = FindingCategory::Style;
        minor.fingerprint = "minor".into();
        let mut outside = sample(Severity::High, 99, None, "anthropic");
        outside.title = "Different issue".into();
        outside.fingerprint = "outside".into();
        let all = vec![minor.clone(), crit.clone(), repeat.clone(), outside.clone()];
        let none = HashSet::new();
        let links =
            |f: &Finding| Some(FixLinks { cursor: Some(format!("https://cursor.com/link/prompt?text={}", f.fingerprint)), mantis: None });
        let opts = SelectOptions { profile: ReviewProfile::Chill, max_inline: 20, already_posted: &none, links: &links };
        let sel = select_for_review(&all, &changes(), &opts);
        assert_eq!(sel.inline.len(), 1, "repeat grouped into the critical comment");
        assert!(sel.inline[0].body.contains("Same issue also at:") && sel.inline[0].body.contains("`src/user.rs:4`"));
        assert!(sel.inline[0].body.contains("[Fix in Cursor](https://cursor.com/link/prompt?text=crit)"));
        assert_eq!(
            sel.collapsed.iter().map(|f| f.fingerprint.as_str()).collect::<Vec<_>>(),
            vec!["minor"],
            "Low is not inline under chill"
        );
        assert_eq!(sel.outside.len(), 1);

        let assertive = SelectOptions { profile: ReviewProfile::Assertive, ..opts };
        assert_eq!(select_for_review(&all, &changes(), &assertive).inline.len(), 2, "assertive posts Low inline too");
        let quiet_budget = SelectOptions { profile: ReviewProfile::Quiet, max_inline: 0, already_posted: &none, links: &links };
        let sel = select_for_review(&all, &changes(), &quiet_budget);
        assert!(sel.inline.is_empty());
        assert_eq!(sel.collapsed.len(), 3, "over budget → collapsed (critical + its repeat + minor)");
        let posted: HashSet<String> = ["crit".to_string()].into();
        let skip = SelectOptions { profile: ReviewProfile::Chill, max_inline: 20, already_posted: &posted, links: &links };
        assert!(select_for_review(&all, &changes(), &skip).inline.is_empty(), "never re-posted");
    }

    #[test]
    fn summary_renders_size_split_minor_notes_fix_all_and_feedback() {
        let f = sample(Severity::Low, 3, None, "anthropic");
        let only: Vec<&Finding> = vec![];
        let collapsed = vec![&f];
        let size = PrSizeReport {
            lines: 812,
            additions: 700,
            deletions: 112,
            files: 14,
            excluded_files: 2,
            bucket: SizeBucket::L,
            large: true,
            split: vec![
                SplitPart {
                    title: "`src/billing`".into(),
                    files: vec!["src/billing/a.js".into()],
                    lines: 400,
                    depends_on: vec![],
                    pathspecs: vec!["src/billing/**".into()],
                },
                SplitPart {
                    title: "`src/api`".into(),
                    files: vec!["src/api/b.js".into()],
                    lines: 412,
                    depends_on: vec![0],
                    pathspecs: vec!["src/api/**".into()],
                },
            ],
        };
        let providers = vec!["anthropic:claude-opus-5-5".to_string()];
        let s = render_summary(&SummaryInput {
            summary: "x",
            merge_score: MergeScore(3),
            findings: std::slice::from_ref(&f),
            summary_only: &only,
            diagram: None,
            review_count: 1,
            reviewed_sha: "abcdef0",
            providers: &providers,
            details_url: None,
            bot_handle: "mantis",
            collapsed: &collapsed,
            size: Some(&size),
            hidden_by_feedback: 2,
            fix_all: Some("https://cursor.com/link/prompt?text=all"),
        });
        assert!(s.contains("**Size:** L · 812 changed lines (+700 −112) in 14 files (2 generated/ignored files not counted)"), "{s}");
        assert!(s.contains("📦 **Large pull request.**"));
        assert!(s.contains("Suggested split (2 PRs, merge in this order)"));
        assert!(s.contains("builds on #1"));
        assert!(s.contains("gt split --by-file 'src/billing/**'"), "{s}");
        assert!(s.contains("<summary>Minor notes (1)</summary>"));
        assert!(s.contains("[Fix all in Cursor](https://cursor.com/link/prompt?text=all)"));
        assert!(s.contains("🧠 2 comments hidden based on your team's 👍/👎 feedback"));
        assert!(!s.contains("claude-opus") && !s.contains("providers:"), "model name must not be posted: {s}");
        assert!(!s.contains("mock AI"));
    }
}
