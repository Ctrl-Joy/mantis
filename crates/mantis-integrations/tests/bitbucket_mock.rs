//! Request-shape tests for the Bitbucket Cloud client against a local mock
//! HTTP server, plus webhook signature verification and parsing of
//! documented sample payloads. No real Bitbucket calls are made.

#![recursion_limit = "256"]

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    Router,
};
use mantis_integrations::bitbucket::webhook::{self, BitbucketEvent};
use mantis_integrations::{
    webhook::{parse_command, sign, MantisCommand},
    BitbucketProvider, CheckRun, InlineComment, ReactionTarget, RepoRef, RetryPolicy, ReviewPost, ScmProvider,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone)]
struct Req {
    method: String,
    path: String,
    query: String,
    authorization: String,
    body: Value,
}

#[derive(Clone, Default)]
struct Mock {
    reqs: Arc<Mutex<Vec<Req>>>,
    base: Arc<Mutex<String>>,
    /// Number of 503s to return for `GET .../diff` before succeeding.
    diff_failures: Arc<Mutex<u32>>,
}

const PR: &str = "/2.0/repositories/ws/app/pullrequests/7";

fn pull(id: u64) -> Value {
    json!({
        "type": "pullrequest", "id": id, "title": "Fix the parser", "description": "Closes #3",
        "state": "OPEN", "draft": false,
        "author": {"type": "user", "display_name": "Dev Eloper", "nickname": "dev", "uuid": "{1b2c}", "account_id": "557058:abc"},
        "source": {"branch": {"name": "fix"}, "commit": {"type": "commit", "hash": "a1b2c3d4e5f6"},
                   "repository": {"type": "repository", "full_name": "ws/app", "name": "app", "uuid": "{r1}"}},
        "destination": {"branch": {"name": "main"}, "commit": {"type": "commit", "hash": "0f9e8d7c6b5a"},
                        "repository": {"type": "repository", "full_name": "ws/app", "name": "app", "uuid": "{r1}"}},
        "links": {"html": {"href": "https://bitbucket.org/ws/app/pull-requests/7"}},
        "comment_count": 0, "task_count": 0, "close_source_branch": false,
        "created_on": "2026-11-01T10:00:00.123456+00:00", "updated_on": "2026-11-02T10:00:00.000000+00:00"
    })
}

const DIFF: &str = "diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1,2 @@\n-a\n+b\n+c\n\
diff --git a/src/b.rs b/src/b.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/b.rs\n@@ -0,0 +1 @@\n+x\n";

async fn handler(State(m): State<Mock>, method: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    let h = |k: &str| headers.get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let body_json: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    m.reqs.lock().unwrap().push(Req {
        method: method.to_string(),
        path: uri.path().to_string(),
        query: uri.query().unwrap_or("").to_string(),
        authorization: h("authorization"),
        body: body_json.clone(),
    });
    if h("authorization") != "Bearer bb-token" {
        return (StatusCode::UNAUTHORIZED, axum::Json(json!({"type": "error", "error": {"message": "Unauthorized"}}))).into_response();
    }
    let base = m.base.lock().unwrap().clone();
    let ok = |v: Value| (StatusCode::OK, axum::Json(v)).into_response();
    let created = |v: Value| (StatusCode::CREATED, axum::Json(v)).into_response();
    let page = uri.query().unwrap_or("").split('&').find_map(|kv| kv.strip_prefix("page=")).and_then(|v| v.parse::<u32>().ok());
    let p = uri.path().strip_prefix(PR).map(str::to_string);
    match (method.as_str(), p.as_deref(), uri.path()) {
        ("GET", Some(""), _) => ok(pull(7)),
        ("GET", Some("/diffstat"), _) => match page {
            None => ok(json!({"pagelen": 1, "page": 1, "size": 2,
                "values": [{"type": "diffstat", "status": "modified", "lines_added": 2, "lines_removed": 1,
                            "old": {"path": "src/a.rs", "type": "commit_file"}, "new": {"path": "src/a.rs", "type": "commit_file"}}],
                "next": format!("{base}{PR}/diffstat?pagelen=1&page=2")})),
            Some(_) => ok(json!({"pagelen": 1, "page": 2, "size": 2,
                "values": [{"type": "diffstat", "status": "added", "lines_added": 1, "lines_removed": 0,
                            "old": null, "new": {"path": "src/b.rs", "type": "commit_file"}}]})),
        },
        ("GET", Some("/diff"), _) => {
            let mut left = m.diff_failures.lock().unwrap();
            if *left > 0 {
                *left -= 1;
                return (StatusCode::SERVICE_UNAVAILABLE, "try later").into_response();
            }
            DIFF.into_response()
        }
        ("POST", Some("/comments"), _) => {
            if body_json["inline"]["path"] == "stale.rs" {
                (StatusCode::BAD_REQUEST, axum::Json(json!({"type": "error", "error": {"message": "Invalid inline anchor"}})))
                    .into_response()
            } else if body_json.get("inline").is_some() {
                created(json!({"id": 9001, "content": body_json["content"], "inline": body_json["inline"]}))
            } else {
                created(json!({"id": 8001, "content": body_json["content"]}))
            }
        }
        ("GET", Some("/comments"), _) => match page {
            None => ok(json!({"pagelen": 2, "values": [
                    {"id": 1, "content": {"raw": "LGTM"}, "deleted": false},
                    // Pasted by a user: must not stand in for MANTIS's review note.
                    {"id": 5, "content": {"raw": "<!-- mantis:review-note:a1b2c3d4e5f6 -->\n<!-- mantis:finding:fpA -->"},
                     "deleted": false, "user": {"uuid": "{someone}"}},
                    {"id": 2, "content": {"raw": "<!-- mantis:summary --> old"}, "deleted": true}],
                "next": format!("{base}{PR}/comments?page=2")})),
            Some(_) => ok(json!({"pagelen": 2, "values": [
                {"id": 3, "content": {"raw": "<!-- mantis:summary -->"}, "inline": {"path": "x", "to": 1}, "deleted": false},
                {"id": 4, "content": {"raw": "<!-- mantis:summary -->\n## MANTIS review"}, "deleted": false}]})),
        },
        ("PUT", Some("/comments/4"), _) => ok(json!({"id": 4, "content": body_json["content"]})),
        ("PUT", Some("/comments/404"), _) => {
            (StatusCode::NOT_FOUND, axum::Json(json!({"type": "error", "error": {"message": "No such comment"}}))).into_response()
        }
        ("POST", Some("/comments/9001/resolve"), _) => ok(json!({"type": "comment_resolution"})),
        ("POST", Some("/comments/9002/resolve"), _) => {
            (StatusCode::CONFLICT, axum::Json(json!({"type": "error", "error": {"message": "already resolved"}}))).into_response()
        }
        ("POST", _, "/2.0/repositories/ws/app/commit/a1b2c3d4e5f6/statuses/build") => {
            created(json!({"type": "commitstatus", "key": body_json["key"], "state": body_json["state"]}))
        }
        ("GET", _, "/2.0/user") => ok(json!({"uuid": "{mantis-bot}", "display_name": "MANTIS"})),
        ("GET", _, "/2.0/repositories/ws/app") => ok(json!({
            "type": "repository", "uuid": "{r1}", "full_name": "ws/app", "name": "app", "slug": "app", "is_private": true,
            "mainbranch": {"type": "branch", "name": "trunk"},
            "links": {"clone": [{"name": "https", "href": "https://x-token-auth@bitbucket.org/ws/app.git"},
                                {"name": "ssh", "href": "git@bitbucket.org:ws/app.git"}]}
        })),
        ("GET", _, "/2.0/repositories") => ok(json!({"values": [{"uuid": "{r1}", "full_name": "ws/app", "is_private": false}],
            "next": "https://evil.example/2.0/repositories?page=2"})),
        _ => (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"type": "error", "error": {"message": format!("no mock for {method} {}", uri.path())}})),
        )
            .into_response(),
    }
}

async fn start(mock: Mock) -> String {
    let app = Router::new().fallback(handler).with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let base = format!("http://{addr}");
    *mock.base.lock().unwrap() = base.clone();
    base
}

fn fast() -> RetryPolicy {
    RetryPolicy {
        max_retries: 3,
        max_wait: Duration::from_secs(5),
        base_backoff: Duration::from_millis(5),
        write_spacing: Duration::ZERO,
        secondary_default: Duration::from_millis(20),
    }
}

fn client(base: &str) -> BitbucketProvider {
    BitbucketProvider::new(format!("{base}/2.0"), "bb-token").unwrap().with_retry_policy(fast())
}

#[tokio::test]
async fn pull_request_reads_diffstat_pagination_and_retries() {
    let mock = Mock::default();
    *mock.diff_failures.lock().unwrap() = 1;
    let base = start(mock.clone()).await;
    let bb = client(&base);
    let repo = RepoRef::new("ws", "app");

    let pr = bb.get_pull_request(&repo, 7).await.unwrap();
    assert_eq!((pr.number, pr.state.as_str(), pr.author.as_str()), (7, "open", "dev"));
    assert_eq!((pr.base_ref.as_str(), pr.base_sha.as_str(), pr.head_sha.as_str()), ("main", "0f9e8d7c6b5a", "a1b2c3d4e5f6"));
    assert_eq!(pr.url, "https://bitbucket.org/ws/app/pull-requests/7");
    assert!(pr.created_at.is_some() && pr.closed_at.is_none());

    let files = bb.list_pr_files(&repo, 7).await.unwrap();
    assert_eq!(files.len(), 2, "follows `next` links");
    assert_eq!((files[0].path.as_str(), files[0].additions, files[0].deletions), ("src/a.rs", 2, 1));
    assert!(files[0].patch.as_deref().unwrap().contains("+c\n") && !files[0].patch.as_deref().unwrap().contains("src/b.rs"));
    assert_eq!((files[1].status.as_str(), files[1].patch.as_deref().map(|p| p.contains("+x"))), ("added", Some(true)));

    let diff = bb.get_pr_diff(&repo, 7).await.unwrap();
    assert!(diff.starts_with("diff --git"));

    let r = bb.get_repository(&repo).await.unwrap();
    assert_eq!((r.default_branch.as_str(), r.clone_url.as_str()), ("trunk", "https://bitbucket.org/ws/app.git"), "userinfo stripped");

    // Pagination never follows a `next` link to another host (the token would leak).
    let repos = bb.list_installation_repos().await.unwrap();
    assert_eq!(repos.len(), 1);

    let reqs = mock.reqs.lock().unwrap().clone();
    assert!(reqs.iter().all(|r| r.authorization == "Bearer bb-token"), "Bearer auth on every request");
    let stat = reqs.iter().filter(|r| r.path.ends_with("/diffstat")).collect::<Vec<_>>();
    assert_eq!(stat.len(), 2);
    assert!(stat[0].query.contains("pagelen=50") && stat[1].query.contains("page=2"));
    assert_eq!(reqs.iter().filter(|r| r.path.ends_with("/diff")).count(), 3, "503 on an idempotent GET is retried");
}

#[tokio::test]
async fn review_comments_summary_upsert_status_and_threads() {
    let mock = Mock::default();
    let base = start(mock.clone()).await;
    let bb = client(&base);
    let repo = RepoRef::new("ws", "app");

    let posted = bb
        .post_review(
            &repo,
            7,
            &ReviewPost {
                commit_sha: "a1b2c3d4e5f6".into(),
                body: "MANTIS found 2 issue(s)".into(),
                comments: vec![
                    InlineComment {
                        path: "src/a.rs".into(),
                        line: 2,
                        start_line: None,
                        body: "<!-- mantis:finding:fpA -->\nx".into(),
                        fingerprint: Some("fpA".into()),
                    },
                    InlineComment { path: "stale.rs".into(), line: 9, start_line: None, body: "y".into(), fingerprint: Some("fpB".into()) },
                ],
            },
        )
        .await
        .unwrap();
    assert_eq!(posted.review_id, "8001");
    assert_eq!(posted.comment_ids, vec![("fpA".to_string(), "9001".to_string())]);

    assert_eq!(bb.find_issue_comment(&repo, 7, "<!-- mantis:summary -->").await.unwrap().as_deref(), Some("4"), "skips deleted and inline");
    assert_eq!(bb.upsert_issue_comment(&repo, 7, Some("4"), "new").await.unwrap(), "4");
    assert_eq!(bb.upsert_issue_comment(&repo, 7, Some("404"), "new").await.unwrap(), "8001", "deleted comment is recreated");

    let check = CheckRun {
        id: None,
        name: "MANTIS review".into(),
        head_sha: "a1b2c3d4e5f6".into(),
        status: "completed".into(),
        conclusion: Some("success".into()),
        title: "Merge confidence 5/5 · 0 finding(s)".into(),
        summary: "…".into(),
        details_url: Some("https://mantis.example/reviews/1".into()),
    };
    assert_eq!(bb.upsert_check_run(&repo, &check).await.unwrap(), "MANTIS-REVIEW");
    bb.upsert_check_run(&repo, &CheckRun { conclusion: Some("failure".into()), details_url: None, ..check.clone() }).await.unwrap();

    // No reactions on Bitbucket.
    assert!(bb.list_reactions(&repo, &ReactionTarget::ReviewComment("9001".into())).await.unwrap().is_empty());
    bb.add_reaction(&repo, &ReactionTarget::IssueComment("1".into()), "eyes").await.unwrap();

    assert_eq!(bb.resolve_comment_threads(&repo, 7, &["9001".into(), "9002".into(), "x".into()]).await.unwrap(), 1);

    let reqs = mock.reqs.lock().unwrap().clone();
    let comments: Vec<&Req> = reqs.iter().filter(|r| r.method == "POST" && r.path == format!("{PR}/comments")).collect();
    assert_eq!(
        comments[0].body,
        json!({"content": {"raw": "MANTIS found 2 issue(s)\n\n<!-- mantis:review-note:a1b2c3d4e5f6 -->"}}),
        "the review note carries a marker so a retried post finds it"
    );
    assert_eq!(comments[1].body, json!({"content": {"raw": "<!-- mantis:finding:fpA -->\nx"}, "inline": {"path": "src/a.rs", "to": 2}}));
    assert_eq!(comments[2].body["inline"], json!({"path": "stale.rs", "to": 9}));
    let fallback = comments[3].body["content"]["raw"].as_str().unwrap();
    assert!(fallback.contains("could not be anchored") && fallback.contains("`stale.rs:9`"), "{fallback}");
    assert!(fallback.starts_with("<!-- mantis:fallback-note -->"), "{fallback}");
    // Comment 5 has the note marker and fpA's marker, but a user wrote it: both were still posted.
    assert!(reqs.iter().any(|r| r.method == "GET" && r.path == "/2.0/user"), "the bot's own account is looked up");
    let put = reqs.iter().find(|r| r.method == "PUT" && r.path.ends_with("/comments/4")).unwrap();
    assert_eq!(put.body, json!({"content": {"raw": "new"}}));
    let statuses: Vec<&Req> = reqs.iter().filter(|r| r.path.ends_with("/statuses/build")).collect();
    assert_eq!(
        statuses[0].body,
        json!({"key": "MANTIS-REVIEW", "state": "SUCCESSFUL", "name": "MANTIS review",
               "description": "Merge confidence 5/5 · 0 finding(s)", "url": "https://mantis.example/reviews/1"})
    );
    assert_eq!(statuses[1].body["state"], "FAILED");
    assert_eq!(statuses[1].body["url"], "https://bitbucket.org/ws/app", "url is required: falls back to the repository");
    assert!(!reqs.iter().any(|r| r.path.contains("reaction")), "no reaction requests are made");
}

#[tokio::test]
async fn comments_for_an_older_head_are_not_anchored() {
    let mock = Mock::default();
    let base = start(mock.clone()).await;
    let bb = client(&base);
    let one = |fp: &str| InlineComment {
        path: "src/a.rs".into(),
        line: 2,
        start_line: None,
        body: format!("<!-- mantis:finding:{fp} -->\nx"),
        fingerprint: Some(fp.into()),
    };
    // The PR head is a1b2c3d4e5f6 (short hash); the review was of an older commit.
    let posted = bb
        .post_review(
            &RepoRef::new("ws", "app"),
            7,
            &ReviewPost { commit_sha: "0123456789ab0000".into(), body: String::new(), comments: vec![one("fpA")] },
        )
        .await
        .unwrap();
    assert!(posted.comment_ids.is_empty());
    let reqs = mock.reqs.lock().unwrap().clone();
    let comments: Vec<&Req> = reqs.iter().filter(|r| r.method == "POST" && r.path == format!("{PR}/comments")).collect();
    assert_eq!(comments.len(), 1, "one unanchored comment, no inline anchors on new code");
    assert!(comments[0].body.get("inline").is_none());
    assert!(comments[0].body["content"]["raw"].as_str().unwrap().contains("has new commits since"));

    // Full sha of the current (short) head: anchored as usual.
    let full = ReviewPost { commit_sha: "a1b2c3d4e5f6a7b8c9d0".into(), body: String::new(), comments: vec![one("fpB")] };
    let posted = bb.post_review(&RepoRef::new("ws", "app"), 7, &full).await.unwrap();
    assert_eq!(posted.comment_ids, vec![("fpB".to_string(), "9001".to_string())]);
}

#[tokio::test]
async fn plain_http_is_refused_off_loopback() {
    assert!(BitbucketProvider::new("http://bitbucket.example.com/2.0", "t").is_err());
    assert!(BitbucketProvider::new("http://127.0.0.1:9/2.0", "t").is_ok());
}

#[tokio::test]
async fn auth_errors_are_mapped() {
    let base = start(Mock::default()).await;
    let bad = BitbucketProvider::new(format!("{base}/2.0"), "nope").unwrap().with_retry_policy(fast());
    let e = bad.get_pull_request(&RepoRef::new("ws", "app"), 7).await.unwrap_err();
    assert!(matches!(e, mantis_core::MantisError::Unauthorized(ref m) if m.contains("Unauthorized")), "{e:?}");
}

// ───── webhooks ─────

/// `pullrequest:comment_created`, shaped like Bitbucket's documented event
/// payloads (support.atlassian.com: "Event payloads", Pull request → Comment created).
fn comment_event(text: &str) -> Value {
    json!({
        "actor": {"type": "user", "display_name": "Emma", "uuid": "{a5a5}", "nickname": "emma", "account_id": "557058:e"},
        "repository": {"type": "repository", "full_name": "team_name/repo_name", "name": "repo_name", "uuid": "{r9}",
                       "is_private": true, "scm": "git",
                       "links": {"html": {"href": "https://bitbucket.org/team_name/repo_name"}},
                       "owner": {"type": "team", "username": "team_name", "display_name": "Team Name"}},
        "pullrequest": pull_payload(),
        "comment": {"id": 17, "type": "pullrequest_comment",
                    "content": {"raw": text, "markup": "markdown", "html": format!("<p>{text}</p>")},
                    "user": {"type": "user", "display_name": "Emma", "nickname": "emma"},
                    "created_on": "2026-11-03T10:00:00.000000+00:00", "updated_on": "2026-11-03T10:00:00.000000+00:00",
                    "parent": {"id": 9001},
                    "links": {"html": {"href": "https://bitbucket.org/team_name/repo_name/pull-requests/1/_/diff#comment-17"}}}
    })
}

fn pull_payload() -> Value {
    json!({
        "id": 1, "title": "Title of pull request", "description": "Description of pull request", "type": "pullrequest",
        "state": "OPEN", "draft": false, "reason": "",
        "author": {"type": "user", "display_name": "Emma", "nickname": "emma"},
        "source": {"branch": {"name": "branch2"}, "commit": {"hash": "d3022fc0ca3d"},
                   "repository": {"full_name": "team_name/repo_name", "type": "repository"}},
        "destination": {"branch": {"name": "master"}, "commit": {"hash": "ce5965ddd289"},
                        "repository": {"full_name": "team_name/repo_name", "type": "repository"}},
        "merge_commit": null, "participants": [], "reviewers": [], "close_source_branch": true, "closed_by": null,
        "created_on": "2026-11-03T09:00:00.000000+00:00", "updated_on": "2026-11-03T09:30:00.000000+00:00",
        "links": {"html": {"href": "https://bitbucket.org/team_name/repo_name/pull-requests/1"}}
    })
}

#[test]
fn webhook_signature_verification() {
    let body = comment_event("@mantis review").to_string();
    let sig = sign(b"bb-hook-secret", body.as_bytes());
    assert!(sig.starts_with("sha256="));
    assert!(webhook::verify_signature(b"bb-hook-secret", body.as_bytes(), Some(&sig)));
    assert!(!webhook::verify_signature(b"bb-hook-secret", format!("{body} ").as_bytes(), Some(&sig)), "covers the exact body");
    assert!(!webhook::verify_signature(b"other", body.as_bytes(), Some(&sig)));
    assert!(!webhook::verify_signature(b"bb-hook-secret", body.as_bytes(), None));
    assert!(!webhook::verify_signature(b"bb-hook-secret", body.as_bytes(), Some("sha1=abc")));
}

#[test]
fn parses_pull_request_and_comment_events() {
    let pr_body = json!({
        "actor": {"type": "user", "display_name": "Emma", "nickname": "emma"},
        "repository": {"type": "repository", "full_name": "team_name/repo_name", "name": "repo_name", "uuid": "{r9}"},
        "pullrequest": pull_payload()
    })
    .to_string();
    for key in ["pullrequest:created", "pullrequest:updated", "pullrequest:fulfilled"] {
        let ev = BitbucketEvent::parse(key, pr_body.as_bytes()).unwrap();
        assert_eq!(ev.repo_full_name(), Some("team_name/repo_name"));
    }
    let BitbucketEvent::PullRequestCreated(e) = BitbucketEvent::parse("pullrequest:created", pr_body.as_bytes()).unwrap() else {
        panic!("expected created")
    };
    assert_eq!((e.pullrequest.id, e.pullrequest.state.as_str()), (1, "OPEN"));
    assert_eq!(e.pullrequest.source.commit.as_ref().unwrap().hash, "d3022fc0ca3d");
    assert_eq!(e.pullrequest.destination.branch.name, "master");

    let body = comment_event("hey @mantis review").to_string();
    let BitbucketEvent::CommentCreated(c) = BitbucketEvent::parse("pullrequest:comment_created", body.as_bytes()).unwrap() else {
        panic!("expected comment")
    };
    assert_eq!((c.comment.id, c.comment.parent.as_ref().map(|p| p.id)), (17, Some(9001)));
    assert_eq!(c.actor.login(), "emma");
    assert_eq!(parse_command(&c.comment.content.raw, "mantis"), Some(MantisCommand::Review));

    assert!(BitbucketEvent::parse("pullrequest:created", b"{}").is_err());
    assert_eq!(BitbucketEvent::parse("repo:push", b"{}").unwrap(), BitbucketEvent::Other("repo:push".into()));
}
