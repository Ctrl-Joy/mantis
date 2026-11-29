//! Integration tests against a real Postgres: `MANTIS_TEST_DATABASE_URL` if
//! set, otherwise a throwaway pgvector container (Testcontainers; see
//! `mantis_db::testing`). Tests use unique names so they can run concurrently
//! on a shared database.

use mantis_core::*;
use mantis_db::{
    analytics::Scope,
    findings::FindingFilter,
    index::FileInput,
    jobs::Backoff,
    pulls::UpsertPullRequest,
    repos::NewRepo,
    rules::{NewRule, RulePatch},
    Db, NewChunk, NewJob, PgSearch,
};
use std::time::Duration;
use uuid::Uuid;

async fn db() -> Db {
    let url = mantis_db::testing::database_url().await;
    let db = Db::connect(&url, 5).await.expect("connect test db");
    db.migrate().await.expect("migrate");
    db
}

fn uniq(p: &str) -> String {
    format!("{p}-{}", &Uuid::new_v4().simple().to_string()[..10])
}

async fn org_repo(db: &Db) -> (Uuid, mantis_db::RepoRow) {
    let org = db.create_org("Test", &uniq("org")).await.unwrap();
    let repo = db
        .create_repo(&NewRepo {
            org_id: org.id,
            integration_id: None,
            provider: "local".into(),
            owner: "local".into(),
            name: uniq("repo"),
            clone_url: "/tmp/x".into(),
            default_branch: "main".into(),
            external_id: None,
            private: true,
        })
        .await
        .unwrap();
    (org.id, repo)
}

async fn pr(db: &Db, repo: Uuid) -> mantis_db::PullRequestRow {
    db.upsert_pull_request(&UpsertPullRequest {
        repo_id: repo,
        number: None,
        title: "Add thing".into(),
        author: "dev".into(),
        base_ref: "main".into(),
        head_ref: "feature".into(),
        base_sha: "a".repeat(40),
        head_sha: "b".repeat(40),
        state: "open".into(),
        ..Default::default()
    })
    .await
    .unwrap()
}

fn finding(title: &str, cat: FindingCategory, sev: Severity, status: FindingStatus) -> Finding {
    Finding {
        id: FindingId::new(),
        title: title.into(),
        body: "body".into(),
        category: cat,
        severity: sev,
        confidence: Confidence::new(0.9),
        source: FindingSource::Static,
        location: CodeLocation { path: "src/lib.rs".into(), lines: LineRange::new(3, 4) },
        related: vec![],
        evidence: vec![Evidence::Code {
            location: CodeLocation { path: "src/lib.rs".into(), lines: LineRange::single(3) },
            snippet: "x.unwrap()".into(),
        }],
        suggested_fix: Some(SuggestedFix {
            description: "handle it".into(),
            replacement: Some("x?".into()),
            location: CodeLocation { path: "src/lib.rs".into(), lines: LineRange::single(3) },
        }),
        agents: vec![AgentKind::Logic],
        provider: Some("mock:deterministic".into()),
        rule_id: None,
        fingerprint: Finding::compute_fingerprint(cat, "src/lib.rs", title),
        status,
        validation: None,
    }
}

#[tokio::test]
async fn orgs_users_sessions() {
    let db = db().await;
    let org = db.create_org("Acme", &uniq("acme")).await.unwrap();
    let u = db.upsert_user(&mantis_db::orgs::UpsertUser { login: uniq("alice"), ..Default::default() }).await.unwrap();
    db.add_member(org.id, u.id, "owner").await.unwrap();
    assert_eq!(db.get_role(org.id, u.id).await.unwrap().as_deref(), Some("owner"));
    assert!(db.add_member(org.id, u.id, "god").await.is_err());
    assert_eq!(db.list_members(org.id).await.unwrap().len(), 1);
    assert_eq!(db.user_orgs(u.id).await.unwrap()[0].1, "owner");

    let h = uniq("hash");
    db.create_session(&h, u.id, Some(org.id), chrono::Utc::now() + chrono::Duration::hours(1)).await.unwrap();
    assert_eq!(db.get_session(&h).await.unwrap().unwrap().user_id, u.id);
    db.delete_session(&h).await.unwrap();
    assert!(db.get_session(&h).await.unwrap().is_none());

    // duplicate slug is a conflict
    let dup = db.create_org("Acme2", &org.slug).await;
    assert!(matches!(dup, Err(MantisError::Conflict(_))));
}

#[tokio::test]
async fn job_queue_dedupe_claim_retry_reap_cancel() {
    let db = db().await;
    let kind = uniq("kind");
    let key = uniq("dedupe");
    let (j1, ins1) = db.enqueue(&NewJob::new(&kind, serde_json::json!({"a":1})).dedupe(&key)).await.unwrap();
    let (j2, ins2) = db.enqueue(&NewJob::new(&kind, serde_json::json!({"a":2})).dedupe(&key)).await.unwrap();
    assert!(ins1 && !ins2);
    assert_eq!(j1.id, j2.id);

    // concurrent claims never return the same job
    let kinds = vec![kind.clone()];
    let (a, b) = tokio::join!(db.claim("w1", &kinds, 5), db.claim("w2", &kinds, 5));
    let claimed: Vec<_> = a.unwrap().into_iter().chain(b.unwrap()).collect();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].attempts, 1);

    // retryable failure re-queues with backoff in the future
    let st = db.fail(j1.id, "boom", true, Backoff { base: Duration::from_secs(60), max: Duration::from_secs(60) }).await.unwrap();
    assert_eq!(st, "queued");
    assert!(db.claim("w1", &kinds, 5).await.unwrap().is_empty(), "not due yet");
    sqlx::query("UPDATE jobs SET run_at = now() WHERE id=$1").bind(j1.id).execute(&db.pool).await.unwrap();
    let c = db.claim("w1", &kinds, 5).await.unwrap();
    assert_eq!(c[0].attempts, 2);

    // stale lock reaping
    sqlx::query("UPDATE jobs SET locked_at = now() - interval '1 hour' WHERE id=$1").bind(j1.id).execute(&db.pool).await.unwrap();
    assert!(db.reap_stale(Duration::from_secs(600)).await.unwrap() >= 1);
    assert_eq!(db.get_job(j1.id).await.unwrap().status, "queued");
    let c = db.claim("w1", &kinds, 5).await.unwrap();
    assert_eq!(c[0].attempts, 3);
    // out of attempts -> failed
    assert_eq!(db.fail(j1.id, "boom", true, Backoff::default()).await.unwrap(), "failed");

    // dedupe key is free again after terminal state
    let (j3, ins3) = db.enqueue(&NewJob::new(&kind, serde_json::json!({})).dedupe(&key)).await.unwrap();
    assert!(ins3 && j3.id != j1.id);
    assert!(db.cancel(j3.id).await.unwrap());
    assert!(!db.cancel(j3.id).await.unwrap());
    assert_eq!(db.heartbeat(j3.id, "w1").await.unwrap(), "cancelled");

    // complete
    let (j4, _) = db.enqueue(&NewJob::new(&kind, serde_json::json!({})).priority(5)).await.unwrap();
    let c = db.claim("w9", &kinds, 1).await.unwrap();
    assert_eq!(c[0].id, j4.id);
    db.complete(j4.id).await.unwrap();
    assert_eq!(db.get_job(j4.id).await.unwrap().status, "succeeded");
}

#[tokio::test]
async fn index_files_graph_chunks_search() {
    let db = db().await;
    let (_, repo) = org_repo(&db).await;
    let sym = |name: &str, line: u32| Symbol {
        id: format!("src/user.rs::{name}"),
        name: name.into(),
        qualified_name: name.into(),
        kind: SymbolKind::Function,
        language: Language::Rust,
        location: CodeLocation { path: "src/user.rs".into(), lines: LineRange::new(line, line + 3) },
        signature: Some(format!("fn {name}()")),
        doc: None,
        parent: None,
        exported: true,
    };
    let parsed = ParsedFile {
        path: "src/user.rs".into(),
        language: Language::Rust,
        content_hash: "h1".into(),
        line_count: 10,
        symbols: vec![sym("get_user_by_id", 1), sym("delete_account", 6)],
        imports: vec![],
        calls: vec![CallSite { callee_name: "get_user_by_id".into(), caller: Some("src/user.rs::delete_account".into()), line: 7 }],
        parse_errors: 0,
    };
    db.upsert_files(repo.id, &[FileInput { parsed: parsed.clone(), size_bytes: 100, summary: None }]).await.unwrap();
    let mut p2 = parsed.clone();
    p2.path = "src/old.rs".into();
    p2.symbols.clear();
    db.upsert_files(repo.id, &[FileInput { parsed: p2, size_bytes: 5, summary: None }]).await.unwrap();
    assert_eq!(db.load_parsed_files(repo.id).await.unwrap().len(), 2);
    assert_eq!(db.delete_files(repo.id, &["src/old.rs".into()]).await.unwrap(), 1);
    let loaded = db.load_parsed_files(repo.id).await.unwrap();
    assert_eq!(loaded, vec![parsed.clone()]);
    assert_eq!(db.file_hashes(repo.id).await.unwrap()["src/user.rs"], "h1");

    let edges = vec![Edge {
        from: "src/user.rs::delete_account".into(),
        to: "src/user.rs::get_user_by_id".into(),
        kind: EdgeKind::Calls,
        site: Some(CodeLocation { path: "src/user.rs".into(), lines: LineRange::single(7) }),
        resolved: true,
    }];
    db.replace_graph(repo.id, &parsed.symbols, &edges).await.unwrap();
    db.replace_graph(repo.id, &parsed.symbols, &edges).await.unwrap(); // idempotent replace
    assert_eq!(db.count_graph(repo.id).await.unwrap(), (2, 1));
    let syms = db.list_symbols(repo.id, Some("user"), None, 10).await.unwrap();
    assert_eq!(syms[0].name, "get_user_by_id");
    assert_eq!(syms[0].clone().into_symbol().unwrap(), parsed.symbols[0]);
    let e = db.edges_touching(repo.id, &["src/user.rs::get_user_by_id".into()], 10).await.unwrap();
    assert_eq!(e[0].clone().into_edge().unwrap(), edges[0]);

    db.replace_chunks(
        repo.id,
        &["src/user.rs".into()],
        &[
            NewChunk {
                path: "src/user.rs".into(),
                start_line: 1,
                end_line: 4,
                symbol_key: Some("src/user.rs::get_user_by_id".into()),
                content: "fn get_user_by_id(id: u64) -> User { db.users.find(id) }".into(),
            },
            NewChunk {
                path: "src/user.rs".into(),
                start_line: 6,
                end_line: 9,
                symbol_key: Some("src/user.rs::delete_account".into()),
                content: "fn delete_account() { let u = get_user_by_id(1); self.audit.log(u) }".into(),
            },
        ],
    )
    .await
    .unwrap();
    let search = PgSearch::new(db.clone());
    let hits = search.search_chunks(repo.repo_id(), "get_user_by_id", 10).await.unwrap();
    assert!(hits.len() >= 2);
    assert_eq!(hits[0].location.lines.start, 1, "definition ranks first: {hits:?}");
    let hits = search.search_chunks(repo.repo_id(), "audit", 10).await.unwrap();
    assert_eq!(hits.len(), 1, "dotted member access is tokenized");
    assert_eq!(hits[0].location.lines.start, 6);
    assert!(search.search_chunks(repo.repo_id(), "nothingmatches", 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn findings_lifecycle_learning_and_filters() {
    let db = db().await;
    let (org, repo) = org_repo(&db).await;
    let pr = pr(&db, repo.id).await;
    assert_eq!(pr.number, 1);
    let pr2 = pr_second(&db, repo.id).await;
    assert_eq!(pr2.number, 2, "local PR numbers auto-increment");

    let r1 = db.create_review(pr.id, repo.id, &pr.head_sha, &pr.base_sha, "manual").await.unwrap();
    let a = finding("Unchecked unwrap", FindingCategory::NullReference, Severity::High, FindingStatus::Open);
    let b = finding("Naming nit", FindingCategory::Style, Severity::Low, FindingStatus::Open);
    let rej = finding("Bogus", FindingCategory::LogicError, Severity::Medium, FindingStatus::Rejected);
    db.insert_findings(r1.id, pr.id, repo.id, &[a.clone(), b.clone(), rej]).await.unwrap();
    let rows = db.review_findings(r1.id).await.unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].severity, "high");
    let back = db.get_finding(a.id.0).await.unwrap().into_finding().unwrap();
    assert_eq!(back, a);

    // second review: `a` still present (supersedes old row), `b` gone (resolved)
    let r2 = db.create_review(pr.id, repo.id, &pr.head_sha, &pr.base_sha, "pushed").await.unwrap();
    let mut a2 = a.clone();
    a2.id = FindingId::new();
    db.insert_findings(r2.id, pr.id, repo.id, &[a2.clone()]).await.unwrap();
    let n = db.resolve_missing_fingerprints(pr.id, r2.id, &[a2.fingerprint.clone()]).await.unwrap();
    assert_eq!(n, 1);
    assert_eq!(db.get_finding(b.id.0).await.unwrap().status, "resolved");
    assert_eq!(db.get_finding(a.id.0).await.unwrap().superseded_by, Some(a2.id.0));
    assert_eq!(db.open_fingerprints(pr.id).await.unwrap(), vec![a2.fingerprint.clone()]);

    let all = db.list_findings(&FindingFilter { org_id: Some(org), ..Default::default() }).await.unwrap();
    assert_eq!(all.len(), 3, "superseded row hidden: {:?}", all.iter().map(|f| &f.finding.title).collect::<Vec<_>>());
    let high = db.list_findings(&FindingFilter { org_id: Some(org), severity: Some("high".into()), ..Default::default() }).await.unwrap();
    assert_eq!(high.len(), 1);
    let q = db.list_findings(&FindingFilter { org_id: Some(org), q: Some("naming".into()), ..Default::default() }).await.unwrap();
    assert_eq!(q.len(), 1);
    let open =
        db.list_findings(&FindingFilter { repo_id: Some(repo.id), status: Some("open".into()), ..Default::default() }).await.unwrap();
    assert_eq!(open.len(), 1);

    // feedback + learning
    let u = db.upsert_user(&mantis_db::orgs::UpsertUser { login: uniq("bob"), ..Default::default() }).await.unwrap();
    db.add_feedback(a2.id.0, Some(u.id), None, "upvote", None).await.unwrap();
    db.add_feedback(a2.id.0, Some(u.id), None, "downvote", None).await.unwrap(); // replaces vote
    let stats = db.learning_stats(repo.id).await.unwrap();
    let nr = stats.iter().find(|s| s.category == "null_reference").unwrap();
    assert_eq!((nr.made, nr.upvotes, nr.downvotes), (1, 0, 1));
    let style = stats.iter().find(|s| s.category == "style").unwrap();
    assert_eq!((style.made, style.addressed), (1, 1));

    db.increment_learning(repo.id, "style", 10, 0, 0, 5).await.unwrap();
    db.increment_learning(repo.id, "security_never", 0, 0, 0, 0).await.unwrap();
    db.increment_learning(repo.id, "injection", 50, 0, 0, 50).await.unwrap();
    let sup = db.suppressed_categories(repo.id).await.unwrap();
    assert_eq!(sup, vec![FindingCategory::Style], "security categories are never suppressed");

    // Vote-derived tuning: a2 (null_reference) is net-downvoted, but logic-family
    // categories are protected, so it never becomes a "do not raise" example.
    db.add_feedback(a2.id.0, None, Some("carol"), "reply", Some("we check this upstream")).await.unwrap();
    let t = db.feedback_tuning(repo.id).await.unwrap();
    assert!(t.rejected.iter().all(|e| e.title != a2.title), "protected category kept out of rejected examples");
    assert!(t.endorsed.is_empty());

    let upd = db.update_finding_status(a2.id.0, FindingStatus::Dismissed).await.unwrap();
    assert_eq!(upd.status, "dismissed");
    assert!(db.update_finding_status(a2.id.0, FindingStatus::Rejected).await.is_err());

    // analytics smoke
    db.complete_review(
        r2.id,
        &ReviewOutcome {
            summary: "s".into(),
            file_summaries: vec![],
            merge_score: MergeScore(4),
            diagram: None,
            findings: vec![],
            rejected: vec![],
            stats: ReviewStats::default(),
        },
        &["mock:deterministic".into()],
    )
    .await
    .unwrap();
    let ov = db.analytics_overview(Scope { org_id: org, repo_id: None, days: 30 }).await.unwrap();
    assert_eq!(ov.reviews, 1);
    assert_eq!(ov.mock_reviews, 1);
    assert_eq!(ov.prs_reviewed, 1);
    assert_eq!(ov.findings_total, 2);
    assert_eq!(ov.downvotes, 1);
    let ts = db.analytics_timeseries(Scope { org_id: org, repo_id: Some(repo.id), days: 7 }, "findings").await.unwrap();
    assert_eq!(ts.len(), 7);
    assert_eq!(ts.last().unwrap().value, 2.0);

    // A net-downvoted style finding does become a rejected example, with its reason.
    db.add_feedback(b.id.0, Some(u.id), None, "downvote", None).await.unwrap();
    db.add_feedback(b.id.0, None, Some("carol"), "reply", Some("we don't enforce naming")).await.unwrap();
    let t = db.feedback_tuning(repo.id).await.unwrap();
    let ex = t.rejected.iter().find(|e| e.title == b.title).expect("rejected style example");
    assert_eq!(ex.category, FindingCategory::Style);
    assert_eq!(ex.reason.as_deref(), Some("we don't enforce naming"));
    for by in ["category", "source", "status"] {
        db.findings_breakdown(Scope { org_id: org, repo_id: None, days: 30 }, by).await.unwrap();
    }
    assert_eq!(db.repo_breakdown(Scope { org_id: org, repo_id: None, days: 30 }).await.unwrap()[0].reviews, 1);
    db.comment_ratings(Scope { org_id: org, repo_id: None, days: 30 }).await.unwrap();
    for m in mantis_db::analytics::METRICS {
        db.analytics_timeseries(Scope { org_id: org, repo_id: None, days: 3 }, m).await.unwrap();
    }
}

async fn pr_second(db: &Db, repo: Uuid) -> mantis_db::PullRequestRow {
    pr(db, repo).await
}

#[tokio::test]
async fn reset_learning_clears_feedback_and_learned_rules_by_scope() {
    use mantis_db::findings::{LearningReset, LearningResetScope};
    let db = db().await;
    let (org, repo) = org_repo(&db).await;
    let (_, other) = org_repo(&db).await;
    let pr = pr(&db, repo.id).await;
    let other_pr = pr_second(&db, other.id).await;
    let r = db.create_review(pr.id, repo.id, &pr.head_sha, &pr.base_sha, "manual").await.unwrap();
    let a = finding("Naming nit", FindingCategory::Style, Severity::Low, FindingStatus::Open);
    db.insert_findings(r.id, pr.id, repo.id, std::slice::from_ref(&a)).await.unwrap();
    let ro = db.create_review(other_pr.id, other.id, &other_pr.head_sha, &other_pr.base_sha, "manual").await.unwrap();
    let o = finding("Naming nit", FindingCategory::Style, Severity::Low, FindingStatus::Open);
    db.insert_findings(ro.id, other_pr.id, other.id, std::slice::from_ref(&o)).await.unwrap();

    for who in ["dan", "erin"] {
        db.add_feedback(a.id.0, None, Some(who), "downvote", Some("too picky")).await.unwrap();
        db.add_feedback(o.id.0, None, Some(who), "downvote", None).await.unwrap();
    }
    db.increment_learning(repo.id, "style", 3, 0, 0, 0).await.unwrap();
    assert_eq!(db.suppressed_categories(repo.id).await.unwrap(), vec![FindingCategory::Style]);
    assert_eq!(db.feedback_tuning(repo.id).await.unwrap().rejected.len(), 1);

    let rule = |text: &str, origin: &str| NewRule {
        org_id: org,
        repo_id: Some(repo.id),
        text: text.into(),
        scope: vec![],
        severity: Severity::Medium,
        enabled: true,
        origin: origin.into(),
        created_by: None,
    };
    db.create_rule(&rule("Prefer Result over panics", "learned")).await.unwrap();
    db.create_rule(&rule("Team rule from the UI", "user")).await.unwrap();

    // default scope: feedback and counters only
    let n = db.reset_learning(repo.id, LearningResetScope::Feedback).await.unwrap();
    assert_eq!(n, LearningReset { feedback: 2, stats: 1, rules: 0 });
    assert!(db.learning_stats(repo.id).await.unwrap().is_empty());
    assert!(db.suppressed_categories(repo.id).await.unwrap().is_empty());
    assert!(db.feedback_tuning(repo.id).await.unwrap().rejected.is_empty());
    assert!(db.list_feedback(a.id.0).await.unwrap().is_empty());
    assert_eq!(db.get_finding(a.id.0).await.unwrap().status, "open", "findings themselves are kept");
    assert_eq!(db.list_rules(org, Some(repo.id)).await.unwrap().iter().filter(|r| r.repo_id == Some(repo.id)).count(), 2);
    // another repository's learning is untouched
    assert_eq!(db.list_feedback(o.id.0).await.unwrap().len(), 2);
    assert_eq!(db.feedback_tuning(other.id).await.unwrap().rejected.len(), 1);

    // rules: only `@mantis remember` rules go
    let n = db.reset_learning(repo.id, LearningResetScope::Rules).await.unwrap();
    assert_eq!(n, LearningReset { feedback: 0, stats: 0, rules: 1 });
    let left: Vec<String> =
        db.list_rules(org, Some(repo.id)).await.unwrap().into_iter().filter(|r| r.repo_id == Some(repo.id)).map(|r| r.origin).collect();
    assert_eq!(left, vec!["user".to_string()]);

    // all on an already-reset repository is a no-op
    assert_eq!(db.reset_learning(repo.id, LearningResetScope::All).await.unwrap(), LearningReset::default());
    assert_eq!(LearningResetScope::parse("all"), Some(LearningResetScope::All));
    assert_eq!(LearningResetScope::parse("votes"), None);
}

#[tokio::test]
async fn rules_webhooks_tasks_testruns() {
    let db = db().await;
    let (org, repo) = org_repo(&db).await;
    let r = db
        .create_rule(&NewRule {
            org_id: org,
            repo_id: None,
            text: "No println in libs".into(),
            scope: vec!["src/**".into()],
            severity: Severity::Low,
            enabled: true,
            origin: "user".into(),
            created_by: None,
        })
        .await
        .unwrap();
    assert_eq!(db.enabled_rules_for_repo(org, repo.id).await.unwrap().len(), 1);
    let up = db.update_rule(r.id, &RulePatch { enabled: Some(false), ..Default::default() }).await.unwrap();
    assert!(!up.enabled);
    assert!(db.enabled_rules_for_repo(org, repo.id).await.unwrap().is_empty());
    assert_eq!(up.into_rule().unwrap().severity, Severity::Low);
    db.delete_rule(r.id).await.unwrap();
    assert!(matches!(db.delete_rule(r.id).await, Err(MantisError::NotFound(_))));

    let d = uniq("delivery");
    assert!(db.record_webhook_delivery(&d, "github", "ping", None, None, &serde_json::json!({})).await.unwrap());
    assert!(!db.record_webhook_delivery(&d, "github", "ping", None, None, &serde_json::json!({})).await.unwrap());
    // A failed delivery is reclaimed by its redelivery; processed ones stay duplicates.
    db.set_webhook_status(&d, "failed", Some("db down")).await.unwrap();
    assert!(db.record_webhook_delivery(&d, "github", "ping", None, None, &serde_json::json!({"n": 2})).await.unwrap());
    let row = db.get_webhook_delivery(&d).await.unwrap().unwrap();
    assert_eq!((row.status.as_str(), row.detail.as_deref()), ("received", None));
    db.set_webhook_status(&d, "processed", None).await.unwrap();
    assert!(!db.record_webhook_delivery(&d, "github", "ping", None, None, &serde_json::json!({})).await.unwrap());

    // A delivery still `received` is being handled (duplicate) until it is stale:
    // its final status write never happened, so a redelivery reclaims it.
    let s = uniq("stuck");
    assert!(db.record_webhook_delivery(&s, "github", "ping", None, None, &serde_json::json!({})).await.unwrap());
    assert!(!db.record_webhook_delivery(&s, "github", "ping", None, None, &serde_json::json!({})).await.unwrap(), "in progress");
    sqlx::query("UPDATE webhook_deliveries SET received_at = now() - interval '11 minutes' WHERE delivery_id=$1")
        .bind(&s)
        .execute(&db.pool)
        .await
        .unwrap();
    assert!(db.record_webhook_delivery(&s, "github", "ping", None, None, &serde_json::json!({})).await.unwrap(), "stale: reclaimed");

    // Each step of a delivery enqueues its job once: a redelivery after a later
    // step failed gets the earlier job back instead of a second one.
    let job = mantis_db::jobs::NewJob::new("review_pr", serde_json::json!({"x": 1}));
    let (j1, fresh1) = db.enqueue_for_delivery(&s, "0:review_pr", &job).await.unwrap();
    db.complete(j1.id).await.unwrap();
    let (j2, fresh2) = db.enqueue_for_delivery(&s, "0:review_pr", &job).await.unwrap();
    assert!(fresh1 && !fresh2, "the finished job is not run again");
    assert_eq!(j1.id, j2.id);
    let (j3, fresh3) = db
        .enqueue_for_delivery(&s, "1:reply_command", &mantis_db::jobs::NewJob::new("reply_command", serde_json::json!({})))
        .await
        .unwrap();
    assert!(fresh3 && j3.id != j1.id, "the step that had not run yet does run");

    // Two attempts of one delivery recording the same new step at once (a
    // redelivery racing an original that resumed): the delivery row lock makes
    // them take turns, so exactly one inserts and the other gets that job back
    // instead of a duplicate-key error.
    let job4 = mantis_db::jobs::NewJob::new("post_review", serde_json::json!({"y": 1}));
    let (a, b) = tokio::join!(db.enqueue_for_delivery(&s, "2:post_review", &job4), db.enqueue_for_delivery(&s, "2:post_review", &job4));
    let (a, b) = (a.expect("first attempt"), b.expect("second attempt"));
    assert_eq!(a.0.id, b.0.id, "both attempts see the same job");
    assert!(a.1 ^ b.1, "exactly one attempt inserted it");

    // `@mantis remember` is a delivery effect too: a redelivery reuses the rule.
    let new_rule = NewRule {
        org_id: repo.org_id,
        repo_id: Some(repo.id),
        text: "prefer explicit error types".into(),
        scope: vec![],
        severity: Severity::Medium,
        enabled: true,
        origin: "learned".into(),
        created_by: None,
    };
    let (r1, made1) = db.create_rule_for_delivery(&s, "3:rule", &new_rule).await.unwrap();
    let (r2, made2) = db.create_rule_for_delivery(&s, "3:rule", &new_rule).await.unwrap();
    assert!(made1 && !made2, "the rule is created once");
    assert_eq!(r1.id, r2.id);
    let same_text =
        db.list_rules(repo.org_id, Some(repo.id)).await.unwrap().into_iter().filter(|r| r.text == "prefer explicit error types").count();
    assert_eq!(same_text, 1, "a redelivery does not add a second rule");

    let pr = pr(&db, repo.id).await;
    let rv = db.create_review(pr.id, repo.id, "h", "b", "api").await.unwrap();
    let task = AgentTask {
        id: TaskId::new(),
        agent: AgentKind::Security,
        scope: TaskScope::Files { paths: vec!["a.rs".into()] },
        objective: "check".into(),
        depends_on: vec![],
        priority: 1,
        attempt: 1,
    };
    db.insert_agent_task(rv.id, &task).await.unwrap();
    db.mark_agent_task_started(rv.id, &task).await.unwrap();
    db.insert_agent_event(&AgentEvent {
        task_id: task.id,
        agent: AgentKind::Security,
        at: chrono::Utc::now(),
        step: AgentStep::Note { message: "hi".into() },
    })
    .await
    .unwrap();
    db.finish_agent_task(&AgentResult {
        task_id: task.id,
        agent: AgentKind::Security,
        status: TaskStatus::Succeeded,
        findings: vec![],
        notes: vec![],
        steps: vec![],
        error: None,
        duration_ms: 12,
    })
    .await
    .unwrap();
    let tasks = db.list_agent_tasks(rv.id).await.unwrap();
    assert_eq!(tasks[0].status, "succeeded");
    assert_eq!(db.list_agent_events(rv.id, task.id.0).await.unwrap().len(), 1);

    let tr = db.create_test_run(Some(rv.id), repo.id, TestRunKind::ExistingSuite, "alpine", "true", None, None).await.unwrap();
    db.finish_test_run(
        tr.id,
        &TestExecution {
            outcome: TestOutcome::Blocked,
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            duration_ms: 0,
            blocker: Some("docker unavailable".into()),
            image: "alpine".into(),
            command: "true".into(),
        },
    )
    .await
    .unwrap();
    let tr = db.get_test_run(tr.id).await.unwrap();
    assert_eq!((tr.status.as_str(), tr.blocker.as_deref()), ("blocked", Some("docker unavailable")));

    assert!(db.cancel_review(rv.id).await.unwrap());
    assert_eq!(db.review_status(rv.id).await.unwrap(), "cancelled");

    db.upsert_knowledge(
        repo.id,
        &mantis_db::knowledge::NewKnowledgeDoc {
            slug: "index".into(),
            kind: "index".into(),
            title: "Overview".into(),
            content: "# x".into(),
            generated_by: "static".into(),
            source_sha: None,
        },
        None,
        false,
    )
    .await
    .unwrap();
    // user edit is preserved against regeneration
    db.upsert_knowledge(
        repo.id,
        &mantis_db::knowledge::NewKnowledgeDoc {
            slug: "index".into(),
            kind: "index".into(),
            title: "Overview".into(),
            content: "# mine".into(),
            generated_by: "user".into(),
            source_sha: None,
        },
        None,
        true,
    )
    .await
    .unwrap();
    let skipped = db
        .upsert_knowledge(
            repo.id,
            &mantis_db::knowledge::NewKnowledgeDoc {
                slug: "index".into(),
                kind: "index".into(),
                title: "Overview".into(),
                content: "# regenerated".into(),
                generated_by: "static".into(),
                source_sha: None,
            },
            None,
            false,
        )
        .await
        .unwrap();
    assert!(skipped.is_none());
    assert_eq!(db.get_knowledge(repo.id, "index").await.unwrap().content, "# mine");
}

fn unit(dims: &[(usize, f32)]) -> Vec<f32> {
    let mut v = vec![0.0f32; 384];
    for (i, x) in dims {
        v[*i] = *x;
    }
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    v.iter_mut().for_each(|x| *x /= n);
    v
}

#[tokio::test]
async fn embeddings_store_carry_over_and_semantic_search() {
    let db = db().await;
    let (_, repo) = org_repo(&db).await;
    let chunk = |start: u32, content: &str| NewChunk {
        path: "src/a.rs".into(),
        start_line: start,
        end_line: start + 2,
        symbol_key: None,
        content: content.into(),
    };
    db.replace_chunks(repo.id, &["src/a.rs".into()], &[chunk(1, "fn alpha() {}"), chunk(5, "fn beta() {}")]).await.unwrap();
    let pending = db.chunks_to_embed(repo.id, "m1", 10).await.unwrap();
    assert_eq!(pending.len(), 2);
    let ids: Vec<i64> = pending.iter().map(|(id, _)| *id).collect();
    db.set_chunk_embeddings("m1", &ids, vec![unit(&[(0, 1.0)]), unit(&[(1, 1.0)])]).await.unwrap();
    assert!(db.chunks_to_embed(repo.id, "m1", 10).await.unwrap().is_empty());
    assert_eq!(db.embedding_coverage(repo.id, "m1").await.unwrap(), (2, 2));
    // A different model's vector space is never reused.
    assert_eq!(db.chunks_to_embed(repo.id, "m2", 10).await.unwrap().len(), 2);

    let search = PgSearch::new(db.clone());
    let hits = search.semantic_chunks(repo.repo_id(), &unit(&[(0, 1.0), (1, 0.2)]), "m1", 0.5, 10).await.unwrap();
    assert_eq!(hits.len(), 1, "beta is below the similarity floor: {hits:?}");
    assert_eq!(hits[0].location.lines.start, 1);
    assert!(hits[0].score > 0.9);
    assert!(search.semantic_chunks(repo.repo_id(), &unit(&[(0, 1.0)]), "other-model", 0.0, 10).await.unwrap().is_empty());

    // Re-index the file: the unchanged chunk keeps its embedding, the edited one is re-embedded.
    db.replace_chunks(repo.id, &["src/a.rs".into()], &[chunk(1, "fn alpha() {}"), chunk(5, "fn beta() { changed() }")]).await.unwrap();
    let pending = db.chunks_to_embed(repo.id, "m1", 10).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert!(pending[0].1.contains("changed"));
    assert_eq!(db.all_chunks(repo.id).await.unwrap().len(), 2);
}

#[tokio::test]
async fn token_connect_never_takes_over_another_orgs_integration() {
    let db = db().await;
    let a = db.create_org("A", &uniq("org-a")).await.unwrap();
    let b = db.create_org("B", &uniq("org-b")).await.unwrap();
    let ext = uniq("ws/app");
    let cfg = serde_json::json!({"base_url": "https://gitlab.example.com"});
    let mine = db.upsert_own_integration(a.id, "gitlab", &ext, Some("ws"), "active", &cfg).await.unwrap().expect("new row");
    assert_eq!(mine.org_id, a.id);

    // Another organization connecting the same external id gets nothing, and A's row is unchanged.
    let other = serde_json::json!({"base_url": "https://evil.example.com"});
    assert!(db.upsert_own_integration(b.id, "gitlab", &ext, Some("evil"), "disabled", &other).await.unwrap().is_none());
    let row = db.get_integration_by_external("gitlab", &ext).await.unwrap().unwrap();
    assert_eq!((row.org_id, row.account.as_deref(), row.status.as_str(), &row.config), (a.id, Some("ws"), "active", &cfg));

    // The owner can update its own row.
    let again = db.upsert_own_integration(a.id, "gitlab", &ext, None, "active", &cfg).await.unwrap().unwrap();
    assert_eq!(again.id, mine.id);

    // Racing: two organizations connect a fresh id at once; exactly one wins, the other gets nothing.
    let ext2 = uniq("ws/race");
    let (ra, rb) = tokio::join!(
        db.upsert_own_integration(a.id, "bitbucket", &ext2, Some("ws"), "active", &cfg),
        db.upsert_own_integration(b.id, "bitbucket", &ext2, Some("ws"), "active", &cfg),
    );
    let (ra, rb) = (ra.unwrap(), rb.unwrap());
    assert_eq!(ra.is_some() as u8 + rb.is_some() as u8, 1, "exactly one organization owns it: {ra:?} {rb:?}");
    let owner = db.get_integration_by_external("bitbucket", &ext2).await.unwrap().unwrap().org_id;
    assert_eq!(owner, if ra.is_some() { a.id } else { b.id });
}

#[tokio::test]
async fn usage_counts_and_installer_orgs() {
    let db = db().await;
    let org = db.create_org("Test", &uniq("org")).await.unwrap().id;
    let owner = uniq("Owner");
    let repo = db
        .create_repo(&NewRepo {
            org_id: org,
            integration_id: None,
            provider: "github".into(),
            owner: owner.clone(),
            name: uniq("repo"),
            clone_url: "https://example.invalid/r.git".into(),
            default_branch: "main".into(),
            external_id: None,
            private: false,
        })
        .await
        .unwrap();
    let p = pr(&db, repo.id).await;
    let since = chrono::Utc::now() - chrono::Duration::minutes(1);
    let outcome = ReviewOutcome {
        summary: "s".into(),
        file_summaries: vec![],
        merge_score: MergeScore(4),
        diagram: None,
        findings: vec![],
        rejected: vec![],
        stats: Default::default(),
    };
    // Counted: a finished model review. Not counted: queued, skipped, the excluded one.
    let done = db.create_review(p.id, repo.id, "h1", "b", "opened").await.unwrap();
    db.complete_review(done.id, &outcome, &["anthropic:x".into()]).await.unwrap();
    let skipped = db.create_review(p.id, repo.id, "h2", "b", "opened").await.unwrap();
    db.complete_review(skipped.id, &outcome, &["skipped:limit".into()]).await.unwrap();
    let _queued = db.create_review(p.id, repo.id, "h3", "b", "opened").await.unwrap();
    let current = db.create_review(p.id, repo.id, "h4", "b", "opened").await.unwrap();
    db.complete_review(current.id, &outcome, &["anthropic:x".into()]).await.unwrap();
    assert_eq!(db.count_model_reviews(since, Some(&owner.to_uppercase()), current.id).await.unwrap(), 1, "owner match is case-insensitive");
    assert_eq!(db.count_model_reviews(since, Some(&uniq("nobody")), current.id).await.unwrap(), 0);
    assert!(db.count_model_reviews(since, None, current.id).await.unwrap() >= 1);

    let gh_id = 9_000_000_000 + i64::from(rand_u16());
    db.upsert_integration(org, "github", &uniq("inst"), Some("acct"), "active", &serde_json::json!({ "installed_by_github_id": gh_id }))
        .await
        .unwrap();
    assert_eq!(db.orgs_installed_by(gh_id).await.unwrap(), vec![org]);
    assert!(db.orgs_installed_by(gh_id + 1).await.unwrap().is_empty());
}

fn rand_u16() -> u16 {
    (Uuid::new_v4().as_u128() & 0xffff) as u16
}

#[tokio::test]
async fn installation_takes_over_a_read_only_repo() {
    let db = db().await;
    let adder = db.create_org("Adder", &uniq("adder")).await.unwrap().id;
    let owner_org = db.create_org("Owner", &uniq("owner")).await.unwrap().id;
    let (owner, name) = (uniq("o"), uniq("r"));
    let new = |org: Uuid, integration_id: Option<Uuid>| NewRepo {
        org_id: org,
        integration_id,
        provider: "github".into(),
        owner: owner.clone(),
        name: name.clone(),
        clone_url: "https://example.invalid/x.git".into(),
        default_branch: "main".into(),
        external_id: None,
        private: false,
    };
    // Someone adds the public repository read-only.
    let ro = db.create_repo(&new(adder, None)).await.unwrap();
    assert_eq!(ro.org_id, adder);
    // Its owner installs the App: the row moves to the installation's org.
    let i = db.upsert_integration(owner_org, "github", &uniq("inst"), Some(&owner), "active", &serde_json::json!({})).await.unwrap();
    let moved = db.upsert_repo(&new(owner_org, Some(i.id))).await.unwrap();
    assert_eq!((moved.id, moved.org_id, moved.integration_id), (ro.id, owner_org, Some(i.id)));
    // An installed repository never moves to another org.
    let other = db.create_org("Other", &uniq("other")).await.unwrap().id;
    let j = db.upsert_integration(other, "github", &uniq("inst"), Some(&owner), "active", &serde_json::json!({})).await.unwrap();
    assert_eq!(db.upsert_repo(&new(other, Some(j.id))).await.unwrap().org_id, owner_org);
}

#[tokio::test]
async fn chat_threads_messages_and_counts() {
    use mantis_db::chat::Admission;
    let db = db().await;
    let (org, repo) = org_repo(&db).await;
    let since = chrono::Utc::now() - chrono::Duration::minutes(1);
    let month = since - chrono::Duration::days(40);
    let t = db.create_chat_thread(org, repo.id, None, None, "dashboard", "Where is login handled?").await.unwrap();
    // Admission stores the question, its linked pending answer and a usage row together.
    let (q, a) = db.admit_and_ask(org, t.id, "Where is login handled?", Some("github:r:42"), since, 2, month, 0).await.unwrap().unwrap();
    assert_eq!((q.role.as_str(), a.role.as_str(), a.status.as_str(), a.answer_to), ("user", "assistant", "pending", Some(q.id)));
    assert_eq!(db.chat_message_by_key("github:r:42").await.unwrap().map(|m| m.id), Some(q.id));
    assert_eq!(db.chat_answer_for(q.id).await.unwrap().map(|m| m.id), Some(a.id));
    // A retry asking for a fresh answer to the same question gets the existing one.
    assert_eq!(db.add_chat_answer(t.id, q.id).await.unwrap().id, a.id);
    db.finish_chat_message(
        a.id,
        "done",
        "In [src/auth.rs:1-9].",
        &serde_json::json!([{"path": "src/auth.rs"}]),
        &["anthropic:x".into()],
        None,
        Some("abc1234"),
    )
    .await
    .unwrap();
    let msgs = db.chat_messages(t.id).await.unwrap();
    assert_eq!((msgs[1].status.as_str(), msgs[1].providers.clone()), ("done", vec!["anthropic:x".to_string()]));
    assert_eq!(msgs[1].source_sha.as_deref(), Some("abc1234"));
    // Cleanup after a refused question only removes a thread nobody has written to.
    assert!(!db.delete_empty_chat_thread(t.id).await.unwrap(), "a thread with messages is kept");
    let empty = db.create_chat_thread(org, repo.id, None, None, "dashboard", "empty").await.unwrap();
    assert!(db.delete_empty_chat_thread(empty.id).await.unwrap());
    assert!(db.get_chat_thread(empty.id).await.is_err());
    assert_eq!(db.list_chat_threads(repo.id, None, 10).await.unwrap().len(), 1);
    // Limits: the second question takes the last daily slot; a refused one leaves nothing behind.
    db.admit_and_ask(org, t.id, "second", None, since, 2, month, 0).await.unwrap().unwrap();
    assert_eq!(db.admit_and_ask(org, t.id, "third", None, since, 2, month, 0).await.unwrap().unwrap_err(), Admission::DailyLimit);
    assert_eq!(db.count_chat_usage(since, Some(org)).await.unwrap(), 2);
    assert_eq!(db.chat_messages(t.id).await.unwrap().len(), 4, "the refused question was not stored");
    // Daily limits are per organization; concurrent admissions never exceed the limit.
    let busy = db.create_org("Busy", &uniq("org")).await.unwrap().id;
    let bt = db.create_chat_thread(busy, repo.id, None, None, "dashboard", "busy").await.unwrap();
    let results = futures::future::join_all((0..8).map(|i| {
        let q = format!("q{i}");
        let db = db.clone();
        async move { db.admit_and_ask(busy, bt.id, &q, None, since, 3, month, 0).await }
    }))
    .await;
    assert_eq!(results.iter().filter(|r| matches!(r, Ok(Ok(_)))).count(), 3);
    // A pending answer from before a restart is marked failed.
    let (_, stale) = db.admit_and_ask(org, t.id, "stale?", None, since, 0, month, 0).await.unwrap().unwrap();
    assert!(db.fail_stale_chat_answers(chrono::Utc::now() + chrono::Duration::seconds(1)).await.unwrap() >= 1);
    assert_eq!(db.chat_answer_for(stale.answer_to.unwrap()).await.unwrap().unwrap().status, "failed");
    // Deleting a conversation keeps its usage.
    db.delete_chat_thread(t.id).await.unwrap();
    assert!(db.chat_messages(t.id).await.unwrap().is_empty());
    assert_eq!(db.count_chat_usage(since, Some(org)).await.unwrap(), 3);
}
