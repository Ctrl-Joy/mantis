//! Static knowledge base: instruction-file discovery, test-command detection
//! and markdown docs generated purely from parsed data (no model calls, no
//! invented prose — every statement is a count, a name or a quote).

mod docs;

pub use docs::{build_repo_knowledge, generate_static, module_key};

use mantis_core::Result;
use mantis_git::GitRepo;
use serde::{Deserialize, Serialize};

use crate::indexer::skip_reason;

/// Per-file cap for instruction files.
pub const MAX_INSTRUCTION_BYTES: usize = 64 * 1024;
/// Max number of instruction files returned.
pub const MAX_INSTRUCTION_FILES: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeDocKind {
    Index,
    Module,
    Conventions,
    Instructions,
}

impl KnowledgeDocKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            KnowledgeDocKind::Index => "index",
            KnowledgeDocKind::Module => "module",
            KnowledgeDocKind::Conventions => "conventions",
            KnowledgeDocKind::Instructions => "instructions",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KnowledgeDocDraft {
    pub slug: String,
    pub kind: KnowledgeDocKind,
    pub title: String,
    /// Markdown.
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestCommandHint {
    /// Shell command run at the repository root (includes `cd <dir> &&` for nested projects).
    pub command: String,
    /// Suggested sandbox image.
    pub image: String,
    pub language: String,
    /// Directory of the manifest that produced this hint ("" = repo root).
    pub workdir: String,
    /// Manifest path the hint was derived from.
    pub manifest: String,
}

fn basename(path: &str) -> &str {
    path.rsplit_once('/').map(|(_, f)| f).unwrap_or(path)
}

fn dirname(path: &str) -> &str {
    path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

pub(crate) fn is_instruction_file(path: &str) -> bool {
    let file = basename(path);
    let upper = file.to_ascii_uppercase();
    matches!(upper.as_str(), "AGENTS.MD" | "CLAUDE.MD" | "CONTRIBUTING.MD")
        || file == ".cursorrules"
        || path == ".github/copilot-instructions.md"
        || path.ends_with("/.github/copilot-instructions.md")
        || path.starts_with(".cursor/rules/")
        || path.contains("/.cursor/rules/")
}

fn truncate_utf8(s: &mut String, max: usize) -> bool {
    if s.len() <= max {
        return false;
    }
    let mut cut = max;
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    s.truncate(cut);
    true
}

/// Find agent / contributor instruction files at any directory level
/// (AGENTS.md, CLAUDE.md, .cursorrules, .cursor/rules/**,
/// .github/copilot-instructions.md, CONTRIBUTING.md). Root-level files come
/// first; each is capped at [`MAX_INSTRUCTION_BYTES`].
pub fn discover_instruction_files(git: &GitRepo, sha: &str) -> Result<Vec<(String, String)>> {
    let mut paths: Vec<String> = git
        .list_files(sha)?
        .into_iter()
        .filter(|e| is_instruction_file(&e.path) && skip_reason(&e.path) != Some("vendored"))
        .map(|e| e.path)
        .collect();
    paths.sort_by(|a, b| a.matches('/').count().cmp(&b.matches('/').count()).then_with(|| a.cmp(b)));
    paths.truncate(MAX_INSTRUCTION_FILES);
    let contents = git.read_files(sha, &paths)?;
    let mut out = Vec::new();
    for (p, c) in paths.into_iter().zip(contents) {
        let Some(bytes) = c else { continue };
        if bytes.contains(&0) {
            continue;
        }
        let mut text = String::from_utf8_lossy(&bytes).into_owned();
        if truncate_utf8(&mut text, MAX_INSTRUCTION_BYTES) {
            text.push_str("\n\n[truncated]");
        }
        out.push((p, text));
    }
    Ok(out)
}

fn has_ancestor_hint(hints: &[TestCommandHint], dir: &str, language: &str) -> bool {
    hints
        .iter()
        .any(|h| h.language == language && (h.workdir.is_empty() || dir == h.workdir || dir.starts_with(&format!("{}/", h.workdir))))
}

fn with_cd(dir: &str, cmd: &str) -> String {
    if dir.is_empty() {
        cmd.to_string()
    } else {
        format!("cd {dir} && {cmd}")
    }
}

/// Derive test commands from build manifests. `read` returns file contents
/// for a repo path. Nested manifests covered by an ancestor manifest of the
/// same language (workspaces, multi-module builds) are skipped.
pub fn detect_test_commands(paths: &[String], read: impl Fn(&str) -> Option<String>) -> Vec<TestCommandHint> {
    let mut manifests: Vec<&String> = paths
        .iter()
        .filter(|p| skip_reason(p) != Some("vendored"))
        .filter(|p| {
            matches!(
                basename(p),
                "Cargo.toml"
                    | "package.json"
                    | "pyproject.toml"
                    | "pytest.ini"
                    | "setup.cfg"
                    | "tox.ini"
                    | "conftest.py"
                    | "go.mod"
                    | "pom.xml"
                    | "build.gradle"
                    | "build.gradle.kts"
            )
        })
        .collect();
    manifests.sort_by(|a, b| a.matches('/').count().cmp(&b.matches('/').count()).then_with(|| a.cmp(b)));
    let has = |p: String| paths.contains(&p);
    let join = |dir: &str, f: &str| if dir.is_empty() { f.to_string() } else { format!("{dir}/{f}") };

    let mut hints: Vec<TestCommandHint> = Vec::new();
    for m in manifests {
        let dir = dirname(m);
        let file = basename(m);
        let (language, command, image) = match file {
            "Cargo.toml" => ("rust", "cargo test".to_string(), "rust:1-slim"),
            "go.mod" => ("go", "go test ./...".to_string(), "golang:1.22"),
            "pom.xml" => ("java", "mvn -q test".to_string(), "maven:3-eclipse-temurin-21"),
            "build.gradle" | "build.gradle.kts" => {
                let cmd = if has(join(dir, "gradlew")) { "./gradlew test" } else { "gradle test" };
                ("java", cmd.to_string(), "gradle:8-jdk21")
            }
            "package.json" => {
                let Some(text) = read(m) else { continue };
                let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
                let Some(test) = json.pointer("/scripts/test").and_then(|v| v.as_str()) else { continue };
                if test.contains("no test specified") {
                    continue;
                }
                let pm = if has(join(dir, "pnpm-lock.yaml")) {
                    "pnpm test"
                } else if has(join(dir, "yarn.lock")) {
                    "yarn test"
                } else {
                    "npm test"
                };
                ("javascript", pm.to_string(), "node:22-slim")
            }
            "pytest.ini" | "conftest.py" => ("python", "pytest -q".to_string(), "python:3.12-slim"),
            "pyproject.toml" | "setup.cfg" | "tox.ini" => {
                let Some(text) = read(m) else { continue };
                let mentions = match file {
                    "pyproject.toml" => text.contains("[tool.pytest") || text.contains("pytest"),
                    "setup.cfg" => text.contains("[tool:pytest]"),
                    _ => text.contains("pytest"),
                };
                if !mentions {
                    continue;
                }
                ("python", "pytest -q".to_string(), "python:3.12-slim")
            }
            _ => continue,
        };
        if has_ancestor_hint(&hints, dir, language) {
            continue;
        }
        hints.push(TestCommandHint {
            command: with_cd(dir, &command),
            image: image.to_string(),
            language: language.to_string(),
            workdir: dir.to_string(),
            manifest: m.clone(),
        });
    }
    hints
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instruction_file_patterns() {
        for p in [
            "AGENTS.md",
            "sub/CLAUDE.md",
            ".cursorrules",
            ".cursor/rules/style.mdc",
            "pkg/.cursor/rules/a/b.md",
            ".github/copilot-instructions.md",
            "CONTRIBUTING.md",
        ] {
            assert!(is_instruction_file(p), "{p}");
        }
        for p in ["README.md", "docs/agents.txt", "cursor/rules/x.md"] {
            assert!(!is_instruction_file(p), "{p}");
        }
    }

    #[test]
    fn detects_test_commands() {
        let paths: Vec<String> = [
            "Cargo.toml",
            "crates/a/Cargo.toml",
            "web/package.json",
            "web/pnpm-lock.yaml",
            "tools/package.json",
            "py/pyproject.toml",
            "svc/go.mod",
            "java/pom.xml",
            "android/build.gradle.kts",
            "android/gradlew",
            "node_modules/x/package.json",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let read = |p: &str| -> Option<String> {
            Some(match p {
                "web/package.json" => r#"{"scripts":{"test":"vitest run"}}"#.into(),
                "tools/package.json" => r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#.into(),
                "py/pyproject.toml" => "[tool.pytest.ini_options]\naddopts = \"-q\"\n".into(),
                "node_modules/x/package.json" => r#"{"scripts":{"test":"x"}}"#.into(),
                _ => return None,
            })
        };
        let hints = detect_test_commands(&paths, read);
        let cmds: Vec<(&str, &str)> = hints.iter().map(|h| (h.command.as_str(), h.image.as_str())).collect();
        assert_eq!(
            cmds,
            vec![
                ("cargo test", "rust:1-slim"),
                ("cd android && ./gradlew test", "gradle:8-jdk21"),
                ("cd java && mvn -q test", "maven:3-eclipse-temurin-21"),
                ("cd py && pytest -q", "python:3.12-slim"),
                ("cd svc && go test ./...", "golang:1.22"),
                ("cd web && pnpm test", "node:22-slim"),
            ]
        );
    }
}
