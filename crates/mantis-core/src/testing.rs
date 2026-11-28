//! Contract between the Testing agent (`mantis-agents`) and the isolated
//! executor (`mantis-sandbox`). Untrusted repository code only ever runs
//! through a `TestExecutor`.

use crate::error::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestRunKind {
    ExistingSuite,
    GeneratedTest,
    Reproduction,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestSpec {
    pub kind: TestRunKind,
    /// Host directory containing a checkout of the PR head. The executor
    /// copies it into the sandbox; it is never mounted read-write.
    pub workdir: PathBuf,
    /// Container image, e.g. "rust:1-slim", "node:22-slim", "python:3.12-slim".
    pub image: String,
    /// Shell command run inside the sandbox at the repo root.
    pub command: String,
    /// Extra files written into the sandbox copy before running (generated tests).
    pub files: Vec<(String, String)>,
    pub timeout_secs: u64,
    pub memory_mb: u64,
    pub cpus: f32,
    /// Network is disabled unless explicitly allowed (dependency install step).
    pub allow_network: bool,
    /// Fingerprint of the finding this run tries to reproduce, if any.
    pub finding_fingerprint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestOutcome {
    Passed,
    Failed,
    /// Infrastructure/setup error (not a verdict on the code).
    Error,
    /// Could not run at all (no docker, no test command, missing deps). Never a pass.
    Blocked,
    TimedOut,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestExecution {
    pub outcome: TestOutcome,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u64,
    pub blocker: Option<String>,
    pub image: String,
    pub command: String,
}

#[async_trait]
pub trait TestExecutor: Send + Sync {
    /// Whether isolated execution is available right now (e.g. Docker daemon reachable).
    async fn available(&self) -> bool;
    async fn run(&self, spec: TestSpec) -> Result<TestExecution>;
}
