//! `@mantis fix` / `@mantis fix all`: turn findings of the latest review into
//! a commit on the pull request's branch.
//!
//! Safety: only GitHub, only branches in the same repository (never forks,
//! never the default branch), only when the branch head is still the reviewed
//! commit, only for requesters who can write to the repository, and only
//! edits inside each finding's own file. The commit is created with the Git
//! Data API and the branch is moved without force, so a concurrent push wins
//! and nothing is overwritten. Anything refused gets a reply saying why.

use crate::{jobs, repo_access, review_config, state::AppState};
use mantis_ai::CompletionRequest;
use mantis_core::autofix::{self, LineEdit};
use mantis_core::{Finding, MantisError, Result};
use mantis_db::{FindingRow, RepoRow};
use mantis_integrations::{github::FileWrite, RepoRef};
use serde_json::json;

const MEDIUM_PLUS: [&str; 3] = ["critical", "high", "medium"];

pub async fn run(state: &AppState, p: jobs::AutofixPayload) -> Result<()> {
    let repo = state.db.get_repo(p.repo_id).await?;
    let r = RepoRef::new(&repo.owner, &repo.name);
    let number = p.pr_number as u64;
    if repo.provider != "github" {
        // The webhook already answers this; kept as a guard for API-created jobs.
        return reply(state, &repo, number, "Autofix is GitHub-only for now.").await;
    }
    let gh = repo_access::github_provider(state, &repo).await?;
    let org = state.db.get_org(repo.org_id).await?;
    let cfg = review_config::effective(&[&org.settings, &repo.settings])?;
    let handle = state.cfg.bot_handle.clone();

    let head = gh.pull_head(&r, number).await?;
    let pr = state.db.find_pull_request(repo.id, p.pr_number).await?;
    let reviews = match &pr {
        Some(pr) => state.db.list_reviews_for_pr(pr.id).await?,
        None => vec![],
    };
    let latest = reviews.iter().find(|rv| rv.status == "succeeded");
    // A single finding is fixed against the review that produced it.
    let target = match (p.finding_id, &pr) {
        (Some(id), Some(pr)) => {
            let f = state.db.get_finding(id).await?;
            if f.pr_id != pr.id {
                return Err(MantisError::Invalid("finding does not belong to this pull request".into()));
            }
            Some(f)
        }
        _ => None,
    };
    let reviewed_sha = match &target {
        Some(f) => Some(state.db.get_review(f.review_id).await?.head_sha),
        None => latest.map(|rv| rv.head_sha.clone()),
    };
    let gate = autofix::GateInput {
        enabled: cfg.autofix,
        requester_can_write: p.requester_can_write,
        base_repo: &head.base_repo,
        head_repo: &head.head_repo,
        head_ref: &head.head_ref,
        default_branch: &head.default_branch,
        head_sha: &head.head_sha,
        reviewed_sha: reviewed_sha.as_deref(),
    };
    if let Err(refusal) = autofix::gate(&gate) {
        return reply(state, &repo, number, &refusal.message(&handle)).await;
    }

    let rows: Vec<FindingRow> = match target {
        Some(f) => vec![f],
        None => {
            let review = latest.expect("gate checked a review exists");
            state
                .db
                .review_findings(review.id)
                .await?
                .into_iter()
                .filter(|f| f.status == "open" && MEDIUM_PLUS.contains(&f.severity.as_str()))
                .collect()
        }
    };
    if rows.is_empty() {
        return reply(state, &repo, number, "There are no open Medium+ findings to fix.").await;
    }

    let git = repo_access::open_repo(state, &repo)?;
    let mut edits: Vec<LineEdit> = Vec::new();
    let mut skipped: Vec<(String, String)> = Vec::new();
    let mut files: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for row in rows {
        let f = row.into_finding()?;
        let content = match files.get(&f.location.path) {
            Some(c) => c.clone(),
            None => {
                let (g, sha, path) = (git.clone(), head.head_sha.clone(), f.location.path.clone());
                let bytes = tokio::task::spawn_blocking(move || g.read_file(&sha, &path))
                    .await
                    .map_err(|e| MantisError::Internal(e.to_string()))??;
                match bytes.map(String::from_utf8) {
                    Some(Ok(text)) => {
                        files.insert(f.location.path.clone(), text.clone());
                        text
                    }
                    Some(Err(_)) => {
                        skipped.push((f.title.clone(), "the file is not text".into()));
                        continue;
                    }
                    None => {
                        skipped.push((f.title.clone(), format!("`{}` is not in the branch", f.location.path)));
                        continue;
                    }
                }
            }
        };
        match autofix::suggested_edit(&f) {
            Some(Ok(edit)) => edits.push(edit),
            Some(Err(why)) => skipped.push((f.title.clone(), why)),
            None => match model_edit(state, &f, &content).await {
                Ok(edit) => edits.push(edit),
                Err(why) => skipped.push((f.title.clone(), why)),
            },
        }
    }

    let mut writes = Vec::new();
    let mut fixed: Vec<String> = Vec::new();
    for (path, file_edits) in autofix::by_file(edits) {
        let original = &files[&path];
        let (new, rejected) = autofix::apply_edits(original, &file_edits);
        let rejected_titles: Vec<&String> = rejected.iter().map(|(t, _)| t).collect();
        fixed.extend(file_edits.iter().map(|e| e.title.clone()).filter(|t| !rejected_titles.contains(&t)));
        skipped.extend(rejected);
        if new != *original {
            let (g, sha, p2) = (git.clone(), head.head_sha.clone(), path.clone());
            let mode =
                tokio::task::spawn_blocking(move || g.file_mode(&sha, &p2)).await.map_err(|e| MantisError::Internal(e.to_string()))??;
            writes.push(FileWrite { path, mode: mode.unwrap_or("100644").to_string(), content: new.into_bytes() });
        }
    }
    if writes.is_empty() {
        return reply(state, &repo, number, &summary(None, &fixed, &skipped, &handle)).await;
    }

    let message = autofix::commit_message(&fixed, Some(&p.requester));
    match gh.commit_files(&r, &head.head_ref, &head.head_sha, &writes, &message).await {
        Ok(sha) => {
            let url = format!("{}/{}/{}/commit/{sha}", state.cfg.github.web_base.trim_end_matches('/'), repo.owner, repo.name);
            reply(state, &repo, number, &summary(Some((&sha, &url)), &fixed, &skipped, &handle)).await
        }
        Err(MantisError::Forbidden(_) | MantisError::NotFound(_)) => {
            reply(
                state,
                &repo,
                number,
                "MANTIS could not push: the GitHub App needs the **Contents: Read and write** permission. \
                 An organization owner can grant it in the App's settings (Permissions & events), then accept it on the installation.",
            )
            .await
        }
        Err(MantisError::Invalid(_) | MantisError::Conflict(_)) => {
            reply(
                state,
                &repo,
                number,
                &format!(
                    "The branch moved while MANTIS was preparing the fix. Run `@{} re-review`, then ask again.",
                    handle.trim_start_matches('@')
                ),
            )
            .await
        }
        Err(e) => Err(e),
    }
}

/// Ask the `fix` model role for a minimal replacement near the finding.
async fn model_edit(state: &AppState, f: &Finding, content: &str) -> std::result::Result<LineEdit, String> {
    let lines: Vec<&str> = content.lines().collect();
    let total = lines.len() as u32;
    let lo = f.location.lines.start.saturating_sub(autofix::MODEL_FIX_WINDOW).max(1);
    let hi = f.location.lines.end.saturating_add(autofix::MODEL_FIX_WINDOW).min(total);
    if lo > hi {
        return Err("the finding's lines are not in the file".into());
    }
    let excerpt: String = (lo..=hi).map(|n| format!("{n:>5} | {}\n", lines[n as usize - 1])).collect();
    let system = "You fix one code review finding with the smallest correct change. Edit only the given file, \
                  only within the shown lines. Keep the surrounding style. If you cannot fix it safely, return \
                  an empty replacement and explain why.";
    let user = format!(
        "File: {path}\nFinding ({sev:?}, lines {s}-{e}): {title}\n\n{body}\n\nLines {lo}-{hi} of the file:\n```\n{excerpt}```\n\n\
         Return start_line and end_line (1-based, inclusive, within {lo}-{hi}) of the lines to replace, and the replacement text \
         for exactly those lines (no line numbers).",
        path = f.location.path,
        sev = f.severity,
        s = f.location.lines.start,
        e = f.location.lines.end,
        title = f.title,
        body = f.body,
    );
    let req = CompletionRequest::new("fix.patch", system, user)
        .with_schema(json!({
            "type": "object",
            "required": ["start_line", "end_line", "replacement"],
            "properties": {
                "start_line": {"type": "integer"},
                "end_line": {"type": "integer"},
                "replacement": {"type": "string"},
                "reason": {"type": "string"}
            }
        }))
        .with_max_tokens(2000);
    let resp = crate::ai::router(state).client("fix").complete(req).await.map_err(|e| format!("the model call failed ({e})"))?;
    let v = resp.json.ok_or("the model returned no fix")?;
    let replacement = v["replacement"].as_str().unwrap_or_default().to_string();
    let (start, end) = (v["start_line"].as_u64().unwrap_or(0) as u32, v["end_line"].as_u64().unwrap_or(0) as u32);
    if replacement.trim().is_empty() {
        return Err(v["reason"].as_str().map(str::to_string).unwrap_or_else(|| "no safe fix was found".into()));
    }
    autofix::check_model_edit(f, &f.location.path, start, end, total)?;
    Ok(LineEdit { path: f.location.path.clone(), start, end, replacement, title: f.title.clone() })
}

fn summary(pushed: Option<(&str, &str)>, fixed: &[String], skipped: &[(String, String)], handle: &str) -> String {
    let mut out = match pushed {
        Some((sha, url)) => format!("Pushed [`{}`]({url}) with {} fix(es):\n", &sha[..sha.len().min(7)], fixed.len()),
        None => "No fix was pushed.\n".to_string(),
    };
    if pushed.is_some() {
        for t in fixed {
            out.push_str(&format!("- {t}\n"));
        }
    }
    if !skipped.is_empty() {
        out.push_str("\nNot fixed:\n");
        for (t, why) in skipped {
            out.push_str(&format!("- {t}: {why}\n"));
        }
    }
    if pushed.is_some() {
        out.push_str(&format!("\nReview the commit before merging. `@{} re-review` checks it.", handle.trim_start_matches('@')));
    }
    out
}

async fn reply(state: &AppState, repo: &RepoRow, number: u64, body: &str) -> Result<()> {
    let p = repo_access::scm_provider(state, repo).await?;
    p.upsert_issue_comment(&RepoRef::new(&repo.owner, &repo.name), number, None, body).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_list_fixed_and_skipped() {
        let s = summary(
            Some(("abcdef123456", "https://x/commit/abcdef1")),
            &["Off by one".into()],
            &[("Leak".into(), "too far".into())],
            "@mantis",
        );
        assert!(s.starts_with("Pushed [`abcdef1`](https://x/commit/abcdef1) with 1 fix(es):\n- Off by one\n"), "{s}");
        assert!(s.contains("Not fixed:\n- Leak: too far") && s.contains("`@mantis re-review`"), "{s}");
        let none = summary(None, &[], &[("Leak".into(), "no safe fix".into())], "mantis");
        assert!(none.starts_with("No fix was pushed.") && !none.contains("re-review"), "{none}");
    }
}
