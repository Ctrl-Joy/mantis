//! Sandbox test coordination: choose an image and command, build
//! [`TestSpec`]s and map executions to evidence. Untrusted code only ever
//! runs through a [`TestExecutor`](mantis_core::TestExecutor); verdicts come
//! only from actual runs, and anything that could not run is reported as
//! `blocked` — never as a pass.

use mantis_core::{Evidence, Language, RepoKnowledge, TestExecution, TestRunId, TestRunKind, TestSpec};
use std::path::Path;

/// Container image for the dominant language of the repository.
pub fn image_for(knowledge: &RepoKnowledge, fallback: Language) -> String {
    let lang = knowledge.languages.iter().max_by_key(|(_, n)| *n).map(|(l, _)| *l).unwrap_or(fallback);
    match lang {
        Language::Rust => "rust:1-slim",
        Language::Python => "python:3.12-slim",
        Language::JavaScript | Language::TypeScript | Language::Tsx => "node:22-slim",
        Language::Go => "golang:1.23",
        Language::Java => "maven:3-eclipse-temurin-21",
        Language::Unknown => "debian:stable-slim",
    }
    .to_string()
}

pub fn spec(
    kind: TestRunKind,
    workdir: &Path,
    image: &str,
    command: &str,
    files: Vec<(String, String)>,
    fingerprint: Option<String>,
) -> TestSpec {
    TestSpec {
        kind,
        workdir: workdir.to_path_buf(),
        image: image.to_string(),
        command: command.to_string(),
        files,
        timeout_secs: 600,
        memory_mb: 2048,
        cpus: 2.0,
        allow_network: false,
        finding_fingerprint: fingerprint,
    }
}

/// Last lines of stdout/stderr, capped (for evidence/comments).
pub fn excerpt(exec: &TestExecution) -> String {
    let joined = format!("{}\n{}", exec.stdout, exec.stderr);
    let lines: Vec<&str> = joined.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(25)..].join("\n");
    let start = tail.char_indices().rev().nth(2000).map(|(i, _)| i).unwrap_or(0);
    tail[start..].to_string()
}

pub fn execution_evidence(exec: &TestExecution) -> Evidence {
    Evidence::Execution {
        test_run_id: TestRunId::new().to_string(),
        command: exec.command.clone(),
        exit_code: exec.exit_code.unwrap_or(-1),
        excerpt: excerpt(exec),
    }
}

/// `(path, line)` stack frames found in test output, normalized to
/// repository-relative paths (the sandbox mounts the checkout at `/work`).
/// Covers Node/JS (`at fn (/work/src/a.js:6:20)`), Python
/// (`File "/work/a.py", line 6`), Rust (`src/a.rs:6:5`), Go and Java-ish `path:line`.
pub fn stack_frames(output: &str) -> Vec<(String, u32)> {
    use once_cell::sync::Lazy;
    use regex::Regex;
    static PATH_LINE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"([A-Za-z0-9_./\\-]+\.(?:js|jsx|mjs|cjs|ts|tsx|mts|py|rs|go|java|kt)):(\d+)").unwrap());
    static PY_FRAME: Lazy<Regex> = Lazy::new(|| Regex::new(r#"File "([^"]+\.py)", line (\d+)"#).unwrap());
    let mut out: Vec<(String, u32)> = vec![];
    let norm = |p: &str| -> Option<String> {
        let p = p.replace('\\', "/");
        if p.contains("node_modules/") || p.starts_with("node:") || p.contains("/usr/") || p.contains("/rustc/") {
            return None;
        }
        let p = p.strip_prefix("file://").unwrap_or(&p);
        let p = p.strip_prefix("/work/").or_else(|| p.strip_prefix("./")).unwrap_or(p);
        (!p.starts_with('/') && !p.is_empty()).then(|| p.to_string())
    };
    for c in PATH_LINE.captures_iter(output).chain(PY_FRAME.captures_iter(output)) {
        if let (Some(p), Ok(line)) = (norm(&c[1]), c[2].parse::<u32>()) {
            if !out.contains(&(p.clone(), line)) {
                out.push((p, line));
            }
        }
    }
    out
}

/// First stack frame that plausibly *is* the finding's failure, for one of the
/// finding's locations (primary or related). Returns `(symbol name, frame)`.
///
/// Attribution is deliberately strict, because a frame merely being near a
/// finding is not proof that the finding caused the failure:
/// - contract-breaking categories (regression, API contract) match a frame
///   anywhere inside the enclosing function — a broken call manifests there;
/// - every other category needs the frame within 2 lines of the location.
pub async fn frame_in_finding(
    ctx: &dyn mantis_core::CodeContext,
    f: &mantis_core::Finding,
    frames: &[(String, u32)],
) -> Option<(String, (String, u32))> {
    use mantis_core::{FindingCategory, SymbolKind};
    let whole_function = matches!(f.category, FindingCategory::Regression | FindingCategory::ApiContract);
    let near = |loc: &mantis_core::CodeLocation, line: u32| line + 2 >= loc.lines.start && line <= loc.lines.end + 2;
    let locations = std::iter::once(&f.location).chain(f.related.iter());
    for loc in locations {
        let in_file: Vec<&(String, u32)> = frames.iter().filter(|(p, _)| *p == loc.path).collect();
        if in_file.is_empty() {
            continue;
        }
        let symbols = ctx.symbols_in_file(&loc.path).await.unwrap_or_default();
        let enclosing = symbols
            .iter()
            .filter(|s| matches!(s.kind, SymbolKind::Function | SymbolKind::Method) && s.location.lines.contains(loc.lines.start))
            .min_by_key(|s| s.location.lines.len());
        for frame in in_file {
            let label = || enclosing.map(|s| s.name.clone()).unwrap_or_else(|| format!("{}:{}", loc.path, loc.lines.start));
            let hit = match enclosing {
                Some(s) if whole_function => s.location.lines.contains(frame.1),
                _ => near(loc, frame.1),
            };
            if hit {
                return Some((label(), frame.clone()));
            }
        }
    }
    None
}

#[cfg(test)]
mod frame_tests {
    use super::stack_frames;

    #[test]
    fn parses_node_python_and_rust_frames() {
        let node = "TypeError: Cannot read properties of undefined (reading 'toUpperCase')\n    at applyDiscount (/work/src/billing.js:6:25)\n    at TestContext.<anonymous> (/work/test/billing.test.js:6:22)\n    at Test.runInAsyncScope (node:async_hooks:211:14)";
        let f = stack_frames(node);
        assert_eq!(f[0], ("src/billing.js".to_string(), 6));
        assert_eq!(f[1], ("test/billing.test.js".to_string(), 6));
        assert_eq!(f.len(), 2, "node internals are excluded: {f:?}");
        let py = "  File \"/work/app/db.py\", line 12, in find\n    cur.execute(q)";
        assert_eq!(stack_frames(py), vec![("app/db.py".to_string(), 12)]);
        let rs = "thread 'main' panicked at src/lib.rs:42:9:\nindex out of bounds";
        assert_eq!(stack_frames(rs), vec![("src/lib.rs".to_string(), 42)]);
    }
}
