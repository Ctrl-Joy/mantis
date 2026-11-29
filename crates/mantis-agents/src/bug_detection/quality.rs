//! Code-quality analyzers: TODO/FIXME markers, debug prints, very long new
//! functions, and custom rules that are recognisably simple banned patterns
//! ("do not use console.log", "avoid `unwrap()`").

use super::{Candidate, FileView};
use crate::util::{glob_match, mask_strings};
use mantis_core::{FindingCategory as C, Language, LineRange, ReviewRule, Severity as S, SymbolKind};
use once_cell::sync::Lazy;
use regex::Regex;
use std::ops::Deref;

static TODO: Lazy<Regex> = Lazy::new(|| Regex::new(r"\b(TODO|FIXME|XXX|HACK)\b").unwrap());
static BANNED_RULE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^\s*(?:please\s+)?(?:do\s+not|don't|dont|never|avoid|no|ban|forbid|disallow)\s+(?:using\s+|use\s+|call(?:ing)?\s+|add(?:ing)?\s+|leave\s+|commit\s+)?(?:any\s+)?(?:the\s+)?(?P<pat>`[^`]+`|[A-Za-z_$][\w$]*(?:[.:!]+[\w$]+)*(?:\(\))?!?)").unwrap()
});
const LONG_FN_LINES: u32 = 80;

pub fn todo_markers(v: &FileView) -> Vec<Candidate> {
    v.added_lines()
        .into_iter()
        .filter_map(|(n, l)| {
            let c = TODO.captures(l)?;
            // Only in comments (or Python/shell `#`), not identifiers in strings.
            if !(l.contains("//") || l.contains('#') || l.contains("/*") || l.trim_start().starts_with('*')) {
                return None;
            }
            Some(v.candidate(
                "todo_marker",
                "quality/todo",
                C::CodeQuality,
                S::Info,
                0.9,
                LineRange::single(n),
                format!("{} left in added code", &c[1]),
                "Track the follow-up in an issue or resolve it before merging.",
            ))
        })
        .collect()
}

pub fn debug_prints(v: &FileView) -> Vec<Candidate> {
    if v.is_test {
        return vec![];
    }
    let p = v.path.to_ascii_lowercase();
    let cli_like = p.contains("/bin/")
        || p.contains("cli")
        || p.contains("scripts/")
        || p.ends_with("main.rs")
        || p.ends_with("main.go")
        || p.ends_with("__main__.py")
        || p.ends_with("manage.py");
    let mut out = vec![];
    for (n, line) in v.added_code() {
        let m = mask_strings(line);
        let hit: Option<(&str, S, f32)> = match v.lang {
            Language::JavaScript | Language::TypeScript | Language::Tsx => {
                if m.trim() == "debugger;" || m.trim() == "debugger" {
                    Some(("debugger statement", S::Medium, 0.95))
                } else if {
                    static R: Lazy<Regex> = Lazy::new(|| Regex::new(r"\bconsole\.(log|debug|trace)\(").unwrap());
                    R.deref()
                }
                .is_match(&m)
                    && !cli_like
                {
                    Some(("console.log", S::Low, 0.7))
                } else {
                    None
                }
            }
            Language::Python => {
                if m.contains("breakpoint()") || m.contains("pdb.set_trace()") {
                    Some(("debugger breakpoint", S::Medium, 0.95))
                } else if m.trim_start().starts_with("print(") && !cli_like {
                    Some(("print()", S::Low, 0.55))
                } else {
                    None
                }
            }
            Language::Rust => {
                if m.contains("dbg!(") {
                    Some(("dbg!", S::Low, 0.9))
                } else if (m.contains("println!(") || m.contains("eprintln!(")) && !cli_like {
                    Some(("println!", S::Low, 0.5))
                } else {
                    None
                }
            }
            Language::Go => ({
                static R: Lazy<Regex> = Lazy::new(|| Regex::new(r"\bfmt\.Print(ln|f)?\(").unwrap());
                R.deref()
            }
            .is_match(&m)
                && !cli_like)
                .then_some(("fmt.Print", S::Low, 0.5)),
            Language::Java => {
                if m.contains("System.out.print") || m.contains("System.err.print") {
                    Some(("System.out.println", S::Low, 0.6))
                } else if m.contains(".printStackTrace()") {
                    Some(("printStackTrace()", S::Low, 0.6))
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some((what, sev, conf)) = hit {
            out.push(v.candidate(
                "debug_print",
                "quality/debug-print",
                C::CodeQuality,
                sev,
                conf,
                LineRange::single(n),
                format!("Debug output (`{what}`) left in code"),
                "Debug output in non-CLI code is noise in production logs and can leak data; use the project's logger or remove it.",
            ));
        }
    }
    out
}

pub fn long_functions(v: &FileView) -> Vec<Candidate> {
    let mut out = vec![];
    for s in v.symbols.iter().filter(|s| matches!(s.kind, SymbolKind::Function | SymbolKind::Method)) {
        let r = s.location.lines;
        let len = r.len();
        if len <= LONG_FN_LINES {
            continue;
        }
        let added = (r.start..=r.end).filter(|n| v.is_added(*n)).count() as u32;
        if added * 10 < len * 8 {
            continue; // not mostly new code
        }
        out.push(v.candidate(
            "long_function",
            "quality/long-function",
            C::CodeQuality,
            S::Low,
            0.6,
            LineRange::single(r.start),
            format!("Very long function `{}` added ({len} lines)", s.name),
            format!("`{}` spans {len} lines; consider splitting it into smaller, testable units.", s.name),
        ));
    }
    out
}

/// If `text` is a simple banned-pattern rule, the literal pattern it bans.
pub fn banned_pattern(text: &str) -> Option<String> {
    let c = BANNED_RULE.captures(text)?;
    let pat = c["pat"].trim_matches('`').trim().to_string();
    // Must look like code, not a plain English word ("do not use globals").
    let codeish =
        pat.contains('.') || pat.contains('(') || pat.contains('_') || pat.contains('!') || pat.contains("::") || c["pat"].starts_with('`');
    (codeish && pat.len() >= 3).then_some(pat)
}

/// Statically enforce simple banned-pattern rules on added lines.
pub fn custom_rules(v: &FileView, rules: &[ReviewRule], config_rules: &[String]) -> Vec<Candidate> {
    let mut all: Vec<(String, String, S, Vec<String>)> =
        rules.iter().filter(|r| r.enabled).map(|r| (r.id.to_string(), r.text.clone(), r.severity, r.scope.clone())).collect();
    all.extend(config_rules.iter().enumerate().map(|(i, t)| (format!("config:{i}"), t.clone(), S::Low, vec![])));
    let mut out = vec![];
    for (id, text, sev, scope) in all {
        if !scope.is_empty() && !scope.iter().any(|g| glob_match(g, v.path)) {
            continue;
        }
        let Some(pat) = banned_pattern(&text) else { continue };
        let core = pat.trim_end_matches("()");
        let re = match Regex::new(&format!(r"(^|[^\w$]){}", regex::escape(core))) {
            Ok(r) => r,
            Err(_) => continue,
        };
        for (n, line) in v.added_code() {
            if re.is_match(&mask_strings(line)) {
                let mut c = v.candidate(
                    "custom_rule",
                    &id,
                    C::CustomRule,
                    sev,
                    0.85,
                    LineRange::single(n),
                    format!("Violates rule: {}", text.trim()),
                    format!("Added code uses `{pat}`, which the repository rule \"{}\" forbids.", text.trim()),
                );
                c.rule_id = id.clone();
                out.push(c);
            }
        }
    }
    out
}

pub fn analyzers() -> Vec<(&'static str, super::Analyzer)> {
    vec![("todo_markers", todo_markers as super::Analyzer), ("debug_prints", debug_prints), ("long_functions", long_functions)]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognises_banned_pattern_rules() {
        assert_eq!(banned_pattern("Do not use console.log").as_deref(), Some("console.log"));
        assert_eq!(banned_pattern("Avoid `unwrap()` in library code").as_deref(), Some("unwrap()"));
        assert_eq!(banned_pattern("never call os.system"), Some("os.system".into()));
        assert_eq!(banned_pattern("All DB queries must go through the repository layer"), None);
        assert_eq!(banned_pattern("do not use globals"), None);
    }
}
