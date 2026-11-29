//! End-to-end orchestration scenarios over an in-memory code context (no network).

use async_trait::async_trait;
use futures::stream::BoxStream;
use mantis_agents::agents::testing::TestingAgent;
use mantis_agents::bug_detection::new_finding;
use mantis_agents::test_support::{FakeCodeContext, FakeExecutor, RecordingSink};
use mantis_agents::*;
use mantis_ai::*;
use mantis_core::*;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const BASE: &str = "import sqlite3\n\n\ndef get_user(conn, user_id):\n    cur = conn.cursor()\n    cur.execute(\"SELECT * FROM users WHERE id = ?\", (user_id,))\n    return cur.fetchone()\n";
const HEAD: &str = "import sqlite3\n\nGITHUB_TOKEN = \"ghp_aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789\"\n\n\ndef get_user(conn, user_id):\n    cur = conn.cursor()\n    cur.execute(\"SELECT * FROM users WHERE id = ?\", (user_id,))\n    return cur.fetchone()\n\n\ndef find_user(conn, name):\n    cur = conn.cursor()\n    cur.execute(f\"SELECT * FROM users WHERE name = '{name}'\")\n    return cur.fetchone()\n\n\ndef save(conn, row):\n    try:\n        conn.execute(\"INSERT INTO t VALUES (?)\", (row,))\n    except Exception:\n        pass\n";

fn line_of(text: &str, needle: &str) -> u32 {
    text.lines().position(|l| l.contains(needle)).expect(needle) as u32 + 1
}

fn ctx() -> FakeCodeContext {
    let mut c = FakeCodeContext::new().file("app/db.py", Some(BASE), Some(HEAD));
    c.knowledge.test_commands = vec!["pytest -q".into()];
    c
}

fn request(c: &FakeCodeContext, config: ReviewConfig) -> Arc<ReviewRequest> {
    Arc::new(ReviewRequest {
        changes: c.change_set(),
        title: "Add user lookup".into(),
        description: "adds find_user and save".into(),
        author: "dev".into(),
        config,
        rules: vec![],
        previous_fingerprints: vec!["stale-fingerprint".into()],
        suppressed_categories: vec![],
        tuning: Default::default(),
    })
}

fn cfg() -> OrchestratorConfig {
    OrchestratorConfig { task_timeout: Duration::from_secs(20), ..Default::default() }
}

async fn run(
    orch: &Orchestrator,
    c: FakeCodeContext,
    config: ReviewConfig,
    workdir: Option<PathBuf>,
) -> (ReviewReport, Arc<RecordingSink>) {
    let req = request(&c, config);
    let sink = Arc::new(RecordingSink::default());
    let rep = orch.run_detailed(Arc::new(c), req, sink.clone(), CancellationToken::new(), workdir).await.unwrap();
    (rep, sink)
}

#[tokio::test]
async fn a_sql_injection_secret_and_swallowed_error() {
    let orch = Orchestrator::new(Arc::new(ProviderRouter::mock()), None, cfg());
    let (rep, sink) = run(&orch, ctx(), ReviewConfig::default(), None).await;
    let o = &rep.outcome;
    let find = |cat: FindingCategory| {
        o.findings
            .iter()
            .find(|f| f.category == cat)
            .unwrap_or_else(|| panic!("no {cat:?} in {:#?}\nrejected: {:#?}", o.findings, o.rejected))
    };

    let sqli = find(FindingCategory::Injection);
    assert_eq!(sqli.location.path, "app/db.py");
    assert_eq!(sqli.location.lines.start, line_of(HEAD, "WHERE name = '{name}'"));
    assert_eq!(sqli.source, FindingSource::Static);
    assert_eq!(sqli.severity, Severity::High);
    assert_eq!(sqli.provider.as_deref(), Some("mock:deterministic"));
    assert!(sqli.agents.contains(&AgentKind::Security));
    assert!(sqli.validation.as_ref().unwrap().passed);

    let secret = find(FindingCategory::SecretExposure);
    assert_eq!(secret.location.lines.start, line_of(HEAD, "GITHUB_TOKEN"));
    assert_eq!(secret.severity, Severity::Critical);
    assert!(!secret.body.contains("ghp_aBcD"), "secret must not be republished");

    let swallowed = find(FindingCategory::ErrorHandling);
    assert_eq!(swallowed.location.lines.start, line_of(HEAD, "except Exception"));
    assert_eq!(swallowed.source, FindingSource::Static);

    assert!(rep.is_mock);
    assert!(rep.model_calls.iter().any(|c| c.provider == "mock" && c.task == "security.judge" && c.ok));
    assert!(o.stats.llm_requests > 0);
    assert_eq!(o.merge_score.0, 1);
    assert!(o.summary.contains("mock provider"));
    assert_eq!(rep.resolved_fingerprints, vec!["stale-fingerprint".to_string()]);
    // runtime validation disabled by default → blocked note, never a pass
    let verify = rep
        .task_results
        .iter()
        .find(|r| r.agent == AgentKind::Testing && r.notes.iter().any(|n| n.text.starts_with("blocked:")))
        .expect("blocked note");
    assert_eq!(verify.status, TaskStatus::Succeeded);
    assert!(!sink.events.lock().unwrap().is_empty());
    assert!(sink.finished.lock().unwrap().iter().all(|r| r.status == TaskStatus::Succeeded));
}

/// Test agent that returns preset findings (optionally slow / failing).
struct Scripted {
    kind: AgentKind,
    findings: Vec<Finding>,
    delay: Duration,
    fail: bool,
}

#[async_trait]
impl Agent for Scripted {
    fn kind(&self) -> AgentKind {
        self.kind
    }
    fn plan(&self, _: &ReviewWorkspace) -> Vec<TaskSpec> {
        vec![TaskSpec::new(format!("{}:scripted", self.kind.as_str()), TaskScope::ChangeSet, "scripted", 50)]
    }
    async fn investigate(&self, _: AgentInput) -> Result<AgentOutput> {
        tokio::time::sleep(self.delay).await;
        if self.fail {
            return Err(MantisError::Internal("boom".into()));
        }
        Ok(AgentOutput { findings: self.findings.clone(), notes: vec![] })
    }
}

fn scripted(kind: AgentKind, findings: Vec<Finding>) -> Arc<dyn Agent> {
    Arc::new(Scripted { kind, findings, delay: Duration::ZERO, fail: false })
}

fn finding_at(agent: AgentKind, title: &str, cat: FindingCategory, line: u32, snippet: &str) -> Finding {
    let loc = CodeLocation { path: "app/db.py".into(), lines: LineRange::single(line) };
    new_finding(
        agent,
        title,
        "body",
        cat,
        Severity::Medium,
        0.6,
        FindingSource::Static,
        loc.clone(),
        vec![Evidence::Code { location: loc, snippet: snippet.into() }],
    )
}

#[tokio::test]
async fn b_duplicates_from_two_agents_merge() {
    let l = line_of(HEAD, "except Exception");
    let a = finding_at(AgentKind::Logic, "Exception swallowed", FindingCategory::ErrorHandling, l, "except Exception:");
    let b = finding_at(AgentKind::Quality, "Silent except block", FindingCategory::ErrorHandling, l, "except Exception:");
    let orch = Orchestrator::new(Arc::new(ProviderRouter::mock()), None, cfg())
        .with_agents(vec![scripted(AgentKind::Logic, vec![a]), scripted(AgentKind::Quality, vec![b])]);
    let (rep, _) = run(&orch, ctx(), ReviewConfig::default(), None).await;
    let o = rep.outcome;
    assert_eq!(o.findings.len(), 1, "{:#?}", o.findings);
    let f = &o.findings[0];
    assert_eq!(f.agents, vec![AgentKind::Logic, AgentKind::Quality]);
    assert!((f.confidence.value() - 0.84).abs() < 1e-3, "1-(0.4*0.4) = 0.84, got {}", f.confidence.value());
    assert_eq!(o.stats.duplicates_merged, 1);
    assert_eq!(o.stats.candidates, 2);
}

#[tokio::test]
async fn c_mismatched_snippet_is_rejected() {
    let l = line_of(HEAD, "find_user");
    let bad = finding_at(AgentKind::Logic, "Hallucinated issue", FindingCategory::LogicError, l, "def find_user(conn, name, extra):");
    let orch = Orchestrator::new(Arc::new(ProviderRouter::mock()), None, cfg()).with_agents(vec![scripted(AgentKind::Logic, vec![bad])]);
    let (rep, _) = run(&orch, ctx(), ReviewConfig::default(), None).await;
    let o = rep.outcome;
    assert!(o.findings.is_empty());
    assert_eq!(o.rejected.len(), 1);
    let r = &o.rejected[0];
    assert_eq!(r.status, FindingStatus::Rejected);
    let v = r.validation.as_ref().unwrap();
    assert!(!v.passed);
    let check = v.checks.iter().find(|c| c.name == "snippet_matches").unwrap();
    assert!(!check.passed && check.detail.contains("not found"));
    assert_eq!(o.stats.rejected_by_validation, 1);
}

#[tokio::test]
async fn d_timeout_and_cancellation_keep_remaining_results() {
    let l = line_of(HEAD, "except Exception");
    let ok = finding_at(AgentKind::Quality, "Silent except block", FindingCategory::ErrorHandling, l, "except Exception:");
    let slow: Arc<dyn Agent> = Arc::new(Scripted { kind: AgentKind::Logic, findings: vec![], delay: Duration::from_secs(30), fail: false });
    let mut c = cfg();
    c.task_timeout = Duration::from_millis(200);
    let orch = Orchestrator::new(Arc::new(ProviderRouter::mock()), None, c)
        .with_agents(vec![slow.clone(), scripted(AgentKind::Quality, vec![ok.clone()])]);
    let (rep, _) = run(&orch, ctx(), ReviewConfig::default(), None).await;
    let st = |k| rep.task_results.iter().find(|r| r.agent == k).unwrap().status;
    assert_eq!(st(AgentKind::Logic), TaskStatus::TimedOut);
    assert_eq!(st(AgentKind::Quality), TaskStatus::Succeeded);
    assert_eq!(rep.outcome.findings.len(), 1);
    assert_eq!(rep.outcome.stats.tasks_failed, 1);

    // cancellation
    let orch =
        Orchestrator::new(Arc::new(ProviderRouter::mock()), None, cfg()).with_agents(vec![slow, scripted(AgentKind::Quality, vec![ok])]);
    let c = ctx();
    let req = request(&c, ReviewConfig::default());
    let cancel = CancellationToken::new();
    let t = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        t.cancel();
    });
    let rep = orch.run_detailed(Arc::new(c), req, Arc::new(NullSink), cancel, None).await.unwrap();
    assert!(rep.cancelled);
    let st = |k| rep.task_results.iter().find(|r| r.agent == k).unwrap().status;
    assert_eq!(st(AgentKind::Logic), TaskStatus::Cancelled);
    assert_eq!(st(AgentKind::Quality), TaskStatus::Succeeded);
    assert_eq!(rep.outcome.findings.len(), 1);
    assert!(rep.outcome.summary.contains("cancelled"));
}

/// Provider for the `testing` role that "generates" a reproduction test.
struct GenTest;
#[async_trait]
impl LlmProvider for GenTest {
    fn id(&self) -> &str {
        "gen"
    }
    async fn complete(&self, req: &CompletionRequest) -> Result<CompletionResponse> {
        let v = serde_json::json!({"files": [{"path": "tests/test_repro.py", "content": "def test_repro():\n    assert False\n"}], "command": "pytest -q tests/test_repro.py", "rationale": "repro"});
        Ok(CompletionResponse {
            text: v.to_string(),
            json: Some(v),
            input_tokens: 10,
            output_tokens: 10,
            model: req.model.clone(),
            provider: "gen".into(),
            latency_ms: 1,
            stop_reason: None,
        })
    }
    async fn stream(&self, _: &CompletionRequest) -> Result<BoxStream<'static, Result<StreamChunk>>> {
        Err(MantisError::Internal("unused".into()))
    }
}

fn testing_router() -> Arc<ProviderRouter> {
    Arc::new(
        ProviderRouter::builder()
            .provider("gen", Arc::new(GenTest), "gen-1", ProviderLimits::default())
            .role("testing", vec![RoleTarget::new("gen", "gen-1")])
            .build(),
    )
}

#[tokio::test]
async fn e_runtime_reproduction_upgrades_and_blocked_does_not() {
    let config = ReviewConfig { runtime_validation: true, ..Default::default() };
    let exec = Arc::new(FakeExecutor::new(TestOutcome::Failed));
    let orch = Orchestrator::new(testing_router(), Some(exec.clone()), cfg());
    let (rep, _) = run(&orch, ctx(), config.clone(), Some(PathBuf::from("/tmp/checkout"))).await;
    let sqli = rep.outcome.findings.iter().find(|f| f.category == FindingCategory::Injection).unwrap();
    assert_eq!(sqli.source, FindingSource::RuntimeReproduced);
    assert!(sqli.agents.contains(&AgentKind::Testing) && sqli.agents.contains(&AgentKind::Security));
    assert!(sqli.evidence.iter().any(|e| matches!(e, Evidence::Execution { exit_code: 1, .. })));
    assert!(rep.outcome.stats.runtime_reproduced >= 1);
    let runs = exec.runs.lock().unwrap().clone();
    assert!(runs.iter().any(|s| s.kind == TestRunKind::ExistingSuite));
    assert!(runs.iter().any(|s| s.kind == TestRunKind::Reproduction && s.files.len() == 1 && !s.allow_network));

    let exec = Arc::new(FakeExecutor::new(TestOutcome::Blocked));
    let orch = Orchestrator::new(testing_router(), Some(exec), cfg());
    let (rep, _) = run(&orch, ctx(), config, Some(PathBuf::from("/tmp/checkout"))).await;
    assert!(rep.outcome.findings.iter().all(|f| f.source != FindingSource::RuntimeReproduced));
    let notes: Vec<&str> = rep.task_results.iter().flat_map(|r| r.notes.iter()).map(|n| n.text.as_str()).collect();
    assert!(notes.iter().any(|n| n.starts_with("blocked: docker daemon not reachable")), "{notes:?}");
    assert!(rep.verifications.iter().all(|v| v.outcome == TestOutcome::Blocked));
}

#[tokio::test]
async fn f_failed_dependency_skips_dependents() {
    let failing: Arc<dyn Agent> = Arc::new(Scripted { kind: AgentKind::Logic, findings: vec![], delay: Duration::ZERO, fail: true });
    let orch = Orchestrator::new(Arc::new(ProviderRouter::mock()), None, cfg()).with_agents(vec![failing, Arc::new(TestingAgent)]);
    let (rep, sink) = run(&orch, ctx(), ReviewConfig::default(), None).await;
    let logic = rep.task_results.iter().find(|r| r.agent == AgentKind::Logic).unwrap();
    assert_eq!(logic.status, TaskStatus::Failed);
    let verify = rep
        .task_results
        .iter()
        .find(|r| {
            r.agent == AgentKind::Testing && rep.tasks.iter().any(|t| t.id == r.task_id && matches!(t.scope, TaskScope::Verify { .. }))
        })
        .unwrap();
    assert_eq!(verify.status, TaskStatus::Skipped);
    assert!(verify.error.as_ref().unwrap().contains("dependency"));
    let coverage = rep.task_results.iter().find(|r| r.agent == AgentKind::Testing && r.task_id != verify.task_id).unwrap();
    assert_eq!(coverage.status, TaskStatus::Succeeded);
    assert!(sink.finished.lock().unwrap().iter().any(|r| r.status == TaskStatus::Skipped));
}

/// Provider that never answers (an overloaded model).
struct Hang;
#[async_trait]
impl LlmProvider for Hang {
    fn id(&self) -> &str {
        "hang"
    }
    async fn complete(&self, _: &CompletionRequest) -> Result<CompletionResponse> {
        tokio::time::sleep(Duration::from_secs(3600)).await;
        Err(MantisError::Timeout("never".into()))
    }
    async fn stream(&self, _: &CompletionRequest) -> Result<BoxStream<'static, Result<StreamChunk>>> {
        Err(MantisError::Internal("unused".into()))
    }
}

#[tokio::test]
async fn g_static_findings_survive_a_hanging_model() {
    let router = ProviderRouter::builder()
        .provider("hang", Arc::new(Hang), "hang-1", ProviderLimits::default())
        .role("security", vec![RoleTarget::new("hang", "hang-1")])
        .build();
    let orch = Orchestrator::new(
        Arc::new(router),
        None,
        OrchestratorConfig { task_timeout: Duration::from_secs(2), max_retries: 0, ..Default::default() },
    );
    let (rep, _) = run(&orch, ctx(), ReviewConfig::default(), None).await;
    let sec: Vec<_> = rep.task_results.iter().filter(|r| r.agent == AgentKind::Security).collect();
    assert!(sec.iter().all(|r| r.status == TaskStatus::TimedOut), "security should time out: {sec:#?}");
    let o = &rep.outcome;
    for cat in [FindingCategory::Injection, FindingCategory::SecretExposure] {
        let f = o.findings.iter().find(|f| f.category == cat).unwrap_or_else(|| panic!("{cat:?} lost: {:#?}", o.findings));
        assert_eq!(f.source, FindingSource::Static);
        assert!(f.body.contains("Not model-reviewed"), "{}", f.body);
    }
    assert!(o.summary.contains("Analysis degraded"), "{}", o.summary);
    assert!(o.stats.tasks_failed >= 1);
}

#[tokio::test]
async fn h_feedback_tuning_suppresses_similar_downvoted_comments_but_never_critical_or_protected() {
    use mantis_core::{FeedbackExample, FeedbackTuning};
    let style = finding_at(
        AgentKind::Quality,
        "Function name should use a verb prefix",
        FindingCategory::Style,
        line_of(HEAD, "def find_user"),
        "def find_user(conn, name):",
    );
    let mut critical_style = finding_at(
        AgentKind::Quality,
        "Function name should use verb prefix here",
        FindingCategory::Style,
        line_of(HEAD, "def get_user"),
        "def get_user(conn, user_id):",
    );
    critical_style.severity = Severity::Critical;
    let logic = finding_at(
        AgentKind::Logic,
        "Function name should use a verb prefix",
        FindingCategory::LogicError,
        line_of(HEAD, "def save"),
        "def save(conn, row):",
    );
    let orch = Orchestrator::new(Arc::new(ProviderRouter::mock()), None, cfg())
        .with_agents(vec![scripted(AgentKind::Quality, vec![style, critical_style]), scripted(AgentKind::Logic, vec![logic])]);
    let c = ctx();
    let mut req = (*request(&c, ReviewConfig::default())).clone();
    let rejected = |cat| FeedbackExample {
        category: cat,
        title: "Function name should use a verb prefix".into(),
        path: "app/other.py".into(),
        reason: Some("we don't enforce naming".into()),
    };
    req.tuning =
        FeedbackTuning { rejected: vec![rejected(FindingCategory::Style), rejected(FindingCategory::LogicError)], endorsed: vec![] };
    let sink = Arc::new(RecordingSink::default());
    let rep = orch.run_detailed(Arc::new(c), Arc::new(req), sink, CancellationToken::new(), None).await.unwrap();
    let o = rep.outcome;
    let rejected_by_feedback: Vec<&Finding> = o
        .rejected
        .iter()
        .filter(|f| f.validation.as_ref().is_some_and(|v| v.checks.iter().any(|c| c.name == "feedback_memory" && !c.passed)))
        .collect();
    assert_eq!(rejected_by_feedback.len(), 1, "only the non-critical style finding: {:#?}", o.rejected);
    assert_eq!(rejected_by_feedback[0].category, FindingCategory::Style);
    let detail = &rejected_by_feedback[0].validation.as_ref().unwrap().checks.iter().find(|c| c.name == "feedback_memory").unwrap().detail;
    assert!(detail.contains("downvoted") && detail.contains("we don't enforce naming"), "{detail}");
    assert!(o.findings.iter().any(|f| f.severity == Severity::Critical), "critical findings always surface");
    assert!(o.findings.iter().any(|f| f.category == FindingCategory::LogicError), "logic findings are never suppressed");
}
