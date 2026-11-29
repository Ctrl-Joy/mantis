//! Request-shape tests for the GitHub client against a local mock HTTP server.
//! No real GitHub calls are made.

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, Uri},
    response::IntoResponse,
    Router,
};
use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
use mantis_integrations::{
    github::AppClaims, CheckRun, GitHubApp, GitHubConfig, GitHubOAuth, InlineComment, ReactionTarget, RepoRef, ReviewPost, ScmProvider,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

/// Throwaway RSA keypair generated at test runtime with `openssl` (never committed).
fn keys() -> &'static (String, String) {
    static K: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();
    K.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("mantis-gh-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (k, p) = (dir.join("k.pem"), dir.join("p.pem"));
        let ok = std::process::Command::new("openssl")
            .args(["genrsa", "-traditional", "-out"])
            .arg(&k)
            .arg("2048")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
            || std::process::Command::new("openssl").args(["genrsa", "-out"]).arg(&k).arg("2048").status().unwrap().success();
        assert!(ok, "openssl genrsa failed");
        assert!(std::process::Command::new("openssl")
            .args(["rsa", "-pubout", "-in"])
            .arg(&k)
            .arg("-out")
            .arg(&p)
            .output()
            .unwrap()
            .status
            .success());
        let r = (std::fs::read_to_string(&k).unwrap(), std::fs::read_to_string(&p).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
        r
    })
}

#[derive(Debug, Clone)]
struct Req {
    method: String,
    path: String,
    auth: String,
    accept: String,
    body: Value,
}

#[derive(Clone, Default)]
struct Mock {
    reqs: Arc<Mutex<Vec<Req>>>,
    token_expiry: Arc<Mutex<String>>,
    reject_inline: bool,
}

async fn handler(State(m): State<Mock>, method: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> impl IntoResponse {
    let path = uri.path_and_query().map(|p| p.to_string()).unwrap_or_default();
    let body_json: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let h = |k: &str| headers.get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    m.reqs.lock().unwrap().push(Req {
        method: method.to_string(),
        path: path.clone(),
        auth: h("authorization"),
        accept: h("accept"),
        body: body_json.clone(),
    });
    let p = uri.path();
    let ok = |v: Value| (axum::http::StatusCode::OK, axum::Json(v)).into_response();
    match (method.as_str(), p) {
        // Collaborator permissions: write is allowed; read and triage (MEMBER/COLLABORATOR
        // by author_association) are not.
        ("GET", "/repos/acme/app/collaborators/writer/permission") => ok(json!({"permission": "write", "role_name": "write"})),
        ("GET", "/repos/acme/app/collaborators/maint/permission") => ok(json!({"permission": "write", "role_name": "maintain"})),
        ("GET", "/repos/acme/app/collaborators/reader/permission") => ok(json!({"permission": "read", "role_name": "read"})),
        ("GET", "/repos/acme/app/collaborators/triager/permission") => ok(json!({"permission": "read", "role_name": "triage"})),
        ("GET", "/repos/acme/app/collaborators/oldadmin/permission") => ok(json!({"permission": "admin"})),
        ("GET", "/repos/acme/app/collaborators/nobody/permission") => {
            (axum::http::StatusCode::NOT_FOUND, axum::Json(json!({"message": "Not Found"}))).into_response()
        }
        ("GET", "/repos/acme/app/collaborators/hidden/permission") => {
            (axum::http::StatusCode::FORBIDDEN, axum::Json(json!({"message": "Resource not accessible by integration"}))).into_response()
        }
        // Autofix: PR heads (same repository / fork) and the Git Data API.
        ("GET", "/repos/acme/app/pulls/12") => ok(json!({
            "head": {"ref": "feat/x", "sha": "p0", "repo": {"full_name": "acme/app", "default_branch": "main"}},
            "base": {"ref": "main", "sha": "m0", "repo": {"full_name": "acme/app", "default_branch": "main"}}
        })),
        ("GET", "/repos/acme/app/pulls/13") => ok(json!({
            "head": {"ref": "patch-1", "sha": "f0", "repo": {"full_name": "someone/app", "default_branch": "main"}},
            "base": {"ref": "main", "sha": "m0", "repo": {"full_name": "acme/app", "default_branch": "main"}}
        })),
        ("GET", "/repos/acme/app/git/commits/p0" | "/repos/acme/locked/git/commits/p0") => ok(json!({"sha": "p0", "tree": {"sha": "t0"}})),
        ("POST", "/repos/acme/app/git/blobs") => ok(json!({"sha": format!("b-{}", body_json["content"].as_str().unwrap_or("").len())})),
        ("POST", "/repos/acme/app/git/trees") => ok(json!({"sha": "t1"})),
        ("POST", "/repos/acme/app/git/commits") => ok(json!({"sha": "c1"})),
        ("PATCH", "/repos/acme/app/git/refs/heads/feat/x") => ok(json!({"ref": "refs/heads/feat/x", "object": {"sha": "c1"}})),
        ("POST", "/repos/acme/locked/git/blobs") => {
            (axum::http::StatusCode::FORBIDDEN, axum::Json(json!({"message": "Resource not accessible by integration"}))).into_response()
        }
        ("POST", "/app/installations/42/access_tokens") => ok(json!({"token": "ghs_test", "expires_at": *m.token_expiry.lock().unwrap()})),
        ("GET", "/app/installations/42") => ok(json!({"id": 42, "account": {"login": "acme", "type": "Organization"}})),
        ("GET", "/repos/acme/app/pulls/7") if h("accept") == "application/vnd.github.v3.diff" => "diff --git a/x b/x\n".into_response(),
        ("GET", "/repos/acme/app/pulls/7") => ok(json!({
            "number": 7, "title": "Fix", "body": null, "user": {"login": "dev"}, "state": "closed",
            "draft": false, "merged": true, "base": {"ref": "main", "sha": "b0"}, "head": {"ref": "fix", "sha": "h0"},
            "html_url": "https://github.com/acme/app/pull/7", "labels": [{"name": "bug"}],
            "additions": 3, "deletions": 1, "changed_files": 1,
            "created_at": "2026-11-01T00:00:00Z", "merged_at": "2026-11-02T00:00:00Z", "closed_at": "2026-11-02T00:00:00Z"
        })),
        ("GET", "/repos/acme/app/pulls/7/files") => {
            let page: u32 =
                uri.query().unwrap_or("").split('&').find_map(|kv| kv.strip_prefix("page=")).and_then(|v| v.parse().ok()).unwrap_or(1);
            let n = if page == 1 { 100 } else { 3 };
            ok(Value::Array((0..n).map(|i| json!({"filename": format!("f{page}_{i}.rs"), "status": "modified", "additions": 1, "deletions": 0, "patch": "@@"})).collect()))
        }
        ("POST", "/repos/acme/app/pulls/7/reviews") => {
            if m.reject_inline && body_json.get("comments").is_some() {
                (axum::http::StatusCode::UNPROCESSABLE_ENTITY, axum::Json(json!({"message": "Line could not be resolved"}))).into_response()
            } else {
                ok(json!({"id": 555}))
            }
        }
        ("GET", "/repos/acme/app/pulls/7/reviews/555/comments") => ok(json!([
            {"id": 9001, "body": "<!-- mantis:finding:fpA -->\n**P1**"},
            {"id": 9002, "body": "unrelated"}
        ])),
        ("GET", "/repos/acme/app/issues/7/comments") => ok(json!([
            {"id": 1, "body": "hello"}, {"id": 2, "body": "<!-- mantis:summary -->\n## MANTIS review"}
        ])),
        ("POST", "/repos/acme/app/issues/7/comments") => ok(json!({"id": 77})),
        ("PATCH", "/repos/acme/app/issues/comments/2") => ok(json!({"id": 2})),
        ("PATCH", "/repos/acme/app/issues/comments/404") => {
            (axum::http::StatusCode::NOT_FOUND, axum::Json(json!({"message": "Not Found"}))).into_response()
        }
        ("POST", "/repos/acme/app/check-runs") => ok(json!({"id": 31})),
        ("PATCH", "/repos/acme/app/check-runs/31") => ok(json!({"id": 31})),
        ("POST", "/repos/acme/app/issues/7/reactions") => ok(json!({"id": 1, "content": "eyes"})),
        ("GET", "/repos/acme/app/pulls/comments/9001/reactions") => ok(json!([
            {"user": {"login": "alice"}, "content": "+1"}, {"user": {"login": "bob"}, "content": "-1"}
        ])),
        ("GET", "/installation/repositories") => ok(json!({"total_count": 1, "repositories": [
            {"id": 100, "name": "app", "owner": {"login": "acme"}, "private": true, "default_branch": "trunk", "clone_url": "https://github.com/acme/app.git"}
        ]})),
        ("POST", "/login/oauth/access_token") => {
            if body_json["code"] == "good" {
                ok(json!({"access_token": "gho_user", "token_type": "bearer"}))
            } else {
                ok(json!({"error": "bad_verification_code", "error_description": "The code passed is incorrect or expired."}))
            }
        }
        ("GET", "/user") => ok(json!({"id": 5, "login": "alice", "name": "Alice", "email": null, "avatar_url": "https://x/a.png"})),
        ("POST", "/graphql") => {
            let q = body_json["query"].as_str().unwrap_or("");
            if q.contains("resolveReviewThread") {
                if body_json["variables"]["id"] == "T_bad" {
                    return ok(json!({"errors": [{"message": "Resource not accessible by integration"}]}));
                }
                ok(json!({"data": {"resolveReviewThread": {"thread": {"id": body_json["variables"]["id"], "isResolved": true}}}}))
            } else if body_json["variables"]["after"].is_null() {
                ok(json!({"data": {"repository": {"pullRequest": {"reviewThreads": {
                "pageInfo": {"hasNextPage": true, "endCursor": "c1"},
                "nodes": [
                    {"id": "T_open_ours", "isResolved": false, "comments": {"nodes": [{"databaseId": 111}]}},
                    {"id": "T_already", "isResolved": true, "comments": {"nodes": [{"databaseId": 222}]}},
                    {"id": "T_human", "isResolved": false, "comments": {"nodes": [{"databaseId": 999}]}}
                ]}}}}}))
            } else {
                ok(json!({"data": {"repository": {"pullRequest": {"reviewThreads": {
                    "pageInfo": {"hasNextPage": false, "endCursor": null},
                    "nodes": [{"id": "T_page2", "isResolved": false, "comments": {"nodes": [{"databaseId": 333}]}}]}}}}}))
            }
        }
        _ => (axum::http::StatusCode::NOT_FOUND, axum::Json(json!({"message": format!("no mock for {method} {p}")}))).into_response(),
    }
}

async fn start(mock: Mock) -> String {
    let app = Router::new().fallback(handler).with_state(mock);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn cfg(base: &str) -> GitHubConfig {
    GitHubConfig {
        api_base: base.into(),
        web_base: base.into(),
        app_id: Some("12345".into()),
        private_key_pem: Some(keys().0.clone()),
        client_id: Some("cid".into()),
        client_secret: Some("csecret".into()),
        timeout_secs: 10,
        retry: mantis_integrations::RetryPolicy { write_spacing: std::time::Duration::ZERO, ..Default::default() },
    }
}

fn far_future() -> String {
    (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339()
}

#[test]
fn app_jwt_is_rs256_with_expected_claims() {
    let app = GitHubApp::new(cfg("http://unused")).unwrap();
    let jwt = app.app_jwt().unwrap();
    let mut v = Validation::new(Algorithm::RS256);
    v.set_required_spec_claims(&["exp", "iat", "iss"]);
    v.set_issuer(&["12345"]);
    let data = decode::<AppClaims>(&jwt, &DecodingKey::from_rsa_pem(keys().1.as_bytes()).unwrap(), &v).unwrap();
    let now = chrono::Utc::now().timestamp();
    assert!((now - 61..=now - 59).contains(&data.claims.iat));
    assert!((now + 539..=now + 541).contains(&data.claims.exp));
    assert_eq!(data.header.alg, Algorithm::RS256);
    assert!(GitHubApp::new(GitHubConfig { private_key_pem: Some("nope".into()), ..cfg("x") }).is_err());
    assert!(GitHubApp::new(GitHubConfig { app_id: None, ..cfg("x") }).is_err());
}

#[tokio::test]
async fn installation_token_is_cached_until_expiry_minus_5m() {
    let mock = Mock::default();
    *mock.token_expiry.lock().unwrap() = far_future();
    let base = start(mock.clone()).await;
    let app = Arc::new(GitHubApp::new(cfg(&base)).unwrap());
    assert_eq!(app.installation_token(42).await.unwrap(), "ghs_test");
    assert_eq!(app.installation_token(42).await.unwrap(), "ghs_test");
    let token_calls = |m: &Mock| m.reqs.lock().unwrap().iter().filter(|r| r.path.ends_with("access_tokens")).count();
    assert_eq!(token_calls(&mock), 1, "second call served from cache");
    let req = mock.reqs.lock().unwrap()[0].clone();
    assert!(req.auth.starts_with("Bearer ey"), "app JWT used for token exchange");

    // A token expiring within 5 minutes is refreshed.
    *mock.token_expiry.lock().unwrap() = (chrono::Utc::now() + chrono::Duration::minutes(4)).to_rfc3339();
    app.invalidate(42).await;
    app.installation_token(42).await.unwrap();
    app.installation_token(42).await.unwrap();
    assert_eq!(token_calls(&mock), 3);

    let info = app.get_installation(42).await.unwrap();
    assert_eq!(info.account_login, "acme");
}

#[tokio::test]
async fn provider_request_shapes() {
    let mock = Mock::default();
    *mock.token_expiry.lock().unwrap() = far_future();
    let base = start(mock.clone()).await;
    let app = Arc::new(GitHubApp::new(cfg(&base)).unwrap());
    let gh = app.provider(42);
    let repo = RepoRef::new("acme", "app");

    let pr = gh.get_pull_request(&repo, 7).await.unwrap();
    assert_eq!((pr.state.as_str(), pr.merged, pr.head_sha.as_str()), ("merged", true, "h0"));
    assert_eq!(pr.labels, vec!["bug"]);

    let files = gh.list_pr_files(&repo, 7).await.unwrap();
    assert_eq!(files.len(), 103, "paginates until a short page");

    assert!(gh.get_pr_diff(&repo, 7).await.unwrap().starts_with("diff --git"));

    let posted = gh
        .post_review(
            &repo,
            7,
            &ReviewPost {
                commit_sha: "h0".into(),
                body: "summary".into(),
                comments: vec![
                    InlineComment {
                        path: "src/a.rs".into(),
                        line: 12,
                        start_line: Some(10),
                        body: "<!-- mantis:finding:fpA -->\nx".into(),
                        fingerprint: Some("fpA".into()),
                    },
                    InlineComment { path: "src/b.rs".into(), line: 3, start_line: None, body: "y".into(), fingerprint: None },
                ],
            },
        )
        .await
        .unwrap();
    assert_eq!(posted.review_id, "555");
    assert_eq!(posted.comment_ids, vec![("fpA".to_string(), "9001".to_string())]);

    let reqs = mock.reqs.lock().unwrap().clone();
    let review_req = reqs.iter().find(|r| r.method == "POST" && r.path.ends_with("/pulls/7/reviews")).unwrap();
    assert_eq!(review_req.auth, "Bearer ghs_test");
    assert_eq!(review_req.accept, "application/vnd.github+json");
    assert_eq!(review_req.body["event"], "COMMENT");
    assert_eq!(review_req.body["commit_id"], "h0");
    assert_eq!(
        review_req.body["comments"][0],
        json!({"path": "src/a.rs", "line": 12, "side": "RIGHT", "start_line": 10, "start_side": "RIGHT", "body": "<!-- mantis:finding:fpA -->\nx"})
    );
    assert!(review_req.body["comments"][1].get("start_line").is_none());

    // Summary comment: found by marker and updated in place; recreated if deleted.
    let id = gh.find_issue_comment(&repo, 7, "<!-- mantis:summary -->").await.unwrap();
    assert_eq!(id.as_deref(), Some("2"));
    assert_eq!(gh.upsert_issue_comment(&repo, 7, Some("2"), "new body").await.unwrap(), "2");
    assert_eq!(gh.upsert_issue_comment(&repo, 7, Some("404"), "new body").await.unwrap(), "77");
    assert_eq!(gh.upsert_issue_comment(&repo, 7, None, "b").await.unwrap(), "77");

    let mut check = CheckRun {
        id: None,
        name: "MANTIS".into(),
        head_sha: "h0".into(),
        status: "in_progress".into(),
        conclusion: None,
        title: "Reviewing".into(),
        summary: "…".into(),
        details_url: None,
    };
    assert_eq!(gh.upsert_check_run(&repo, &check).await.unwrap(), "31");
    check.id = Some("31".into());
    check.status = "completed".into();
    check.conclusion = Some("neutral".into());
    gh.upsert_check_run(&repo, &check).await.unwrap();
    let reqs = mock.reqs.lock().unwrap().clone();
    let create = reqs.iter().find(|r| r.method == "POST" && r.path.ends_with("/check-runs")).unwrap();
    assert_eq!(create.body["head_sha"], "h0");
    assert!(create.body.get("conclusion").is_none());
    let update = reqs.iter().find(|r| r.method == "PATCH" && r.path.ends_with("/check-runs/31")).unwrap();
    assert_eq!(update.body["conclusion"], "neutral");
    assert!(update.body.get("head_sha").is_none());

    gh.add_reaction(&repo, &ReactionTarget::Issue(7), "eyes").await.unwrap();
    let reactions = gh.list_reactions(&repo, &ReactionTarget::ReviewComment("9001".into())).await.unwrap();
    assert_eq!(reactions.len(), 2);
    assert_eq!(reactions[0].content, "+1");

    let repos = gh.list_installation_repos().await.unwrap();
    assert_eq!((repos[0].owner.as_str(), repos[0].default_branch.as_str()), ("acme", "trunk"));
}

#[tokio::test]
async fn invalid_anchors_fall_back_to_body_only_review() {
    let mock = Mock { reject_inline: true, ..Default::default() };
    *mock.token_expiry.lock().unwrap() = far_future();
    let base = start(mock.clone()).await;
    let gh = Arc::new(GitHubApp::new(cfg(&base)).unwrap()).provider(42);
    let posted = gh
        .post_review(
            &RepoRef::new("acme", "app"),
            7,
            &ReviewPost {
                commit_sha: "h0".into(),
                body: "summary".into(),
                comments: vec![InlineComment { path: "a".into(), line: 1, start_line: None, body: "c".into(), fingerprint: None }],
            },
        )
        .await
        .unwrap();
    assert_eq!(posted.review_id, "555");
    let reqs = mock.reqs.lock().unwrap().clone();
    let last = reqs.iter().rev().find(|r| r.path.ends_with("/reviews")).unwrap();
    assert!(last.body.get("comments").is_none());
    assert!(last.body["body"].as_str().unwrap().contains("could not be anchored"));
}

#[tokio::test]
async fn oauth_code_exchange() {
    let mock = Mock::default();
    let base = start(mock.clone()).await;
    let oauth = GitHubOAuth::new(cfg(&base)).unwrap();
    let url = oauth.authorize_url("st@te", "http://localhost:8080/api/auth/github/callback");
    assert!(url.starts_with(&format!("{base}/login/oauth/authorize?client_id=cid")));
    assert!(url.contains("state=st%40te"));
    assert!(url.contains("prompt=select_account"), "the account picker lets people switch GitHub accounts: {url}");
    assert!(url.contains("redirect_uri=http%3A%2F%2Flocalhost%3A8080%2Fapi%2Fauth%2Fgithub%2Fcallback"));
    let token = oauth.exchange_code("good", "http://cb").await.unwrap();
    assert_eq!(token, "gho_user");
    let req = mock.reqs.lock().unwrap().iter().find(|r| r.path == "/login/oauth/access_token").cloned().unwrap();
    assert_eq!(req.accept, "application/json");
    assert_eq!(req.body["client_secret"], "csecret");
    let err = oauth.exchange_code("bad", "http://cb").await.unwrap_err();
    assert!(err.to_string().contains("incorrect or expired"));
    let user = oauth.fetch_user(&token).await.unwrap();
    assert_eq!((user.id, user.login.as_str()), (5, "alice"));
    assert!(GitHubOAuth::new(GitHubConfig { client_secret: None, ..cfg(&base) }).is_err());
}

#[tokio::test]
async fn graphql_resolves_only_our_unresolved_threads_across_pages() {
    let mock = Mock::default();
    let base = start(mock.clone()).await;
    let gh = mantis_integrations::GitHubProvider::with_token(base.clone(), "ghs_tok").unwrap();
    assert_eq!(gh.graphql_url(), format!("{base}/graphql"));
    let ghes = mantis_integrations::GitHubProvider::with_token("https://ghe.acme.io/api/v3", "t").unwrap();
    assert_eq!(ghes.graphql_url(), "https://ghe.acme.io/api/graphql");

    let repo = RepoRef::new("acme", "app");
    let threads = gh.review_threads(&repo, 7).await.unwrap();
    assert_eq!(threads.len(), 4, "both pages: {threads:?}");

    let n = gh.resolve_comment_threads(&repo, 7, &["111".into(), "222".into(), "333".into()]).await.unwrap();
    assert_eq!(n, 2, "already-resolved and human threads are left alone");
    let reqs = mock.reqs.lock().unwrap().clone();
    let resolved: Vec<String> = reqs
        .iter()
        .filter(|r| r.body["query"].as_str().is_some_and(|q| q.contains("resolveReviewThread")))
        .map(|r| r.body["variables"]["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(resolved, vec!["T_open_ours", "T_page2"]);
    let first = reqs.iter().find(|r| r.path == "/graphql").unwrap();
    assert_eq!(first.method, "POST");
    assert_eq!(first.auth, "Bearer ghs_tok");
    assert_eq!(first.body["variables"]["number"], 7);
    assert_eq!(gh.resolve_comment_threads(&repo, 7, &[]).await.unwrap(), 0, "no ids → no API calls");

    // GraphQL errors (HTTP 200 + `errors`) surface as integration errors.
    let err = gh.resolve_review_thread("T_bad").await.unwrap_err();
    assert!(err.to_string().contains("Resource not accessible"), "{err}");
}

#[tokio::test]
async fn autofix_commits_through_the_git_data_api() {
    use mantis_integrations::github::FileWrite;
    let mock = Mock::default();
    let base = start(mock.clone()).await;
    let gh = mantis_integrations::GitHubProvider::with_token(base.clone(), "ghs_tok").unwrap();
    let repo = RepoRef::new("acme", "app");

    let head = gh.pull_head(&repo, 12).await.unwrap();
    assert_eq!((head.head_repo.as_str(), head.head_ref.as_str(), head.head_sha.as_str()), ("acme/app", "feat/x", "p0"));
    assert_eq!((head.base_repo.as_str(), head.default_branch.as_str()), ("acme/app", "main"));
    assert_eq!(gh.pull_head(&repo, 13).await.unwrap().head_repo, "someone/app", "a fork's branch lives in the fork");

    let files = vec![FileWrite { path: "src/a.rs".into(), mode: "100644".into(), content: b"fn a() {}\n".to_vec() }];
    let sha = gh.commit_files(&repo, "feat/x", "p0", &files, "mantis: fix Off by one").await.unwrap();
    assert_eq!(sha, "c1");
    let reqs = mock.reqs.lock().unwrap().clone();
    let find = |m: &str, path: &str| reqs.iter().find(|r| r.method == m && r.path == path).cloned().unwrap_or_else(|| panic!("{m} {path}"));
    assert_eq!(find("POST", "/repos/acme/app/git/blobs").body, json!({"content": "Zm4gYSgpIHt9Cg==", "encoding": "base64"}));
    assert_eq!(
        find("POST", "/repos/acme/app/git/trees").body,
        json!({"base_tree": "t0", "tree": [{"path": "src/a.rs", "mode": "100644", "type": "blob", "sha": "b-16"}]})
    );
    assert_eq!(
        find("POST", "/repos/acme/app/git/commits").body,
        json!({"message": "mantis: fix Off by one", "tree": "t1", "parents": ["p0"]})
    );
    assert_eq!(find("PATCH", "/repos/acme/app/git/refs/heads/feat/x").body, json!({"sha": "c1", "force": false}), "never a force push");

    // Without the Contents: write permission GitHub refuses the first write; nothing else is attempted.
    let locked = RepoRef::new("acme", "locked");
    let err = gh.commit_files(&locked, "feat/x", "p0", &files, "m").await.unwrap_err();
    assert!(matches!(err, mantis_core::MantisError::Forbidden(_) | mantis_core::MantisError::NotFound(_)), "{err:?}");
    let reqs = mock.reqs.lock().unwrap().clone();
    assert!(!reqs.iter().any(|r| r.path.starts_with("/repos/acme/locked/git/trees")), "stops at the refused write");
}

#[tokio::test]
async fn only_write_maintain_and_admin_can_change_things() {
    let mock = Mock::default();
    let base = start(mock.clone()).await;
    let gh = mantis_integrations::GitHubProvider::with_token(base.clone(), "ghs_tok").unwrap();
    let repo = RepoRef::new("acme", "app");
    for (login, want) in [
        ("writer", Some(true)),
        ("maint", Some(true)),
        ("oldadmin", Some(true)),
        ("reader", Some(false)),
        ("triager", Some(false)),
        ("nobody", Some(false)),
        ("hidden", None),
        ("", None),
        ("../etc", None),
    ] {
        assert_eq!(gh.user_can_write(&repo, login).await.unwrap(), want, "{login}");
    }
}
