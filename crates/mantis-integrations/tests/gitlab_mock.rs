//! Request-shape tests for the GitLab client against a local mock HTTP server,
//! plus webhook verification and parsing of documented sample payloads.
//! No real GitLab calls are made.

#![recursion_limit = "256"]

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    Router,
};
use mantis_integrations::gitlab::webhook::{self, GitLabEvent};
use mantis_integrations::{
    webhook::{parse_command, MantisCommand},
    CheckRun, GitLabProvider, InlineComment, ReactionTarget, RepoRef, RetryPolicy, ReviewPost, ScmProvider,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone)]
struct Req {
    method: String,
    path: String,
    query: String,
    private_token: String,
    authorization: String,
    body: Value,
}

/// One scripted reply: status and headers.
type Scripted = (u16, Vec<(&'static str, String)>);

#[derive(Clone, Default)]
struct Mock {
    reqs: Arc<Mutex<Vec<Req>>>,
    /// Scripted replies for `GET .../merge_requests/8` (rate-limit test).
    limited: Arc<Mutex<Vec<Scripted>>>,
}

const MR: &str = "/api/v4/projects/acme%2Fapp/merge_requests/7";

fn page_of(uri: &Uri) -> u32 {
    uri.query().unwrap_or("").split('&').find_map(|kv| kv.strip_prefix("page=")).and_then(|v| v.parse().ok()).unwrap_or(1)
}

async fn handler(State(m): State<Mock>, method: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    let h = |k: &str| headers.get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let body_json: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    m.reqs.lock().unwrap().push(Req {
        method: method.to_string(),
        path: uri.path().to_string(),
        query: uri.query().unwrap_or("").to_string(),
        private_token: h("private-token"),
        authorization: h("authorization"),
        body: body_json.clone(),
    });
    if h("private-token") != "glpat-test" {
        return (StatusCode::UNAUTHORIZED, axum::Json(json!({"message": "401 Unauthorized"}))).into_response();
    }
    let ok = |v: Value| (StatusCode::OK, axum::Json(v)).into_response();
    let created = |v: Value| (StatusCode::CREATED, axum::Json(v)).into_response();
    let p = uri.path().strip_prefix(MR).map(str::to_string);
    match (method.as_str(), p.as_deref(), uri.path()) {
        ("GET", Some(""), _) => ok(json!({
            "id": 99, "iid": 7, "project_id": 14, "title": "Fix the parser", "description": "Closes #3",
            "state": "opened", "draft": false, "work_in_progress": false,
            "author": {"id": 1, "username": "dev", "name": "Dev"},
            "source_branch": "fix", "target_branch": "main", "sha": "h0",
            "diff_refs": {"base_sha": "b0", "head_sha": "h0", "start_sha": "s0"},
            "web_url": "https://gitlab.example.com/acme/app/-/merge_requests/7",
            "labels": ["bug", "parser"], "changes_count": "3",
            "created_at": "2026-11-01T10:00:00.000Z", "merged_at": null, "closed_at": null
        })),
        ("GET", Some("/diffs"), _) => {
            let page = page_of(&uri);
            let (n, next) = if page == 1 { (100, "2") } else { (3, "") };
            let items: Vec<Value> = (0..n)
                .map(|i| {
                    json!({"old_path": format!("f{page}_{i}.rs"), "new_path": format!("f{page}_{i}.rs"),
                       "a_mode": "100644", "b_mode": "100644", "diff": "@@ -1 +1,2 @@\n-a\n+b\n+c\n",
                       "new_file": false, "renamed_file": false, "deleted_file": false})
                })
                .collect();
            let mut r = ok(Value::Array(items));
            r.headers_mut().insert("x-next-page", next.parse().unwrap());
            r
        }
        ("GET", Some("/raw_diffs"), _) => "diff --git a/x b/x\n--- a/x\n+++ b/x\n".into_response(),
        ("GET", Some("/versions"), _) => ok(json!([
            {"id": 2, "head_commit_sha": "h0", "base_commit_sha": "b0", "start_commit_sha": "s0", "state": "collected"},
            {"id": 1, "head_commit_sha": "old", "base_commit_sha": "b-old", "start_commit_sha": "s-old", "state": "collected"}
        ])),
        ("POST", Some("/notes"), _) => created(json!({"id": 501, "body": body_json["body"], "system": false})),
        ("GET", _, "/api/v4/user") => ok(json!({"id": 42, "username": "mantis-bot"})),
        // MR 9: an earlier attempt for h0 already posted the note, one inline comment and a fallback note.
        ("GET", _, "/api/v4/projects/acme%2Fapp/merge_requests/9/notes") => ok(json!([
            {"id": 701, "body": "MANTIS found 2 issue(s)\n\n<!-- mantis:review-note:h0 -->", "system": false, "author": {"id": 42}},
            {"id": 702, "body": "<!-- mantis:finding:fpA -->\nx", "system": false, "author": {"id": 42}},
            {"id": 703, "body": "<!-- mantis:fallback-note -->\n#### `stale.rs:3`\n\n<!-- mantis:finding:fpB -->\ny", "system": false, "author": {"id": 42}}
        ])),
        ("GET", Some("/notes"), _) => ok(json!([
            {"id": 500, "body": "added 1 commit", "system": true},
            // A user pasting MANTIS's hidden markers must not suppress the review.
            {"id": 499, "body": "<!-- mantis:review-note:h0 -->\n<!-- mantis:finding:fp-a -->", "system": false, "author": {"id": 1, "username": "dev"}},
            {"id": 502, "body": "<!-- mantis:summary -->\n## MANTIS review", "system": false}
        ])),
        ("PUT", Some("/notes/502"), _) => ok(json!({"id": 502, "body": body_json["body"]})),
        ("PUT", Some("/notes/404"), _) => (StatusCode::NOT_FOUND, axum::Json(json!({"message": "404 Not found"}))).into_response(),
        ("POST", Some("/discussions"), _) => {
            if body_json["position"]["new_path"] == "stale.rs" {
                (StatusCode::BAD_REQUEST, axum::Json(json!({"message": "400 Bad request - Note {:line_code=>[\"can't be blank\"]}"})))
                    .into_response()
            } else {
                created(
                    json!({"id": "d1", "individual_note": false, "notes": [{"id": 601, "type": "DiffNote", "body": body_json["body"]}]}),
                )
            }
        }
        ("GET", Some("/discussions"), _) => ok(json!([
            {"id": "d1", "notes": [{"id": 601, "resolvable": true, "resolved": false}]},
            {"id": "d2", "notes": [{"id": 700, "resolvable": true, "resolved": false}]},
            {"id": "d3", "notes": [{"id": 602, "resolvable": true, "resolved": true}]}
        ])),
        ("PUT", Some("/discussions/d1"), _) => ok(json!({"id": "d1"})),
        ("POST", Some("/award_emoji" | "/notes/601/award_emoji"), _) => created(json!({"id": 1, "name": body_json["name"]})),
        ("GET", Some("/notes/601/award_emoji"), _) => ok(json!([
            {"id": 1, "name": "thumbsup", "user": {"id": 2, "username": "alice"}},
            {"id": 2, "name": "thumbsdown", "user": {"id": 3, "username": "bob"}}
        ])),
        ("POST", _, "/api/v4/projects/acme%2Fapp/statuses/h0") => created(json!({"id": 77, "status": body_json["state"]})),
        ("GET", _, "/api/v4/projects/acme%2Fapp") => ok(json!({
            "id": 14, "path": "app", "path_with_namespace": "acme/app", "namespace": {"full_path": "acme"},
            "visibility": "private", "default_branch": "trunk",
            "http_url_to_repo": "https://gitlab.example.com/acme/app.git"
        })),
        ("GET", _, "/api/v4/projects/acme%2Fapp/merge_requests/8") => {
            let next = m.limited.lock().unwrap().pop();
            match next {
                Some((s, hs)) => {
                    let mut r = (StatusCode::from_u16(s).unwrap(), axum::Json(json!({"message": "slow down"}))).into_response();
                    for (k, v) in hs {
                        r.headers_mut().insert(k, v.parse().unwrap());
                    }
                    r
                }
                None => (StatusCode::NOT_FOUND, axum::Json(json!({"message": "404 Not found"}))).into_response(),
            }
        }
        ("POST", _, "/api/v4/projects/acme%2Fapp/merge_requests/8/notes") => {
            (StatusCode::BAD_GATEWAY, axum::Json(json!({"message": "bad gateway"}))).into_response()
        }
        _ => (StatusCode::NOT_FOUND, axum::Json(json!({"message": format!("no mock for {method} {}", uri.path())}))).into_response(),
    }
}

async fn start(mock: Mock) -> String {
    let app = Router::new().fallback(handler).with_state(mock);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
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

fn client(base: &str) -> GitLabProvider {
    GitLabProvider::new(base, "glpat-test").unwrap().with_retry_policy(fast())
}

#[tokio::test]
async fn merge_request_reads_and_pagination() {
    let mock = Mock::default();
    let base = start(mock.clone()).await;
    let gl = client(&base);
    let repo = RepoRef::new("acme", "app");

    let pr = gl.get_pull_request(&repo, 7).await.unwrap();
    assert_eq!((pr.number, pr.state.as_str(), pr.draft), (7, "open", false));
    assert_eq!((pr.base_sha.as_str(), pr.head_sha.as_str(), pr.base_ref.as_str()), ("b0", "h0", "main"));
    assert_eq!((pr.author.as_str(), pr.changed_files), ("dev", 3));
    assert_eq!(pr.labels, vec!["bug", "parser"]);

    let files = gl.list_pr_files(&repo, 7).await.unwrap();
    assert_eq!(files.len(), 103, "follows X-Next-Page until it is empty");
    assert_eq!((files[0].additions, files[0].deletions, files[0].status.as_str()), (2, 1, "modified"));

    assert!(gl.get_pr_diff(&repo, 7).await.unwrap().starts_with("diff --git"));

    let r = gl.get_repository(&repo).await.unwrap();
    assert_eq!((r.default_branch.as_str(), r.private), ("trunk", true));
    assert_eq!(r.clone_url, format!("{base}/acme/app.git"), "clone URL derived from the configured instance");

    let reqs = mock.reqs.lock().unwrap().clone();
    assert!(reqs.iter().all(|r| r.private_token == "glpat-test" && r.authorization.is_empty()), "PRIVATE-TOKEN auth only");
    let diffs: Vec<&Req> = reqs.iter().filter(|r| r.path.ends_with("/diffs")).collect();
    assert_eq!(diffs.len(), 2);
    assert!(diffs[0].query.contains("per_page=100") && diffs[0].query.contains("page=1"));
    assert!(diffs[1].query.contains("page=2"));
}

#[tokio::test]
async fn no_positions_from_another_head() {
    let mock = Mock::default();
    let base = start(mock.clone()).await;
    let gl = client(&base);
    // "h-gone" has no diff version and the MR's current diff_refs are for h0: no anchors.
    let c = InlineComment { path: "src/a.rs".into(), line: 12, start_line: None, body: "x".into(), fingerprint: Some("fpA".into()) };
    let posted = gl
        .post_review(&RepoRef::new("acme", "app"), 7, &ReviewPost { commit_sha: "h-gone".into(), body: String::new(), comments: vec![c] })
        .await
        .unwrap();
    assert!(posted.comment_ids.is_empty());
    let reqs = mock.reqs.lock().unwrap().clone();
    assert!(!reqs.iter().any(|r| r.method == "POST" && r.path.ends_with("/discussions")), "no discussion on h0's diff");
    let notes: Vec<&Req> = reqs.iter().filter(|r| r.method == "POST" && r.path.ends_with("/notes")).collect();
    assert!(notes[0].body["body"].as_str().unwrap().contains("`src/a.rs:12`"));
    assert!(GitLabProvider::new("http://gitlab.example.com", "t").is_err(), "tokens never go over plain http");
}

#[tokio::test]
async fn review_posts_note_and_positioned_discussions() {
    let mock = Mock::default();
    let base = start(mock.clone()).await;
    let gl = client(&base);
    let repo = RepoRef::new("acme", "app");
    let posted = gl
        .post_review(
            &repo,
            7,
            &ReviewPost {
                commit_sha: "h0".into(),
                body: "MANTIS found 2 issue(s)".into(),
                comments: vec![
                    InlineComment {
                        path: "src/a.rs".into(),
                        line: 12,
                        start_line: Some(10),
                        body: "<!-- mantis:finding:fpA -->\nx".into(),
                        fingerprint: Some("fpA".into()),
                    },
                    InlineComment { path: "stale.rs".into(), line: 3, start_line: None, body: "y".into(), fingerprint: Some("fpB".into()) },
                ],
            },
        )
        .await
        .unwrap();
    assert_eq!(posted.review_id, "7:501");
    assert_eq!(posted.comment_ids, vec![("fpA".to_string(), "7:601".to_string())], "only anchored comments are mapped");

    let reqs = mock.reqs.lock().unwrap().clone();
    let disc: Vec<&Req> = reqs.iter().filter(|r| r.method == "POST" && r.path.ends_with("/discussions")).collect();
    assert_eq!(disc.len(), 2);
    assert_eq!(
        disc[0].body,
        json!({"body": "<!-- mantis:finding:fpA -->\nx", "position": {
            "position_type": "text", "base_sha": "b0", "start_sha": "s0", "head_sha": "h0",
            "old_path": "src/a.rs", "new_path": "src/a.rs", "new_line": 12
        }})
    );
    let notes: Vec<&Req> = reqs.iter().filter(|r| r.method == "POST" && r.path.ends_with("/notes")).collect();
    assert_eq!(notes.len(), 2, "summary note + fallback note for the rejected anchor");
    assert_eq!(notes[0].body, json!({"body": "MANTIS found 2 issue(s)\n\n<!-- mantis:review-note:h0 -->"}), "marker for retries");
    let fallback = notes[1].body["body"].as_str().unwrap();
    assert!(fallback.contains("could not be anchored") && fallback.contains("`stale.rs:3`"), "{fallback}");
    assert!(fallback.starts_with("<!-- mantis:fallback-note -->"), "{fallback}");
    assert!(reqs.iter().any(|r| r.method == "GET" && r.path == "/api/v4/user"), "the bot's own id is looked up");
    // Note 499 carries a review-note marker for h0 but was written by user 1, so the note above was still posted.
}

#[tokio::test]
async fn retry_reuses_only_the_bots_own_comments() {
    let mock = Mock::default();
    let base = start(mock.clone()).await;
    let gl = client(&base);
    let comment = |path: &str, fp: &str| InlineComment {
        path: path.into(),
        line: 3,
        start_line: None,
        body: format!("<!-- mantis:finding:{fp} -->\nx"),
        fingerprint: Some(fp.into()),
    };
    let posted = gl
        .post_review(
            &RepoRef::new("acme", "app"),
            9,
            &ReviewPost {
                commit_sha: "h0".into(),
                body: "MANTIS found 2 issue(s)".into(),
                comments: vec![comment("src/a.rs", "fpA"), comment("stale.rs", "fpB")],
            },
        )
        .await
        .unwrap();
    assert_eq!(posted.review_id, "9:701", "the earlier note is reused");
    assert_eq!(posted.comment_ids, vec![("fpA".to_string(), "9:702".to_string())], "a fallback note is not an inline thread");
    let reqs = mock.reqs.lock().unwrap().clone();
    assert!(!reqs.iter().any(|r| r.method == "POST"), "nothing posted twice: {reqs:?}");
}

#[tokio::test]
async fn summary_upsert_status_reactions_and_threads() {
    let mock = Mock::default();
    let base = start(mock.clone()).await;
    let gl = client(&base);
    let repo = RepoRef::new("acme", "app");

    let id = gl.find_issue_comment(&repo, 7, "<!-- mantis:summary -->").await.unwrap();
    assert_eq!(id.as_deref(), Some("7:502"), "system notes skipped, marker found");
    assert_eq!(gl.upsert_issue_comment(&repo, 7, Some("7:502"), "new").await.unwrap(), "7:502");
    assert_eq!(gl.upsert_issue_comment(&repo, 7, Some("404"), "new").await.unwrap(), "7:501", "deleted note is recreated");
    assert_eq!(gl.upsert_issue_comment(&repo, 7, None, "b").await.unwrap(), "7:501");

    let check = CheckRun {
        id: None,
        name: "MANTIS review".into(),
        head_sha: "h0".into(),
        status: "completed".into(),
        conclusion: Some("failure".into()),
        title: "Merge confidence 2/5 · 3 finding(s)".into(),
        summary: "long markdown".into(),
        details_url: Some("https://mantis.example/reviews/1".into()),
    };
    assert_eq!(gl.upsert_check_run(&repo, &check).await.unwrap(), "77");
    let neutral = CheckRun { conclusion: Some("neutral".into()), details_url: None, ..check.clone() };
    gl.upsert_check_run(&repo, &neutral).await.unwrap();
    let running = CheckRun { status: "in_progress".into(), conclusion: None, ..check.clone() };
    gl.upsert_check_run(&repo, &running).await.unwrap();

    gl.add_reaction(&repo, &ReactionTarget::IssueComment("7:601".into()), "eyes").await.unwrap();
    gl.add_reaction(&repo, &ReactionTarget::Issue(7), "+1").await.unwrap();
    assert!(gl.add_reaction(&repo, &ReactionTarget::IssueComment("601".into()), "eyes").await.is_err(), "note refs need the MR iid");
    let reactions = gl.list_reactions(&repo, &ReactionTarget::ReviewComment("7:601".into())).await.unwrap();
    assert_eq!(
        reactions.iter().map(|r| (r.user.as_str(), r.content.as_str())).collect::<Vec<_>>(),
        vec![("alice", "+1"), ("bob", "-1")],
        "award emoji mapped to reaction contents"
    );

    let n = gl.resolve_comment_threads(&repo, 7, &["7:601".into(), "7:602".into(), "garbage".into()]).await.unwrap();
    assert_eq!(n, 1, "only the unresolved thread started by our note");

    let reqs = mock.reqs.lock().unwrap().clone();
    let statuses: Vec<&Req> = reqs.iter().filter(|r| r.path.ends_with("/statuses/h0")).collect();
    assert_eq!(
        statuses[0].body,
        json!({"state": "failed", "name": "MANTIS review", "description": "Merge confidence 2/5 · 3 finding(s)",
               "target_url": "https://mantis.example/reviews/1"})
    );
    assert_eq!(statuses[1].body["state"], "success");
    assert!(statuses[1].body.get("target_url").is_none());
    assert_eq!(statuses[2].body["state"], "running");
    let update = reqs.iter().find(|r| r.method == "PUT" && r.path.ends_with("/notes/502")).unwrap();
    assert_eq!(update.body, json!({"body": "new"}));
    let award = reqs.iter().find(|r| r.method == "POST" && r.path.ends_with("/notes/601/award_emoji")).unwrap();
    assert_eq!(award.body, json!({"name": "eyes"}));
    let mr_award = reqs.iter().find(|r| r.method == "POST" && r.path == format!("{MR}/award_emoji")).unwrap();
    assert_eq!(mr_award.body, json!({"name": "thumbsup"}));
    let resolve = reqs.iter().find(|r| r.method == "PUT" && r.path.ends_with("/discussions/d1")).unwrap();
    assert_eq!(resolve.query, "resolved=true");
    assert!(!reqs.iter().any(|r| r.path.ends_with("/discussions/d2") || r.path.ends_with("/discussions/d3")));
}

#[tokio::test]
async fn rate_limits_auth_failures_and_non_idempotent_retries() {
    let mock = Mock::default();
    // Popped from the end: first a 429 with Retry-After, then one with RateLimit-Reset (delta), then 404.
    *mock.limited.lock().unwrap() =
        vec![(429, vec![("ratelimit-remaining", "0".into()), ("ratelimit-reset", "0".into())]), (429, vec![("retry-after", "0".into())])];
    let base = start(mock.clone()).await;
    let gl = client(&base);
    let repo = RepoRef::new("acme", "app");
    let err = gl.get_pull_request(&repo, 8).await.unwrap_err();
    assert!(matches!(err, mantis_core::MantisError::NotFound(_)), "{err:?}");
    let calls = |m: &Mock, p: &str| m.reqs.lock().unwrap().iter().filter(|r| r.path.ends_with(p)).count();
    assert_eq!(calls(&mock, "/merge_requests/8"), 3, "two rate-limited attempts waited out, then the real answer");

    // A POST that hits a 502 is not retried (it could duplicate a note); the error stays retryable.
    let err = gl.upsert_issue_comment(&repo, 8, None, "x").await.unwrap_err();
    assert!(err.is_retryable(), "{err:?}");
    assert_eq!(calls(&mock, "/merge_requests/8/notes"), 1);

    let bad = GitLabProvider::new(&base, "wrong").unwrap().with_retry_policy(fast());
    assert!(matches!(bad.get_pull_request(&repo, 7).await.unwrap_err(), mantis_core::MantisError::Unauthorized(_)));
}

// ───── webhooks ─────

/// Merge request event, shaped like GitLab's documented sample
/// (docs: user/project/integrations/webhook_events.md#merge-request-events).
fn mr_event(action: &str) -> Value {
    json!({
      "object_kind": "merge_request",
      "event_type": "merge_request",
      "user": {"id": 1, "name": "Administrator", "username": "root", "avatar_url": "https://www.gravatar.com/avatar/x", "email": "admin@example.com"},
      "project": {
        "id": 1, "name": "Gitlab Test", "description": "Aut reprehenderit ut est.",
        "web_url": "http://example.com/gitlabhq/gitlab-test", "avatar_url": null,
        "git_ssh_url": "git@example.com:gitlabhq/gitlab-test.git", "git_http_url": "http://example.com/gitlabhq/gitlab-test.git",
        "namespace": "GitlabHQ", "visibility_level": 20, "path_with_namespace": "gitlabhq/gitlab-test",
        "default_branch": "master", "ci_config_path": "", "homepage": "http://example.com/gitlabhq/gitlab-test",
        "url": "http://example.com/gitlabhq/gitlab-test.git"
      },
      "repository": {"name": "Gitlab Test", "url": "http://example.com/gitlabhq/gitlab-test.git", "description": "", "homepage": "http://example.com/gitlabhq/gitlab-test"},
      "object_attributes": {
        "id": 99, "iid": 1, "target_branch": "master", "source_branch": "ms-viewport", "source_project_id": 14,
        "author_id": 51, "assignee_ids": [6], "assignee_id": 6, "reviewer_ids": [6],
        "title": "MS-Viewport", "created_at": "2013-12-03T17:23:34Z", "updated_at": "2013-12-03T17:23:34Z",
        "last_edited_at": "2013-12-03T17:23:34Z", "last_edited_by_id": 1, "milestone_id": null, "state_id": 1,
        "state": "opened", "blocking_discussions_resolved": true, "work_in_progress": false, "draft": false,
        "first_contribution": true, "merge_status": "unchecked", "target_project_id": 14, "description": "",
        "prepared_at": "2013-12-03T19:23:34Z", "total_time_spent": 1800, "time_change": 30,
        "human_total_time_spent": "30m", "human_time_change": "30s",
        "url": "http://example.com/diaspora/merge_requests/1",
        "source": {"name": "Awesome Project", "path_with_namespace": "awesome_space/awesome_project"},
        "target": {"name": "Awesome Project", "path_with_namespace": "awesome_space/awesome_project"},
        "last_commit": {"id": "da1560886d4f094c3e6c9ef40349f7d38b5d27d7", "message": "fixed readme",
                        "title": "Update file README.md", "timestamp": "2012-01-03T23:36:29+02:00",
                        "url": "http://example.com/awesome_space/awesome_project/commits/da1560886d4f094c3e6c9ef40349f7d38b5d27d7",
                        "author": {"name": "GitLab dev user", "email": "gitlabdev@dv6700.(none)"}},
        "labels": [{"id": 206, "title": "API", "color": "#ffffff", "project_id": 14, "type": "ProjectLabel", "group_id": 41}],
        "action": action, "detailed_merge_status": "mergeable"
      },
      "labels": [{"id": 206, "title": "API", "color": "#ffffff", "project_id": 14, "type": "ProjectLabel", "group_id": 41}],
      "changes": {
        "updated_by_id": {"previous": null, "current": 1},
        "draft": {"previous": true, "current": false},
        "updated_at": {"previous": "2017-09-15 16:50:55 UTC", "current": "2017-09-15 16:52:00 UTC"}
      }
    })
}

/// Note (comment) on a merge request, shaped like GitLab's documented sample.
fn note_event(text: &str) -> Value {
    json!({
      "object_kind": "note", "event_type": "note",
      "user": {"id": 1, "name": "Administrator", "username": "root", "avatar_url": "https://www.gravatar.com/avatar/x", "email": "admin@example.com"},
      "project_id": 5,
      "project": {"id": 5, "name": "Gitlab Test", "description": "Aut reprehenderit ut est.",
                  "web_url": "http://example.com/gitlab-org/gitlab-test", "git_http_url": "http://example.com/gitlab-org/gitlab-test.git",
                  "namespace": "Gitlab Org", "visibility_level": 10, "path_with_namespace": "gitlab-org/gitlab-test", "default_branch": "master"},
      "repository": {"name": "Gitlab Test", "url": "http://example.com/gitlab-org/gitlab-test.git", "description": "", "homepage": "http://example.com/gitlab-org/gitlab-test"},
      "object_attributes": {"id": 1244, "note": text, "noteable_type": "MergeRequest", "author_id": 1,
                            "created_at": "2015-05-17 18:21:36 UTC", "updated_at": "2015-05-17 18:21:36 UTC",
                            "project_id": 5, "attachment": null, "line_code": null, "commit_id": "", "noteable_id": 7,
                            "system": false, "st_diff": null, "action": "create", "discussion_id": "0f4ab6c2", "type": null,
                            "url": "http://example.com/gitlab-org/gitlab-test/merge_requests/1#note_1244"},
      "merge_request": {"id": 7, "iid": 1, "target_branch": "markdown", "source_branch": "master", "source_project_id": 5,
                        "author_id": 8, "assignee_id": 28, "title": "Tempora et eos debitis quae laborum et.",
                        "created_at": "2015-03-01 20:12:53 UTC", "updated_at": "2015-03-21 18:27:27 UTC",
                        "milestone_id": 11, "state": "opened", "merge_status": "cannot_be_merged", "target_project_id": 5,
                        "description": "Et voluptas corrupti assumenda temporibus.", "position": 0,
                        "last_commit": {"id": "562e173be03b8ff2efb05345d12df18815438a4b", "message": "Merge branch 'another-branch' into 'master'"},
                        "work_in_progress": false, "draft": false}
    })
}

#[test]
fn webhook_token_verification() {
    assert!(webhook::verify_token("hook-secret", Some("hook-secret")));
    assert!(!webhook::verify_token("hook-secret", Some("hook-secreT")));
    assert!(!webhook::verify_token("hook-secret", Some("")));
    assert!(!webhook::verify_token("hook-secret", None));
    assert!(!webhook::verify_token("", Some("anything")));
}

#[test]
fn parses_merge_request_and_note_events() {
    let ev = GitLabEvent::parse("Merge Request Hook", mr_event("update").to_string().as_bytes()).unwrap();
    assert_eq!(ev.project_path(), Some("gitlabhq/gitlab-test"));
    let GitLabEvent::MergeRequest(mr) = ev else { panic!("expected merge request") };
    assert_eq!(mr.project.owner_and_name(), Some(("gitlabhq", "gitlab-test")));
    assert_eq!((mr.object_attributes.iid, mr.object_attributes.state.as_str()), (1, "opened"));
    assert_eq!(mr.object_attributes.action.as_deref(), Some("update"));
    assert_eq!(mr.object_attributes.last_commit.as_ref().unwrap().id, "da1560886d4f094c3e6c9ef40349f7d38b5d27d7");
    assert!(!mr.object_attributes.is_draft());
    assert!(mr.became_ready(), "draft: true → false");
    assert_eq!(mr.labels[0].title, "API");

    let ev = GitLabEvent::parse("Note Hook", note_event("@mantis re-review please").to_string().as_bytes()).unwrap();
    let GitLabEvent::Note(n) = ev else { panic!("expected note") };
    assert_eq!((n.object_attributes.id, n.object_attributes.noteable_type.as_str()), (1244, "MergeRequest"));
    assert_eq!(n.merge_request.as_ref().unwrap().iid, 1);
    assert_eq!(parse_command(&n.object_attributes.note, "mantis"), Some(MantisCommand::ReReview));

    let nested = json!({"id": 1, "path_with_namespace": "grp/sub/app"});
    let p: webhook::Project = serde_json::from_value(nested).unwrap();
    assert_eq!(p.owner_and_name(), Some(("grp/sub", "app")));

    assert!(GitLabEvent::parse("Merge Request Hook", b"{}").is_err());
    assert_eq!(GitLabEvent::parse("Pipeline Hook", b"{}").unwrap(), GitLabEvent::Other("Pipeline Hook".into()));
}
