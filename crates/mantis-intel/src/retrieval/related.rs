//! Mapping source files to the tests that likely cover them.

use crate::code_graph::CodeGraph;
use mantis_core::{Language, SymbolKind};
use std::collections::HashSet;

fn basename(path: &str) -> &str {
    path.rsplit_once('/').map(|(_, f)| f).unwrap_or(path)
}

fn dirname(path: &str) -> &str {
    path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

const JS_EXTS: &[&str] = &["js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "cts"];

/// Whether `path` looks like a test file by common conventions.
pub fn is_test_path(path: &str) -> bool {
    let file = basename(path);
    let lower = file.to_ascii_lowercase();
    if path.split('/').rev().skip(1).any(|d| matches!(d, "tests" | "test" | "__tests__" | "spec" | "testdata" | "e2e")) {
        return true;
    }
    if (lower.starts_with("test_") && lower.ends_with(".py")) || lower.ends_with("_test.py") || lower == "conftest.py" {
        return true;
    }
    if lower.ends_with("_test.go") || lower.ends_with("_test.rs") || lower == "tests.rs" {
        return true;
    }
    if JS_EXTS.iter().any(|e| lower.ends_with(&format!(".test.{e}")) || lower.ends_with(&format!(".spec.{e}"))) {
        return true;
    }
    if let Some(stem) = file.strip_suffix(".java") {
        let starts_test = stem.strip_prefix("Test").is_some_and(|r| r.chars().next().is_some_and(char::is_uppercase));
        return stem.ends_with("Test") || stem.ends_with("Tests") || stem.ends_with("IT") || starts_test;
    }
    false
}

fn candidate_names(path: &str) -> Vec<String> {
    let file = basename(path);
    let (stem, _ext) = file.rsplit_once('.').unwrap_or((file, ""));
    match Language::from_path(path) {
        Language::Rust => vec![format!("{stem}.rs"), format!("{stem}_test.rs"), format!("{stem}_tests.rs"), format!("test_{stem}.rs")],
        Language::Python => vec![format!("test_{stem}.py"), format!("{stem}_test.py"), format!("tests_{stem}.py")],
        Language::JavaScript | Language::TypeScript | Language::Tsx => {
            let mut v = Vec::new();
            for e in JS_EXTS {
                v.push(format!("{stem}.test.{e}"));
                v.push(format!("{stem}.spec.{e}"));
            }
            v
        }
        Language::Go => vec![format!("{stem}_test.go")],
        Language::Java => {
            vec![format!("{stem}Test.java"), format!("{stem}Tests.java"), format!("Test{stem}.java"), format!("{stem}IT.java")]
        }
        Language::Unknown => vec![],
    }
}

/// Root of the Rust crate containing `path` (dir holding `src/`), if any.
fn rust_crate_dir(path: &str) -> Option<&str> {
    let idx = path.rfind("src/")?;
    Some(path[..idx].trim_end_matches('/'))
}

/// Test files that likely cover `path`, by naming conventions
/// (`tests/foo.rs`, `test_foo.py`, `foo.test.ts`, `foo_test.go`,
/// `FooTest.java`, ...), inline Rust `mod tests`, and test files that import
/// `path` according to the graph. Nearest (same directory) first.
pub fn related_tests(path: &str, all_paths: &HashSet<String>, graph: &CodeGraph) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if is_test_path(path) && all_paths.contains(path) {
        out.push(path.to_string());
    }
    let inline = graph.symbols_in_file(path).iter().any(|s| s.kind == SymbolKind::Module && s.name == "tests");
    if inline && !out.iter().any(|p| p == path) {
        out.push(path.to_string());
    }

    let names: HashSet<String> = candidate_names(path).into_iter().collect();
    let lang = Language::from_path(path);
    let dir = dirname(path);
    let mut found: Vec<&String> = all_paths
        .iter()
        .filter(|p| p.as_str() != path && is_test_path(p) && names.contains(basename(p)))
        .filter(|p| match lang {
            // Go tests live next to the code.
            Language::Go => dirname(p) == dir,
            // `tests/<stem>.rs` must be in the same crate's tests dir.
            Language::Rust if basename(p) == basename(path) => match rust_crate_dir(path) {
                Some(c) => p.starts_with(&format!("{}tests/", if c.is_empty() { String::new() } else { format!("{c}/") })),
                None => false,
            },
            _ => true,
        })
        .collect();
    // Importers that are tests.
    let importers = graph.importers(path);
    let mut imp_tests: Vec<&String> = importers.iter().filter(|p| is_test_path(p)).collect();
    found.append(&mut imp_tests);

    let common_prefix = |p: &str| p.split('/').zip(path.split('/')).take_while(|(a, b)| a == b).count();
    found.sort_by(|a, b| common_prefix(b).cmp(&common_prefix(a)).then_with(|| a.cmp(b)));
    for f in found {
        if !out.contains(f) {
            out.push(f.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_file;

    #[test]
    fn test_path_conventions() {
        for p in [
            "crates/x/tests/db.rs",
            "app/test_models.py",
            "app/models_test.py",
            "web/src/Button.test.tsx",
            "web/src/api.spec.ts",
            "pkg/store/store_test.go",
            "src/test/java/com/a/UserServiceTest.java",
            "TestUser.java",
            "src/__tests__/x.js",
        ] {
            assert!(is_test_path(p), "{p}");
        }
        for p in ["src/db.rs", "app/models.py", "src/Testing.java", "src/contest.py", "web/src/Button.tsx"] {
            assert!(!is_test_path(p), "{p}");
        }
    }

    #[test]
    fn finds_tests_by_convention_and_imports() {
        let all: HashSet<String> = [
            "crates/app/src/db.rs",
            "crates/app/tests/db.rs",
            "crates/other/tests/db.rs",
            "app/models.py",
            "tests/test_models.py",
            "web/src/Button.tsx",
            "web/src/Button.test.tsx",
            "pkg/store/store.go",
            "pkg/store/store_test.go",
            "pkg/other/store_test.go",
            "src/main/java/a/User.java",
            "src/test/java/a/UserTest.java",
            "tests/integration_api.py",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let mut files = vec![
            parse_file("app/models.py", "def f():\n    pass\n"),
            parse_file("tests/integration_api.py", "from app.models import f\n"),
            parse_file("crates/app/src/db.rs", "fn a() {}\n#[cfg(test)]\nmod tests {}\n"),
        ];
        crate::indexer::resolve_imports(&mut files, &all);
        let g = CodeGraph::build(&files);
        assert_eq!(related_tests("crates/app/src/db.rs", &all, &g), vec!["crates/app/src/db.rs", "crates/app/tests/db.rs"]);
        assert_eq!(related_tests("app/models.py", &all, &g), vec!["tests/integration_api.py", "tests/test_models.py"]);
        assert_eq!(related_tests("web/src/Button.tsx", &all, &g), vec!["web/src/Button.test.tsx"]);
        assert_eq!(related_tests("pkg/store/store.go", &all, &g), vec!["pkg/store/store_test.go"]);
        assert_eq!(related_tests("src/main/java/a/User.java", &all, &g), vec!["src/test/java/a/UserTest.java"]);
    }
}
