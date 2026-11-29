//! Dependency manifest checks against the embedded SAMPLE advisory list
//! (`data/advisories.json`). The list is intentionally small and not a
//! vulnerability database; a full OSV lookup is a future integration, and
//! findings/notes say so.

use crate::bug_detection::{Candidate, FileView};
use mantis_core::{FindingCategory as C, LineRange, Severity as S};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::Deserialize;

pub const OSV_NOTE: &str =
    "Advisory matching uses a small embedded sample list (not exhaustive); a full OSV lookup is a future integration.";

#[derive(Debug, Clone, Deserialize)]
pub struct Advisory {
    pub id: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub ecosystem: String,
    pub package: String,
    pub vulnerable: Vec<String>,
    pub severity: String,
    pub summary: String,
}

#[derive(Deserialize)]
struct AdvisoryFile {
    advisories: Vec<Advisory>,
}

pub static ADVISORIES: Lazy<Vec<Advisory>> = Lazy::new(|| {
    serde_json::from_str::<AdvisoryFile>(include_str!("../../data/advisories.json")).map(|f| f.advisories).unwrap_or_default()
});

/// A dependency declaration found on a manifest line.
#[derive(Debug, Clone, PartialEq)]
pub struct DepDecl {
    pub ecosystem: &'static str,
    pub name: String,
    pub spec: String,
    pub line: u32,
}

fn parse_version(s: &str) -> Option<Vec<u64>> {
    let t = s.trim().trim_start_matches(['v', 'V', '^', '~', '=', '>', '<', ' ']);
    let core = t.split(['-', '+', ' ']).next()?;
    let parts: Vec<u64> = core.split('.').map(|p| p.parse::<u64>()).collect::<Result<_, _>>().ok()?;
    (!parts.is_empty()).then_some(parts)
}

fn cmp(a: &[u64], b: &[u64]) -> std::cmp::Ordering {
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x.cmp(&y);
        }
    }
    std::cmp::Ordering::Equal
}

/// `range` like `<4.17.21` or `>=2.0.0,<2.0.7`.
pub fn in_range(version: &[u64], range: &str) -> bool {
    range.split(',').all(|cond| {
        let c = cond.trim();
        let (op, v) = if let Some(r) = c.strip_prefix(">=") {
            (">=", r)
        } else if let Some(r) = c.strip_prefix("<=") {
            ("<=", r)
        } else if let Some(r) = c.strip_prefix('<') {
            ("<", r)
        } else if let Some(r) = c.strip_prefix('>') {
            (">", r)
        } else if let Some(r) = c.strip_prefix('=') {
            ("=", r)
        } else {
            ("=", c)
        };
        let Some(b) = parse_version(v) else { return false };
        let o = cmp(version, &b);
        match op {
            ">=" => o != std::cmp::Ordering::Less,
            "<=" => o != std::cmp::Ordering::Greater,
            "<" => o == std::cmp::Ordering::Less,
            ">" => o == std::cmp::Ordering::Greater,
            _ => o == std::cmp::Ordering::Equal,
        }
    })
}

static NPM_DEP: Lazy<Regex> = Lazy::new(|| Regex::new(r#"^\s*"(@?[\w.\-]+(/[\w.\-]+)?)"\s*:\s*"([^"]+)""#).unwrap());
static NPM_SECTION: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#""(dependencies|devDependencies|peerDependencies|optionalDependencies)"\s*:\s*\{"#).unwrap());
static PY_REQ: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"^\s*["']?([A-Za-z0-9][A-Za-z0-9_.\-]*)(\[[^\]]*\])?\s*(==|>=|~=|<=|>|<)\s*([\w.]+)"#).unwrap());
static POETRY: Lazy<Regex> = Lazy::new(|| Regex::new(r#"^\s*([A-Za-z0-9][A-Za-z0-9_\-]*)\s*=\s*"([\^~>=<]*\s*[\d][\w.]*)""#).unwrap());
static CARGO_DEP: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"^\s*([A-Za-z0-9_\-]+)\s*=\s*(?:"([^"]+)"|\{[^}]*version\s*=\s*"([^"]+)")"#).unwrap());
static GO_REQ: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*(?:require\s+)?([\w.\-]+\.[\w.\-]+/[\w.\-/]+)\s+(v[\w.\-+]+)").unwrap());
static GRADLE: Lazy<Regex> = Lazy::new(|| Regex::new(r#"['"]([\w.\-]+):([\w.\-]+):([\w.\-]+)['"]"#).unwrap());

pub fn manifest_ecosystem(path: &str) -> Option<&'static str> {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name {
        "package.json" => Some("npm"),
        "requirements.txt" | "pyproject.toml" | "Pipfile" => Some("pypi"),
        "Cargo.toml" => Some("crates.io"),
        "go.mod" => Some("go"),
        "build.gradle" | "build.gradle.kts" => Some("maven"),
        n if n.starts_with("requirements") && n.ends_with(".txt") => Some("pypi"),
        _ => None,
    }
}

/// Dependency declarations on *added* manifest lines.
pub fn added_dependencies(v: &FileView) -> Vec<DepDecl> {
    let Some(eco) = manifest_ecosystem(v.path) else { return vec![] };
    let mut out = vec![];
    for (n, line) in v.added_lines() {
        let decl = match eco {
            "npm" => {
                let in_section =
                    (1..n).rev().map(|k| v.line(k)).take_while(|l| !l.trim_start().starts_with('}')).any(|l| NPM_SECTION.is_match(l));
                if !in_section {
                    None
                } else {
                    NPM_DEP.captures(line).map(|c| (c[1].to_string(), c[3].to_string()))
                }
            }
            "pypi" => PY_REQ.captures(line).map(|c| (c[1].to_ascii_lowercase(), format!("{}{}", &c[3], &c[4]))).or_else(|| {
                v.path
                    .ends_with("pyproject.toml")
                    .then(|| POETRY.captures(line).map(|c| (c[1].to_ascii_lowercase(), c[2].to_string())))
                    .flatten()
            }),
            "crates.io" => CARGO_DEP.captures(line).and_then(|c| {
                let spec = c.get(2).or(c.get(3))?.as_str().to_string();
                (c[1].to_string() != "version" && c[1].to_string() != "edition" && c[1].to_string() != "name")
                    .then(|| (c[1].to_string(), spec))
            }),
            "go" => GO_REQ.captures(line).map(|c| (c[1].to_string(), c[2].to_string())),
            "maven" => GRADLE.captures(line).map(|c| (format!("{}:{}", &c[1], &c[2]), c[3].to_string())),
            _ => None,
        };
        if let Some((name, spec)) = decl {
            out.push(DepDecl { ecosystem: eco, name, spec, line: n });
        }
    }
    out
}

fn sev(s: &str) -> S {
    match s {
        "critical" => S::Critical,
        "high" => S::High,
        "medium" | "moderate" => S::Medium,
        _ => S::Low,
    }
}

/// Added/updated dependencies matching an advisory in the sample list.
pub fn vulnerable_dependencies(v: &FileView) -> Vec<Candidate> {
    let mut out = vec![];
    for d in added_dependencies(v) {
        let Some(version) = parse_version(&d.spec) else { continue };
        let exact = !d.spec.trim_start().starts_with(['^', '~', '>', '<']) && !d.spec.contains('*');
        for a in ADVISORIES.iter().filter(|a| a.ecosystem == d.ecosystem && a.package.eq_ignore_ascii_case(&d.name)) {
            if !a.vulnerable.iter().any(|r| in_range(&version, r)) {
                continue;
            }
            let (severity, conf) = if exact { (sev(&a.severity), 0.85) } else { (sev(&a.severity).max(S::Medium), 0.55) };
            let ids = std::iter::once(a.id.clone()).chain(a.aliases.iter().cloned()).collect::<Vec<_>>().join(", ");
            out.push(v.candidate(
                "vulnerable_dependency",
                &format!("dep/{}", a.id),
                C::VulnerableDependency,
                severity,
                conf,
                LineRange::single(d.line),
                format!("`{}` {} is affected by {} ({})", d.name, d.spec, a.id, a.summary),
                format!(
                    "{} `{}` with spec `{}` falls in the vulnerable range {:?} of {ids}: {}. Upgrade to a fixed release.{} {OSV_NOTE}",
                    d.ecosystem,
                    d.name,
                    d.spec,
                    a.vulnerable,
                    a.summary,
                    if exact {
                        ""
                    } else {
                        " (The specifier is a range, so the resolved version may or may not be affected — check the lockfile.)"
                    }
                ),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use mantis_core::Language;
    use std::collections::BTreeSet;

    #[test]
    fn ranges() {
        assert!(in_range(&[4, 17, 20], "<4.17.21"));
        assert!(!in_range(&[4, 17, 21], "<4.17.21"));
        assert!(in_range(&[2, 0, 3], ">=2.0.0,<2.0.7"));
        assert!(!in_range(&[1, 9, 0], ">=2.0.0,<2.0.7"));
        assert!(!ADVISORIES.is_empty());
    }

    #[test]
    fn package_json_matching() {
        let src = "{\n  \"name\": \"app\",\n  \"version\": \"1.0.0\",\n  \"dependencies\": {\n    \"lodash\": \"4.17.15\",\n    \"express\": \"^4.18.0\"\n  }\n}";
        let added: BTreeSet<u32> = [3, 5, 6].into_iter().collect();
        let v = FileView {
            path: "package.json",
            lang: Language::Unknown,
            lines: src.lines().collect(),
            added: &added,
            symbols: &[],
            is_test: false,
        };
        let deps = added_dependencies(&v);
        assert_eq!(deps.len(), 2, "{deps:?}");
        let cs = vulnerable_dependencies(&v);
        assert_eq!(cs.len(), 1);
        assert!(cs[0].title.contains("lodash"));
        assert!(cs[0].body.contains("OSV"));
    }
}
