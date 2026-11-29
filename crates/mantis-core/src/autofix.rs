//! `@mantis fix`: the checks that decide whether MANTIS may push a fix commit,
//! and the line edits that make up the fix. Pure functions; the worker does the
//! I/O (pull request lookup, model call, Git Data API commit).

use crate::Finding;
use std::collections::BTreeMap;

/// How many lines around a finding a model-written fix may touch.
pub const MODEL_FIX_WINDOW: u32 = 20;

/// Facts about the pull request and the request, for [`gate`].
#[derive(Debug, Clone)]
pub struct GateInput<'a> {
    /// `autofix` in the review config.
    pub enabled: bool,
    /// The commenter may change the repository (owner, member or collaborator).
    pub requester_can_write: bool,
    /// `owner/name` of the repository MANTIS is installed on.
    pub base_repo: &'a str,
    /// `owner/name` of the repository the PR branch lives in.
    pub head_repo: &'a str,
    pub head_ref: &'a str,
    pub default_branch: &'a str,
    /// The PR's head commit now.
    pub head_sha: &'a str,
    /// The commit the latest review looked at (`None`: never reviewed).
    pub reviewed_sha: Option<&'a str>,
}

/// Why a fix is not pushed. [`Refusal::message`] is the reply text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Disabled,
    NotAuthorized,
    Fork,
    DefaultBranch,
    NotReviewed,
    StaleHead { reviewed: String },
}

impl Refusal {
    pub fn message(&self, handle: &str) -> String {
        let h = handle.trim_start_matches('@');
        match self {
            Refusal::Disabled => "Autofix is turned off for this repository (`autofix: false`).".into(),
            Refusal::NotAuthorized => format!("Only repository owners, members and collaborators can ask `@{h} fix` to push commits."),
            Refusal::Fork => "This pull request comes from a fork. MANTIS only pushes fixes to branches in this repository; \
                              use the *Fix with your agent* link on the comment instead."
                .into(),
            Refusal::DefaultBranch => "MANTIS does not push to the default branch.".into(),
            Refusal::NotReviewed => format!("This pull request has no finished MANTIS review yet. Run `@{h} review` first."),
            Refusal::StaleHead { reviewed } => format!(
                "The pull request has new commits since the review of `{}`, so its line numbers may no longer match. \
                 Run `@{h} re-review`, then ask again.",
                short(reviewed)
            ),
        }
    }
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}

/// Whether MANTIS may push a fix commit to this pull request's branch.
pub fn gate(g: &GateInput<'_>) -> Result<(), Refusal> {
    if !g.enabled {
        return Err(Refusal::Disabled);
    }
    if !g.requester_can_write {
        return Err(Refusal::NotAuthorized);
    }
    if !g.head_repo.eq_ignore_ascii_case(g.base_repo) {
        return Err(Refusal::Fork);
    }
    if g.head_ref == g.default_branch {
        return Err(Refusal::DefaultBranch);
    }
    let Some(reviewed) = g.reviewed_sha else { return Err(Refusal::NotReviewed) };
    if reviewed != g.head_sha {
        return Err(Refusal::StaleHead { reviewed: reviewed.to_string() });
    }
    Ok(())
}

/// One proposed edit: replace lines `start..=end` (1-based) of `path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineEdit {
    pub path: String,
    pub start: u32,
    pub end: u32,
    pub replacement: String,
    /// Title of the finding it fixes (for the commit message and reply).
    pub title: String,
}

/// The finding's own suggested replacement, if it has one. It must edit the
/// finding's file: a suggestion that points elsewhere is refused.
pub fn suggested_edit(f: &Finding) -> Option<Result<LineEdit, String>> {
    let s = f.suggested_fix.as_ref()?;
    let replacement = s.replacement.clone()?;
    if s.location.path != f.location.path {
        return Some(Err(format!("its suggested change is in `{}`, not in `{}`", s.location.path, f.location.path)));
    }
    Some(Ok(LineEdit {
        path: s.location.path.clone(),
        start: s.location.lines.start,
        end: s.location.lines.end,
        replacement,
        title: f.title.clone(),
    }))
}

/// Check a model-proposed edit: same file as the finding, within
/// [`MODEL_FIX_WINDOW`] lines of it, inside the file.
pub fn check_model_edit(f: &Finding, path: &str, start: u32, end: u32, file_lines: u32) -> Result<(), String> {
    if path != f.location.path {
        return Err(format!("the proposed change is in `{path}`, not in `{}`", f.location.path));
    }
    if start == 0 || end < start || end > file_lines {
        return Err(format!("the proposed lines {start}-{end} are not in the file ({file_lines} lines)"));
    }
    let lo = f.location.lines.start.saturating_sub(MODEL_FIX_WINDOW).max(1);
    let hi = f.location.lines.end.saturating_add(MODEL_FIX_WINDOW);
    if start < lo || end > hi {
        return Err(format!("the proposed lines {start}-{end} are too far from the finding (lines {lo}-{hi})"));
    }
    Ok(())
}

/// Apply edits to one file. Edits are applied bottom-up so earlier line
/// numbers stay valid; an edit overlapping one already accepted is rejected.
/// Returns the new content and, per rejected edit, `(title, reason)`.
pub fn apply_edits(original: &str, edits: &[LineEdit]) -> (String, Vec<(String, String)>) {
    let mut lines: Vec<String> = original.split_inclusive('\n').map(str::to_string).collect();
    let n = lines.len() as u32;
    let mut sorted: Vec<&LineEdit> = edits.iter().collect();
    sorted.sort_by_key(|e| std::cmp::Reverse((e.start, e.end)));
    let mut rejected = Vec::new();
    let mut lowest_taken = u32::MAX;
    for e in sorted {
        if e.start == 0 || e.end < e.start || e.end > n {
            rejected.push((e.title.clone(), format!("lines {}-{} are not in the file", e.start, e.end)));
            continue;
        }
        if e.end >= lowest_taken {
            rejected.push((e.title.clone(), "it overlaps another fix in the same place".into()));
            continue;
        }
        let (s, end) = (e.start as usize - 1, e.end as usize);
        let mut new: Vec<String> = e.replacement.split_inclusive('\n').map(str::to_string).collect();
        if let Some(last) = new.last_mut() {
            if !last.ends_with('\n') && lines[end - 1].ends_with('\n') {
                last.push('\n');
            }
        }
        if new == lines[s..end] {
            rejected.push((e.title.clone(), "the suggested code is already there".into()));
            continue;
        }
        lines.splice(s..end, new);
        lowest_taken = e.start;
    }
    (lines.concat(), rejected)
}

/// Group edits by file, keeping file order stable.
pub fn by_file(edits: Vec<LineEdit>) -> BTreeMap<String, Vec<LineEdit>> {
    let mut out: BTreeMap<String, Vec<LineEdit>> = BTreeMap::new();
    for e in edits {
        out.entry(e.path.clone()).or_default().push(e);
    }
    out
}

/// Commit message for the fixed findings.
pub fn commit_message(titles: &[String], requester: Option<&str>) -> String {
    let mut msg = match titles {
        [one] => format!("mantis: fix {}", one.trim()),
        _ => format!(
            "mantis: fix {} findings\n\n{}",
            titles.len(),
            titles.iter().map(|t| format!("- {}", t.trim())).collect::<Vec<_>>().join("\n")
        ),
    };
    if let Some(login) = requester.filter(|l| !l.is_empty()) {
        msg.push_str(&format!("\n\nCo-authored-by: {login} <{login}@users.noreply.github.com>"));
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::*;

    fn finding(path: &str, start: u32, end: u32, fix: Option<(&str, u32, u32, &str)>) -> Finding {
        Finding {
            id: FindingId::new(),
            title: "Off by one".into(),
            body: String::new(),
            category: FindingCategory::LogicError,
            severity: Severity::High,
            confidence: Confidence::new(0.9),
            source: FindingSource::Static,
            location: CodeLocation { path: path.into(), lines: LineRange { start, end } },
            related: vec![],
            evidence: vec![],
            suggested_fix: fix.map(|(p, s, e, r)| SuggestedFix {
                description: "fix".into(),
                replacement: Some(r.into()),
                location: CodeLocation { path: p.into(), lines: LineRange { start: s, end: e } },
            }),
            agents: vec![],
            provider: None,
            rule_id: None,
            fingerprint: "fp".into(),
            status: FindingStatus::Open,
            validation: None,
        }
    }

    fn input<'a>() -> GateInput<'a> {
        GateInput {
            enabled: true,
            requester_can_write: true,
            base_repo: "acme/app",
            head_repo: "acme/app",
            head_ref: "fix-parser",
            default_branch: "main",
            head_sha: "abc123",
            reviewed_sha: Some("abc123"),
        }
    }

    #[test]
    fn gate_refuses_unsafe_requests() {
        assert_eq!(gate(&input()), Ok(()));
        assert_eq!(gate(&GateInput { enabled: false, ..input() }), Err(Refusal::Disabled));
        assert_eq!(gate(&GateInput { requester_can_write: false, ..input() }), Err(Refusal::NotAuthorized));
        assert_eq!(gate(&GateInput { head_repo: "someone/app", ..input() }), Err(Refusal::Fork));
        assert_eq!(gate(&GateInput { head_repo: "ACME/App", ..input() }), Ok(()), "owner/name are case-insensitive");
        assert_eq!(gate(&GateInput { head_ref: "main", ..input() }), Err(Refusal::DefaultBranch));
        assert_eq!(gate(&GateInput { reviewed_sha: None, ..input() }), Err(Refusal::NotReviewed));
        assert_eq!(gate(&GateInput { head_sha: "def456", ..input() }), Err(Refusal::StaleHead { reviewed: "abc123".into() }));
        assert!(Refusal::StaleHead { reviewed: "abc1234567".into() }.message("@mantis").contains("`abc1234`"));
    }

    #[test]
    fn suggestions_must_stay_in_the_findings_file() {
        let ok = finding("src/a.rs", 2, 2, Some(("src/a.rs", 2, 2, "let x = 1;\n")));
        assert_eq!(suggested_edit(&ok).unwrap().unwrap().start, 2);
        let elsewhere = finding("src/a.rs", 2, 2, Some(("src/other.rs", 2, 2, "x\n")));
        assert!(suggested_edit(&elsewhere).unwrap().unwrap_err().contains("src/other.rs"));
        assert!(suggested_edit(&finding("src/a.rs", 2, 2, None)).is_none());

        let f = finding("src/a.rs", 50, 52, None);
        assert!(check_model_edit(&f, "src/a.rs", 45, 55, 200).is_ok());
        assert!(check_model_edit(&f, "src/b.rs", 50, 52, 200).unwrap_err().contains("src/b.rs"));
        assert!(check_model_edit(&f, "src/a.rs", 1, 52, 200).unwrap_err().contains("too far"));
        assert!(check_model_edit(&f, "src/a.rs", 50, 300, 200).unwrap_err().contains("not in the file"));
    }

    #[test]
    fn edits_apply_bottom_up_and_reject_overlaps() {
        let src = "a\nb\nc\nd\ne\n";
        let e = |s, end, r: &str, t: &str| LineEdit { path: "f".into(), start: s, end, replacement: r.into(), title: t.into() };
        let (out, rejected) = apply_edits(src, &[e(2, 2, "B", "one"), e(4, 5, "D\nE\nF\n", "two")]);
        assert_eq!(out, "a\nB\nc\nD\nE\nF\n");
        assert!(rejected.is_empty());
        let (out, rejected) = apply_edits(src, &[e(2, 3, "X\n", "first"), e(3, 3, "Y\n", "second")]);
        assert_eq!(out, "a\nb\nY\nd\ne\n", "the later edit wins its lines; the overlapping one is refused");
        assert_eq!(rejected, vec![("first".to_string(), "it overlaps another fix in the same place".to_string())]);
        let (_, rejected) = apply_edits(src, &[e(9, 9, "x", "bad"), e(1, 1, "a\n", "same")]);
        assert_eq!(rejected.len(), 2);
    }

    #[test]
    fn commit_messages() {
        assert_eq!(
            commit_message(&["Off by one".into()], Some("dev")),
            "mantis: fix Off by one\n\nCo-authored-by: dev <dev@users.noreply.github.com>"
        );
        assert!(commit_message(&["A".into(), "B".into()], None).starts_with("mantis: fix 2 findings\n\n- A\n- B"));
    }
}
