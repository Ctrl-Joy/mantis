//! Import another reviewer's findings from GitHub for scoring.
//!
//! Cases published with `bench/scripts/publish-prs.sh` live as PRs whose head
//! branch is `bench/<opaque name>/pr`. For every such PR this reads the inline
//! review comments (`GET /repos/{owner}/{repo}/pulls/{n}/comments`) left by the
//! reviewer's account (e.g. `coderabbitai[bot]`) and turns each into a
//! [`ReportedFinding`]: file, line range and the comment's first line as title.
//! Other tools' categories are not mapped (`category: null`), so they are
//! matched on location only — a more lenient rule than MANTIS gets.

use crate::score::ReportedFinding;
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Pr {
    number: u64,
    head: Head,
}

#[derive(Deserialize)]
struct Head {
    #[serde(rename = "ref")]
    git_ref: String,
}

#[derive(Deserialize)]
struct Comment {
    path: String,
    line: Option<u32>,
    original_line: Option<u32>,
    start_line: Option<u32>,
    original_start_line: Option<u32>,
    body: String,
    user: User,
    #[serde(default)]
    in_reply_to_id: Option<u64>,
}

#[derive(Deserialize)]
struct User {
    login: String,
}

/// First meaningful line of a comment body, without markdown decoration.
pub fn title_of(body: &str) -> String {
    let line = body
        .lines()
        .map(|l| l.trim().trim_start_matches(['#', '*', '_', '>', '-', ' ']).trim_end_matches(['*', '_']).trim())
        .find(|l| !l.is_empty() && !l.starts_with("<!--") && !l.starts_with("<details") && !l.starts_with("```"))
        .unwrap_or("");
    line.replace("**", "").replace("__", "").replace('`', "").trim().chars().take(160).collect()
}

fn same_login(a: &str, b: &str) -> bool {
    a.trim_end_matches("[bot]").eq_ignore_ascii_case(b.trim_end_matches("[bot]"))
}

async fn get_pages<T: for<'de> Deserialize<'de>>(http: &reqwest::Client, url: &str, token: &str) -> Result<Vec<T>> {
    let mut out = Vec::new();
    for page in 1..=50 {
        let sep = if url.contains('?') { '&' } else { '?' };
        let resp = http
            .get(format!("{url}{sep}per_page=100&page={page}"))
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("User-Agent", "mantis-bench")
            .send()
            .await?;
        if !resp.status().is_success() {
            bail!("GET {url}: HTTP {}: {}", resp.status(), resp.text().await.unwrap_or_default().chars().take(200).collect::<String>());
        }
        let items: Vec<T> = resp.json().await?;
        let n = items.len();
        out.extend(items);
        if n < 100 {
            break;
        }
    }
    Ok(out)
}

/// Findings keyed by opaque case name.
pub async fn import(api_base: &str, repo: &str, bot: &str, token: &str) -> Result<BTreeMap<String, Vec<ReportedFinding>>> {
    let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build()?;
    let base = api_base.trim_end_matches('/');
    let prs: Vec<Pr> = get_pages(&http, &format!("{base}/repos/{repo}/pulls?state=all"), token).await.context("listing pull requests")?;
    let mut out = BTreeMap::new();
    for pr in prs {
        let Some(name) = pr.head.git_ref.strip_prefix("bench/").and_then(|r| r.strip_suffix("/pr")) else { continue };
        let comments: Vec<Comment> = get_pages(&http, &format!("{base}/repos/{repo}/pulls/{}/comments", pr.number), token).await?;
        let findings: Vec<ReportedFinding> = comments
            .into_iter()
            .filter(|c| same_login(&c.user.login, bot) && c.in_reply_to_id.is_none())
            .filter_map(|c| {
                let end = c.line.or(c.original_line)?;
                let start = c.start_line.or(c.original_start_line).unwrap_or(end).min(end);
                Some(ReportedFinding {
                    path: c.path,
                    line: start,
                    end_line: Some(end),
                    category: None,
                    severity: None,
                    title: title_of(&c.body),
                })
            })
            .collect();
        out.insert(name.to_string(), findings);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::Path, routing::get, Json, Router};
    use serde_json::json;

    #[test]
    fn titles_and_logins() {
        assert_eq!(title_of("<!-- x -->\n**_⚠️ Potential issue_**\n\nSQL injection"), "⚠️ Potential issue");
        assert_eq!(title_of("### Bug: off by one\nmore"), "Bug: off by one");
        assert!(same_login("coderabbitai[bot]", "coderabbitai"));
        assert!(!same_login("alice", "coderabbitai"));
    }

    #[tokio::test]
    async fn imports_bot_inline_comments_per_case() {
        let app = Router::new()
            .route(
                "/repos/acme/bench/pulls",
                get(|| async {
                    Json(json!([
                        {"number": 1, "head": {"ref": "bench/case-abc/pr"}},
                        {"number": 2, "head": {"ref": "feature/unrelated"}}
                    ]))
                }),
            )
            .route(
                "/repos/acme/bench/pulls/{n}/comments",
                get(|Path(n): Path<u64>| async move {
                    assert_eq!(n, 1);
                    Json(json!([
                        {"path": "app/db.py", "line": 9, "start_line": 8, "body": "**SQL injection** via f-string", "user": {"login": "reviewbot[bot]"}},
                        {"path": "app/db.py", "line": null, "original_line": 12, "body": "outdated but counted", "user": {"login": "reviewbot[bot]"}},
                        {"path": "app/db.py", "line": 9, "body": "thanks!", "user": {"login": "alice"}},
                        {"path": "app/db.py", "line": 9, "body": "reply", "user": {"login": "reviewbot[bot]"}, "in_reply_to_id": 5}
                    ]))
                }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let got = import(&format!("http://{addr}"), "acme/bench", "reviewbot", "t").await.unwrap();
        assert_eq!(got.len(), 1);
        let f = &got["case-abc"];
        assert_eq!(f.len(), 2, "only the bot's top-level comments: {f:?}");
        assert_eq!((f[0].line, f[0].end_line, f[0].title.as_str()), (8, Some(9), "SQL injection via f-string"));
        assert_eq!(f[1].line, 12);
        assert!(f.iter().all(|x| x.category.is_none()));
    }
}
