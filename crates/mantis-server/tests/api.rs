//! Axum integration tests (tower::ServiceExt) against a real Postgres:
//! `MANTIS_TEST_DATABASE_URL`, or a Testcontainers pgvector instance.

use axum::{body::Body, http::Request, Router};
use http_body_util::BodyExt;
use mantis_server::{config::AppConfig, state::AppState};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

struct T {
    app: Router,
    state: AppState,
    _dir: tempfile::TempDir,
}

async fn setup() -> T {
    let url = mantis_db::testing::database_url().await;
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig::for_tests(&url, dir.path().join("data"));
    let db = mantis_db::Db::connect(&url, 5).await.unwrap();
    db.migrate().await.unwrap();
    let state = AppState::with_db(cfg, db).await.unwrap();
    T { app: mantis_server::app(state.clone()), state, _dir: dir }
}

impl T {
    async fn req(&self, method: &str, path: &str, cookie: Option<&str>, body: Option<Value>) -> (u16, Value, Option<String>) {
        let mut b = Request::builder().method(method).uri(path).header("content-type", "application/json");
        if let Some(c) = cookie {
            b = b.header("cookie", c);
        }
        let body = body.map(|v| Body::from(v.to_string())).unwrap_or_else(Body::empty);
        let resp = self.app.clone().oneshot(b.body(body).unwrap()).await.unwrap();
        let status = resp.status().as_u16();
        let set_cookie = resp.headers().get("set-cookie").map(|v| v.to_str().unwrap().split(';').next().unwrap().to_string());
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null), set_cookie)
    }

    async fn login(&self, login: &str) -> String {
        let (s, _, c) = self.req("POST", "/api/auth/dev-login", None, Some(json!({"login": login}))).await;
        assert_eq!(s, 200);
        c.expect("session cookie")
    }
}

fn uniq(p: &str) -> String {
    format!("{p}-{}", &Uuid::new_v4().simple().to_string()[..8])
}

fn git_repo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        assert!(std::process::Command::new("git").args(args).current_dir(d.path()).output().unwrap().status.success(), "{args:?}")
    };
    run(&["init", "-q", "-b", "main"]);
    std::fs::write(d.path().join("lib.py"), "def add(a, b):\n    return a + b\n").unwrap();
    run(&["add", "-A"]);
    run(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "init"]);
    d
}

#[tokio::test]
async fn dev_login_me_and_logout() {
    let t = setup().await;
    let (s, body, _) = t.req("GET", "/api/auth/me", None, None).await;
    assert_eq!(s, 401);
    assert_eq!(body["error"]["code"], "unauthorized");
    let c = t.login(&uniq("dev")).await;
    assert!(c.starts_with("mantis_session="));
    let (s, me, _) = t.req("GET", "/api/auth/me", Some(&c), None).await;
    assert_eq!(s, 200);
    assert_eq!(me["org"]["slug"], "local");
    assert!(me["user"]["login"].as_str().unwrap().starts_with("dev-"));
    let (s, _, _) = t.req("POST", "/api/auth/logout", Some(&c), None).await;
    assert_eq!(s, 204);
    let (s, _, _) = t.req("GET", "/api/auth/me", Some(&c), None).await;
    assert_eq!(s, 401);
    let (s, h, _) = t.req("GET", "/api/health", None, None).await;
    assert_eq!((s, h["db"].clone()), (200, json!(true)));
}

#[tokio::test]
async fn local_repo_settings_and_rbac() {
    let t = setup().await;
    let owner = t.login("dev").await;
    // The first dev user of the local org becomes its owner, but tests run
    // concurrently on one database, so make this test's user the owner explicitly.
    sqlx::query("UPDATE memberships SET role = 'owner' WHERE user_id = (SELECT id FROM users WHERE login = 'dev')")
        .execute(&t.state.db.pool)
        .await
        .unwrap();
    let repo_dir = git_repo();
    let (s, repo, _) = t.req("POST", "/api/repos", Some(&owner), Some(json!({"provider": "local", "path": repo_dir.path()}))).await;
    assert_eq!(s, 201, "{repo}");
    assert_eq!(repo["provider"], "local");
    assert_eq!(repo["default_branch"], "main");
    let id = repo["id"].as_str().unwrap().to_string();
    // duplicate → conflict; non-repo / outside-root paths rejected
    let (s, _, _) = t.req("POST", "/api/repos", Some(&owner), Some(json!({"provider": "local", "path": repo_dir.path()}))).await;
    assert_eq!(s, 409);
    let (s, e, _) = t.req("POST", "/api/repos", Some(&owner), Some(json!({"provider": "local", "path": "/etc"}))).await;
    assert!(s == 403 || s == 400, "{e}");
    let (s, b, _) = t.req("GET", &format!("/api/repos/{id}/branches"), Some(&owner), None).await;
    assert_eq!(s, 200);
    assert_eq!(b[0]["name"], "main");

    let (s, r, _) = t.req("PATCH", &format!("/api/repos/{id}/settings"), Some(&owner), Some(json!({"maxComments": 3}))).await;
    assert_eq!(s, 200, "{r}");
    assert_eq!(r["settings"]["maxComments"], 3);
    let (s, e, _) = t.req("PATCH", &format!("/api/repos/{id}/settings"), Some(&owner), Some(json!({"maxComents": 3}))).await;
    assert_eq!((s, e["error"]["code"].clone()), (400, json!("invalid")));
    let (s, cfg, _) = t.req("GET", "/api/settings", Some(&owner), None).await;
    assert_eq!(s, 200);
    assert!(cfg["maxComments"].is_number());

    // A second dev user joins as member; demote to viewer and check RBAC.
    let login = uniq("viewer");
    let viewer = t.login(&login).await;
    let u = t.state.db.get_user_by_login(&login).await.unwrap().unwrap();
    let org = t.state.db.get_org_by_slug("local").await.unwrap().unwrap();
    t.state.db.update_member_role(org.id, u.id, "viewer").await.unwrap();
    let (s, e, _) = t.req("POST", "/api/rules", Some(&viewer), Some(json!({"text": "x"}))).await;
    assert_eq!((s, e["error"]["code"].clone()), (403, json!("forbidden")));
    let (s, _, _) = t.req("PATCH", "/api/settings", Some(&viewer), Some(json!({"maxComments": 1}))).await;
    assert_eq!(s, 403);
    let (s, _, _) = t.req("GET", &format!("/api/repos/{id}"), Some(&viewer), None).await;
    assert_eq!(s, 200, "viewers can read");
    // cross-origin mutation blocked
    let resp = t
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/rules")
                .header("cookie", &owner)
                .header("origin", "https://evil.example")
                .header("content-type", "application/json")
                .body(Body::from("{\"text\":\"x\"}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 403);

    let (s, _, _) = t.req("DELETE", &format!("/api/repos/{id}"), Some(&owner), None).await;
    assert_eq!(s, 204);
}

#[tokio::test]
async fn rules_crud_and_findings_filters() {
    let t = setup().await;
    let c = t.login("dev").await;
    let (s, rule, _) =
        t.req("POST", "/api/rules", Some(&c), Some(json!({"text": "No println in libs", "scope": ["src/**"], "severity": "low"}))).await;
    assert_eq!(s, 201, "{rule}");
    let rid = rule["id"].as_str().unwrap();
    let (_, rules, _) = t.req("GET", "/api/rules", Some(&c), None).await;
    assert!(rules.as_array().unwrap().iter().any(|r| r["id"] == rule["id"]));
    let (s, r, _) = t.req("PATCH", &format!("/api/rules/{rid}"), Some(&c), Some(json!({"enabled": false}))).await;
    assert_eq!((s, r["enabled"].clone()), (200, json!(false)));
    let (s, _, _) = t.req("POST", "/api/rules", Some(&c), Some(json!({"text": "  "}))).await;
    assert_eq!(s, 400);
    let (s, _, _) = t.req("DELETE", &format!("/api/rules/{rid}"), Some(&c), None).await;
    assert_eq!(s, 204);
    let (s, _, _) = t.req("DELETE", &format!("/api/rules/{rid}"), Some(&c), None).await;
    assert_eq!(s, 404);

    // Seed a repo/PR/review/finding directly, then filter through the API.
    let org = t.state.db.get_org_by_slug("local").await.unwrap().unwrap();
    let repo = t
        .state
        .db
        .create_repo(&mantis_db::repos::NewRepo {
            org_id: org.id,
            integration_id: None,
            provider: "local".into(),
            owner: "t".into(),
            name: uniq("r"),
            clone_url: "/tmp/none".into(),
            default_branch: "main".into(),
            external_id: None,
            private: true,
        })
        .await
        .unwrap();
    let pr = t
        .state
        .db
        .upsert_pull_request(&mantis_db::pulls::UpsertPullRequest {
            repo_id: repo.id,
            title: "t".into(),
            author: "a".into(),
            base_ref: "main".into(),
            head_ref: "f".into(),
            base_sha: "b".into(),
            head_sha: "h".into(),
            state: "open".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let rv = t.state.db.create_review(pr.id, repo.id, "h", "b", "manual").await.unwrap();
    let title = uniq("Injected-SQL");
    let f = mantis_core::Finding {
        id: mantis_core::FindingId::new(),
        title: title.clone(),
        body: "b".into(),
        category: mantis_core::FindingCategory::Injection,
        severity: mantis_core::Severity::High,
        confidence: mantis_core::Confidence::new(0.9),
        source: mantis_core::FindingSource::Static,
        location: mantis_core::CodeLocation { path: "a.py".into(), lines: mantis_core::LineRange::single(1) },
        related: vec![],
        evidence: vec![],
        suggested_fix: None,
        agents: vec![mantis_core::AgentKind::Security],
        provider: Some("mock:deterministic".into()),
        rule_id: None,
        fingerprint: mantis_core::Finding::compute_fingerprint(mantis_core::FindingCategory::Injection, "a.py", &title),
        status: mantis_core::FindingStatus::Open,
        validation: None,
    };
    t.state.db.insert_findings(rv.id, pr.id, repo.id, std::slice::from_ref(&f)).await.unwrap();
    let q = format!("/api/findings?repo={}&severity=high&category=injection&q={}", repo.id, &title[..12]);
    let (s, list, _) = t.req("GET", &q, Some(&c), None).await;
    assert_eq!(s, 200);
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["pr"]["number"], pr.number);
    assert_eq!(list[0]["repo"]["provider"], "local");
    let (_, none, _) = t.req("GET", &format!("/api/findings?repo={}&severity=low", repo.id), Some(&c), None).await;
    assert!(none.as_array().unwrap().is_empty());
    let (s, fb, _) = t.req("POST", &format!("/api/findings/{}/feedback", f.id), Some(&c), Some(json!({"kind": "upvote"}))).await;
    assert_eq!((s, fb["feedback"]["upvotes"].clone()), (201, json!(1)));
    let (s, p, _) = t.req("PATCH", &format!("/api/findings/{}", f.id), Some(&c), Some(json!({"status": "dismissed"}))).await;
    assert_eq!((s, p["status"].clone()), (200, json!("dismissed")));
    let (s, _, _) = t.req("PATCH", &format!("/api/findings/{}", f.id), Some(&c), Some(json!({"status": "bogus"}))).await;
    assert_eq!(s, 400);
    let (s, ov, _) = t.req("GET", &format!("/api/analytics/overview?repo={}", repo.id), Some(&c), None).await;
    assert_eq!((s, ov["findings_total"].clone()), (200, json!(1)));
}

#[tokio::test]
async fn webhook_signature_and_idempotency() {
    let t = setup().await;
    let body = json!({"zen": "Keep it simple", "hook_id": 1}).to_string();
    let sig = mantis_integrations::webhook::sign(b"test-webhook-secret", body.as_bytes());
    let delivery = Uuid::new_v4().to_string();
    let send = |sig: String, delivery: String, body: String| {
        let app = t.app.clone();
        async move {
            let r = Request::builder()
                .method("POST")
                .uri("/api/webhooks/github")
                .header("x-github-event", "ping")
                .header("x-github-delivery", delivery)
                .header("x-hub-signature-256", sig)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap();
            let resp = app.oneshot(r).await.unwrap();
            let s = resp.status().as_u16();
            let b = resp.into_body().collect().await.unwrap().to_bytes();
            (s, serde_json::from_slice::<Value>(&b).unwrap_or(Value::Null))
        }
    };
    let (s, b) = send(sig.clone(), delivery.clone(), body.clone()).await;
    assert_eq!((s, b["status"].clone()), (202, json!("processed")));
    let (s, b) = send(sig.clone(), delivery.clone(), body.clone()).await;
    assert_eq!((s, b["status"].clone()), (200, json!("duplicate")));
    let (s, _) = send("sha256=00".into(), Uuid::new_v4().to_string(), body.clone()).await;
    assert_eq!(s, 401);
    let (s, _) = send(sig, Uuid::new_v4().to_string(), format!("{body} ")).await;
    assert_eq!(s, 401, "signature covers the exact body");
    assert_eq!(t.state.db.get_webhook_delivery(&delivery).await.unwrap().unwrap().status, "processed");
}

/// A delivery whose handler and final status write both failed stays `received`.
/// A redelivery must not be swallowed as a duplicate: it gets 503 + Retry-After
/// until the row is stale, then it is reclaimed and processed.
#[tokio::test]
async fn stuck_delivery_is_retried_not_swallowed() {
    let t = setup().await;
    let body = json!({"zen": "Keep it simple", "hook_id": 2}).to_string();
    let sig = mantis_integrations::webhook::sign(b"test-webhook-secret", body.as_bytes());
    let delivery = Uuid::new_v4().to_string();
    // The first attempt claimed the delivery, then neither its work nor its status write landed.
    assert!(t.state.db.record_webhook_delivery(&delivery, "github", "ping", None, None, &json!({})).await.unwrap());
    let send = || {
        let r = Request::builder()
            .method("POST")
            .uri("/api/webhooks/github")
            .header("x-github-event", "ping")
            .header("x-github-delivery", delivery.clone())
            .header("x-hub-signature-256", sig.clone())
            .header("content-type", "application/json")
            .body(Body::from(body.clone()))
            .unwrap();
        t.app.clone().oneshot(r)
    };
    let early = send().await.unwrap();
    assert_eq!(early.status().as_u16(), 503, "an early redelivery is asked to retry, not told it is a duplicate");
    assert_eq!(early.headers().get("retry-after").and_then(|v| v.to_str().ok()), Some("60"));
    assert_eq!(t.state.db.get_webhook_delivery(&delivery).await.unwrap().unwrap().status, "received");

    sqlx::query("UPDATE webhook_deliveries SET received_at = now() - interval '11 minutes' WHERE delivery_id=$1")
        .bind(&delivery)
        .execute(&t.state.db.pool)
        .await
        .unwrap();
    let late = send().await.unwrap();
    assert_eq!(late.status().as_u16(), 202, "a stale delivery is reclaimed and processed");
    assert_eq!(t.state.db.get_webhook_delivery(&delivery).await.unwrap().unwrap().status, "processed");
    assert_eq!(send().await.unwrap().status().as_u16(), 200, "now a real duplicate");
}

#[tokio::test]
async fn index_then_hybrid_search_uses_tantivy_pgvector_and_postgres() {
    let t = setup().await;
    let user = t.login(&uniq("searcher")).await;
    sqlx::query("UPDATE memberships SET role = 'owner' WHERE user_id = (SELECT id FROM users WHERE login LIKE 'searcher-%' ORDER BY created_at DESC LIMIT 1)")
        .execute(&t.state.db.pool)
        .await
        .unwrap();
    let d = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        assert!(std::process::Command::new("git").args(args).current_dir(d.path()).output().unwrap().status.success(), "{args:?}")
    };
    run(&["init", "-q", "-b", "main"]);
    std::fs::create_dir_all(d.path().join("src")).unwrap();
    std::fs::write(
        d.path().join("src/users.py"),
        "def fetch_user_profile(user_id):\n    return db.query(user_id)\n\n\ndef delete_account(user_id):\n    profile = fetch_user_profile(user_id)\n    audit.log(profile)\n",
    )
    .unwrap();
    std::fs::write(d.path().join("src/chart.py"), "def render_legend(chart):\n    return chart.legend\n").unwrap();
    run(&["add", "-A"]);
    run(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "init"]);

    let (s, repo, _) =
        t.req("POST", "/api/repos", Some(&user), Some(json!({"provider": "local", "path": d.path(), "name": uniq("search")}))).await;
    assert_eq!(s, 201, "{repo}");
    let id: Uuid = repo["id"].as_str().unwrap().parse().unwrap();
    let res = mantis_server::pipeline::index::run(&t.state, id, Some("full"), &tokio_util::sync::CancellationToken::new()).await.unwrap();
    assert!(res.counts.files_total >= 2);

    // Tantivy index on disk, embeddings for every chunk.
    assert!(t.state.cfg.data_dir.join("search").join(id.to_string()).join("meta.json").is_file());
    let row = t.state.db.get_repo(id).await.unwrap();
    let emb = &row.stats["embeddings"];
    assert_eq!(emb["model"], "hashing-v1-384", "{emb}");
    assert!(emb["total"].as_i64().unwrap() > 0 && emb["embedded"] == emb["total"], "{emb}");

    // camelCase query → snake_case definition ranks first.
    let (s, hits, _) = t.req("GET", &format!("/api/repos/{id}/search?q=fetchUserProfile"), Some(&user), None).await;
    assert_eq!(s, 200, "{hits}");
    assert_eq!(hits[0]["location"]["path"], "src/users.py", "{hits}");
    assert_eq!(hits[0]["location"]["lines"]["start"], 1, "{hits}");
    let (_, hits, _) = t.req("GET", &format!("/api/repos/{id}/search?q=legend"), Some(&user), None).await;
    assert_eq!(hits[0]["location"]["path"], "src/chart.py", "{hits}");
    let (_, none, _) = t.req("GET", &format!("/api/repos/{id}/search?q=zzqqxxnothing"), Some(&user), None).await;
    assert_eq!(none, json!([]), "no lexical match and no confident vector match → nothing");

    // Losing the derived index is harmless: search still answers from Postgres
    // and the index is rebuilt in the background from the source of truth.
    t.state.search.remove(id);
    let (_, hits, _) = t.req("GET", &format!("/api/repos/{id}/search?q=delete_account&limit=5"), Some(&user), None).await;
    assert_eq!(hits[0]["location"]["path"], "src/users.py", "{hits}");
    for _ in 0..50 {
        if t.state.cfg.data_dir.join("search").join(id.to_string()).join("meta.json").is_file() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(t.state.cfg.data_dir.join("search").join(id.to_string()).join("meta.json").is_file(), "rebuilt");
}

#[tokio::test]
async fn request_validation_rejects_bad_input_with_field_messages() {
    let t = setup().await;
    let c = t.login(&uniq("val")).await;
    let (s, e, _) = t.req("POST", "/api/auth/dev-login", None, Some(json!({"login": ""}))).await;
    assert_eq!((s, e["error"]["code"].clone()), (400, json!("invalid")), "{e}");
    let (s, e, _) = t.req("GET", "/api/findings?limit=0", Some(&c), None).await;
    assert_eq!(s, 400, "{e}");
    assert!(e["error"]["message"].as_str().unwrap().contains("field `limit` must be between 1 and 1000"), "{e}");
    let (s, e, _) = t.req("POST", "/api/repos", Some(&c), Some(json!({"provider": "svn", "path": "/tmp/x"}))).await;
    assert_eq!(s, 400, "{e}");
    assert!(e["error"]["message"].as_str().unwrap().contains("field `provider` must be one of"), "{e}");
    let long = "x".repeat(2001);
    let (s, e, _) = t.req("POST", "/api/rules", Some(&c), Some(json!({"text": long}))).await;
    assert_eq!(s, 400, "{e}");
    assert!(e["error"]["message"].as_str().unwrap().contains("field `text` length must be between 1 and 2000"), "{e}");
    // Valid requests still pass.
    let (s, _, _) = t.req("GET", "/api/findings?limit=5", Some(&c), None).await;
    assert_eq!(s, 200);
}

#[tokio::test]
async fn embedding_provider_outage_degrades_to_lexical_search() {
    let t = setup().await;
    let user = t.login(&uniq("outage")).await;
    sqlx::query("UPDATE memberships SET role = 'owner' WHERE user_id = (SELECT id FROM users WHERE login LIKE 'outage-%' ORDER BY created_at DESC LIMIT 1)")
        .execute(&t.state.db.pool)
        .await
        .unwrap();
    let d = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        assert!(std::process::Command::new("git").args(args).current_dir(d.path()).output().unwrap().status.success(), "{args:?}")
    };
    run(&["init", "-q", "-b", "main"]);
    std::fs::write(d.path().join("billing.py"), "def apply_discount(total, pct):\n    return total * (1 - pct / 100)\n").unwrap();
    run(&["add", "-A"]);
    run(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "init"]);
    let (s, repo, _) =
        t.req("POST", "/api/repos", Some(&user), Some(json!({"provider": "local", "path": d.path(), "name": uniq("outage")}))).await;
    assert_eq!(s, 201, "{repo}");
    let id: Uuid = repo["id"].as_str().unwrap().parse().unwrap();
    mantis_server::pipeline::index::run(&t.state, id, Some("full"), &tokio_util::sync::CancellationToken::new()).await.unwrap();

    // A search service whose embedding provider is down (mockall).
    let mut emb = mantis_ai::embeddings::MockEmbedder::new();
    emb.expect_model_id().return_const("vendor:down:384".to_string());
    emb.expect_min_similarity().return_const(0.5f32);
    emb.expect_max_batch().return_const(16usize);
    emb.expect_embed().returning(|_, _| {
        Err(mantis_core::MantisError::Provider { provider: "vendor".into(), message: "HTTP 503".into(), retryable: true })
    });
    let dir = tempfile::tempdir().unwrap();
    let search = mantis_server::search::HybridSearch::new(
        t.state.db.clone(),
        Some(std::sync::Arc::new(emb)),
        mantis_server::cache::Cache::disabled(),
        dir.path().to_path_buf(),
    );
    let stats = search.embed_pending(id).await;
    assert!(stats.error.as_deref().unwrap_or("").contains("503"), "{stats:?}");
    assert_eq!(stats.embedded_now, 0);
    let hits = search.search(mantis_core::RepoId(id), "applyDiscount", 5).await.unwrap();
    assert_eq!(hits[0].location.path, "billing.py", "{hits:?}");
}

#[tokio::test]
async fn review_records_size_report_and_offers_fix_hand_off() {
    let t = setup().await;
    let user = t.login(&uniq("fixer")).await;
    sqlx::query("UPDATE memberships SET role = 'owner' WHERE user_id = (SELECT id FROM users WHERE login LIKE 'fixer-%' ORDER BY created_at DESC LIMIT 1)")
        .execute(&t.state.db.pool)
        .await
        .unwrap();
    let d = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        assert!(std::process::Command::new("git").args(args).current_dir(d.path()).output().unwrap().status.success(), "{args:?}")
    };
    run(&["init", "-q", "-b", "main"]);
    std::fs::write(
        d.path().join("db.py"),
        "def get_user(conn, user_id):\n    return conn.execute(\"SELECT * FROM users WHERE id = ?\", (user_id,)).fetchone()\n",
    )
    .unwrap();
    run(&["add", "-A"]);
    run(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "init"]);
    run(&["checkout", "-q", "-b", "feature"]);
    std::fs::write(
        d.path().join("db.py"),
        "def get_user(conn, user_id):\n    return conn.execute(\"SELECT * FROM users WHERE id = ?\", (user_id,)).fetchone()\n\n\ndef find_user(conn, name):\n    return conn.execute(f\"SELECT * FROM users WHERE name = '{name}'\").fetchone()\n",
    )
    .unwrap();
    std::fs::write(d.path().join("package-lock.json"), "{\"lockfileVersion\": 3}\n").unwrap();
    run(&["add", "-A"]);
    run(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "add find_user"]);

    let (s, repo, _) =
        t.req("POST", "/api/repos", Some(&user), Some(json!({"provider": "local", "path": d.path(), "name": uniq("fix")}))).await;
    assert_eq!(s, 201, "{repo}");
    let id = repo["id"].as_str().unwrap().to_string();
    let (s, pr, _) = t
        .req(
            "POST",
            &format!("/api/repos/{id}/pulls/local"),
            Some(&user),
            Some(json!({"base": "main", "head": "feature", "title": "Add lookup"})),
        )
        .await;
    assert_eq!(s, 201, "{pr}");
    let review_id: Uuid = pr["review"]["id"].as_str().unwrap().parse().unwrap();
    mantis_server::pipeline::review::run(&t.state, review_id, tokio_util::sync::CancellationToken::new()).await.unwrap();

    let row = t.state.db.get_review(review_id).await.unwrap();
    let size = row.size().expect("size report stored");
    assert_eq!(size.files, 1, "the lockfile is excluded by default: {size:?}");
    assert_eq!(size.excluded_files, 1);
    assert_eq!(size.bucket, mantis_core::SizeBucket::XS);
    assert!(!size.large);

    let findings = t.state.db.review_findings(review_id).await.unwrap();
    let sqli = findings.iter().find(|f| f.category == "injection" && f.status == "open").expect("sql injection finding");
    let (s, fix, _) = t.req("GET", &format!("/api/findings/{}/fix", sqli.id), Some(&user), None).await;
    assert_eq!(s, 200, "{fix}");
    let prompt = fix["prompt"].as_str().unwrap();
    assert!(prompt.contains("db.py:") && prompt.contains("branch `feature`"), "{prompt}");
    assert!(fix["cursor_web_url"].as_str().unwrap().starts_with("https://cursor.com/link/prompt?text="));
    assert!(fix["cursor_url"].as_str().unwrap().starts_with("cursor://anysphere.cursor-deeplink/prompt?text="));
    let (s, _, _) = t.req("GET", &format!("/api/findings/{}/fix", Uuid::new_v4()), Some(&user), None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn reset_learning_is_admin_only_and_clears_by_scope() {
    let t = setup().await;
    let org = || async { t.state.db.get_org_by_slug("local").await.unwrap().unwrap() };
    let admin_login = uniq("resetter");
    let admin = t.login(&admin_login).await;
    let au = t.state.db.get_user_by_login(&admin_login).await.unwrap().unwrap();
    t.state.db.update_member_role(org().await.id, au.id, "admin").await.unwrap();
    let member_login = uniq("member");
    let member = t.login(&member_login).await;
    let mu = t.state.db.get_user_by_login(&member_login).await.unwrap().unwrap();
    t.state.db.update_member_role(org().await.id, mu.id, "member").await.unwrap();

    let repo_dir = git_repo();
    let (s, repo, _) = t.req("POST", "/api/repos", Some(&admin), Some(json!({"provider": "local", "path": repo_dir.path()}))).await;
    assert_eq!(s, 201, "{repo}");
    let id: Uuid = repo["id"].as_str().unwrap().parse().unwrap();
    t.state.db.increment_learning(id, "style", 5, 0, 0, 3).await.unwrap();
    t.state
        .db
        .create_rule(&mantis_db::rules::NewRule {
            org_id: org().await.id,
            repo_id: Some(id),
            text: "Prefer Result over panics".into(),
            scope: vec![],
            severity: mantis_core::Severity::Medium,
            enabled: true,
            origin: "learned".into(),
            created_by: None,
        })
        .await
        .unwrap();
    let (_, detail, _) = t.req("GET", &format!("/api/repos/{id}"), Some(&admin), None).await;
    assert_eq!(detail["suppressed_categories"], json!(["style"]));

    // members can't reset; a bad scope is rejected with a field message
    let (s, e, _) = t.req("DELETE", &format!("/api/repos/{id}/learning"), Some(&member), None).await;
    assert_eq!((s, e["error"]["code"].clone()), (403, json!("forbidden")));
    let (s, e, _) = t.req("DELETE", &format!("/api/repos/{id}/learning?scope=votes"), Some(&admin), None).await;
    assert_eq!(s, 400, "{e}");

    // default scope clears feedback and counters, keeps rules
    let (s, r, _) = t.req("DELETE", &format!("/api/repos/{id}/learning"), Some(&admin), None).await;
    assert_eq!(s, 200, "{r}");
    assert_eq!(r["scope"], "feedback");
    assert_eq!(r["removed"], json!({"feedback": 0, "stats": 1, "rules": 0}));
    let (_, detail, _) = t.req("GET", &format!("/api/repos/{id}"), Some(&admin), None).await;
    assert_eq!(detail["learning"], json!([]));
    assert_eq!(detail["suppressed_categories"], json!([]));

    let (s, r, _) = t.req("DELETE", &format!("/api/repos/{id}/learning?scope=all"), Some(&admin), None).await;
    assert_eq!(s, 200, "{r}");
    assert_eq!(r["removed"]["rules"], 1);
    let audit: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'repo.learning_reset' AND user_id = $1")
        .bind(au.id)
        .fetch_one(&t.state.db.pool)
        .await
        .unwrap();
    assert_eq!(audit, 2);

    let (s, _, _) = t.req("DELETE", &format!("/api/repos/{id}"), Some(&admin), None).await;
    assert_eq!(s, 204);
}

#[tokio::test]
async fn ask_mantis_answers_from_indexed_code_and_keeps_the_thread() {
    let t = setup().await;
    let user = t.login(&uniq("asker")).await;
    let d = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        assert!(std::process::Command::new("git").args(args).current_dir(d.path()).output().unwrap().status.success(), "{args:?}")
    };
    run(&["init", "-q", "-b", "main"]);
    std::fs::create_dir_all(d.path().join("src")).unwrap();
    std::fs::write(d.path().join("src/auth.py"), "def check_password(user, password):\n    return hash(password) == user.password_hash\n")
        .unwrap();
    run(&["add", "-A"]);
    run(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "init"]);
    let (s, repo, _) =
        t.req("POST", "/api/repos", Some(&user), Some(json!({"provider": "local", "path": d.path(), "name": uniq("ask")}))).await;
    assert_eq!(s, 201, "{repo}");
    let id: Uuid = repo["id"].as_str().unwrap().parse().unwrap();
    mantis_server::pipeline::index::run(&t.state, id, Some("full"), &tokio_util::sync::CancellationToken::new()).await.unwrap();

    let (s, e, _) = t.req("POST", &format!("/api/repos/{id}/chat"), Some(&user), Some(json!({"question": "x"}))).await;
    assert_eq!(s, 400, "too short: {e}");
    let (s, r, _) =
        t.req("POST", &format!("/api/repos/{id}/chat"), Some(&user), Some(json!({"question": "Where is check_password defined?"}))).await;
    assert_eq!(s, 202, "{r}");
    let thread = r["thread_id"].as_str().unwrap().to_string();
    // The answer is written in the background; no model is configured in tests,
    // so it lists the relevant code (and says so) instead of inventing text.
    let mut answer = Value::Null;
    for _ in 0..100 {
        let (_, th, _) = t.req("GET", &format!("/api/chat/threads/{thread}"), Some(&user), None).await;
        answer = th["messages"][1].clone();
        if answer["status"] != "pending" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(answer["status"], "done", "{answer}");
    assert!(answer["content"].as_str().unwrap().starts_with("No AI model is configured"), "{answer}");
    assert!(answer["content"].as_str().unwrap().contains("[src/auth.py:1-"), "{answer}");
    assert_eq!(answer["sources"][0]["path"], "src/auth.py");
    assert_eq!(answer["sources"][0]["cited"], true);
    let (_, threads, _) = t.req("GET", &format!("/api/repos/{id}/chat/threads"), Some(&user), None).await;
    assert_eq!(threads[0]["title"], "Where is check_password defined?");
    // Another organization cannot read the thread.
    let other = t.login(&uniq("outsider")).await;
    sqlx::query(
        "DELETE FROM memberships WHERE user_id = (SELECT id FROM users WHERE login LIKE 'outsider-%' ORDER BY created_at DESC LIMIT 1)",
    )
    .execute(&t.state.db.pool)
    .await
    .unwrap();
    let (s, _, _) = t.req("GET", &format!("/api/chat/threads/{thread}"), Some(&other), None).await;
    assert!(s == 403 || s == 404, "{s}");
}

async fn bearer(t: &T, method: &str, path: &str, token: &str, body: Option<Value>) -> (u16, Value) {
    let mut b = Request::builder().method(method).uri(path).header("content-type", "application/json");
    b = b.header("authorization", format!("Bearer {token}"));
    let body = body.map(|v| Body::from(v.to_string())).unwrap_or_else(Body::empty);
    let resp = t.app.clone().oneshot(b.body(body).unwrap()).await.unwrap();
    let status = resp.status().as_u16();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn service_api_tokens() {
    let t = setup().await;
    let login = uniq("tok");
    let c = t.login(&login).await;
    sqlx::query("UPDATE memberships SET role = 'admin' WHERE user_id = (SELECT id FROM users WHERE login = $1)")
        .bind(&login)
        .execute(&t.state.db.pool)
        .await
        .unwrap();

    // create: the value is returned once, never listed
    let (s, tok, _) = t.req("POST", "/api/org/api-tokens", Some(&c), Some(json!({"name": "gryfyn", "role": "member"}))).await;
    assert_eq!(s, 201, "{tok}");
    let token = tok["token"].as_str().unwrap().to_string();
    assert!(token.starts_with("mantis_") && token.len() == 7 + 64);
    assert!(tok.get("token_hash").is_none());
    let (s, list, _) = t.req("GET", "/api/org/api-tokens", Some(&c), None).await;
    assert_eq!(s, 200);
    assert!(list.as_array().unwrap().iter().any(|r| r["id"] == tok["id"] && r.get("token").is_none() && r.get("token_hash").is_none()));
    // owner tokens are refused
    let (s, _, _) = t.req("POST", "/api/org/api-tokens", Some(&c), Some(json!({"name": "x", "role": "owner"}))).await;
    assert_eq!(s, 400);

    // the token authenticates as its creator, with the token's role
    let (s, me) = bearer(&t, "GET", "/api/auth/me", &token, None).await;
    assert_eq!(s, 200, "{me}");
    assert_eq!(me["user"]["login"], login.as_str());
    assert_eq!(me["role"], "member");
    // member can register a repo (mutation) without a cookie or Origin
    let repo_dir = git_repo();
    let (s, repo) = bearer(&t, "POST", "/api/repos", &token, Some(json!({"provider": "local", "path": repo_dir.path()}))).await;
    assert_eq!(s, 201, "{repo}");
    // but a token cannot manage tokens, even with an admin creator
    let (s, _) = bearer(&t, "POST", "/api/org/api-tokens", &token, Some(json!({"name": "y"}))).await;
    assert_eq!(s, 403);
    // nor list them
    let (s, _) = bearer(&t, "GET", "/api/org/api-tokens", &token, None).await;
    assert_eq!(s, 403);
    // a foreign (non-MANTIS) bearer next to a valid session cookie does not override the cookie
    let req = Request::builder()
        .uri("/api/auth/me")
        .header("cookie", &c)
        .header("authorization", "Bearer some-proxy-token")
        .body(Body::empty())
        .unwrap();
    assert_eq!(t.app.clone().oneshot(req).await.unwrap().status().as_u16(), 200);
    // last_used_at recorded
    let (_, list, _) = t.req("GET", "/api/org/api-tokens", Some(&c), None).await;
    assert!(!list.as_array().unwrap().iter().find(|r| r["id"] == tok["id"]).unwrap()["last_used_at"].is_null());

    // a viewer token cannot mutate
    let (_, vt, _) = t.req("POST", "/api/org/api-tokens", Some(&c), Some(json!({"name": "ro", "role": "viewer"}))).await;
    let (s, _) = bearer(&t, "POST", "/api/repos", vt["token"].as_str().unwrap(), Some(json!({"provider": "local", "path": "/nope"}))).await;
    assert_eq!(s, 403);

    // garbage and unknown tokens are rejected
    assert_eq!(bearer(&t, "GET", "/api/auth/me", "nope", None).await.0, 401);
    assert_eq!(bearer(&t, "GET", "/api/auth/me", &format!("mantis_{}", "0".repeat(64)), None).await.0, 401);

    // revoke → 401; revoking twice → 404
    let id = tok["id"].as_str().unwrap();
    let (s, _, _) = t.req("DELETE", &format!("/api/org/api-tokens/{id}"), Some(&c), None).await;
    assert_eq!(s, 204);
    assert_eq!(bearer(&t, "GET", "/api/auth/me", &token, None).await.0, 401);
    let (s, _, _) = t.req("DELETE", &format!("/api/org/api-tokens/{id}"), Some(&c), None).await;
    assert_eq!(s, 404);
}
