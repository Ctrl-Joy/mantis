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

pub fn spec(kind: TestRunKind, workdir: &Path, image: &str, command: &str, files: Vec<(String, String)>, fingerprint: Option<String>) -> TestSpec {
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
