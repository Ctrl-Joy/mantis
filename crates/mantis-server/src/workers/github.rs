//! SCM-facing job handlers: post review, installation sync, reaction polling,
//! command replies, and reviews requested by PR number (`@mantis review`).
//! The SCM client is chosen by `repo.provider` (GitHub, GitLab, Bitbucket);
//! installation sync is GitHub-only.

use crate::{jobs, pipeline, repo_access, review_config, state::AppState};
use mantis_core::{MantisError, MergeScore, Result};
use mantis_db::{pulls::UpsertPullRequest, repos::NewRepo, NewJob, RepoRow};
use mantis_integrations::{
    render::{self, SummaryInput, SUMMARY_MARKER},
    CheckRun, ReactionTarget, RepoRef, ReviewPost, ScmProvider,
};
use serde_json::json;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

async fn provider_for(state: &AppState, repo: &RepoRow) -> Result<Box<dyn ScmProvider>> {
    repo_access::scm_provider(state, repo).await
}

/// Reaction target for a PR conversation comment. GitLab's award-emoji API is
/// scoped to the merge request, so its comment ids carry the MR iid.
fn comment_target(repo: &RepoRow, pr_number: i32, comment_id: i64) -> ReactionTarget {
    let id = match repo.provider.as_str() {
        "gitlab" => mantis_integrations::gitlab::note_ref(pr_number as u64, comment_id),
        _ => comment_id.to_string(),
    };
    ReactionTarget::IssueComment(id)
}

fn rref(repo: &RepoRow) -> RepoRef {
    RepoRef::new(&repo.owner, &repo.name)
}

pub async fn review_by_number(state: &AppState, p: jobs::ReviewByNumberPayload, cancel: CancellationToken) -> Result<()> {
    let repo = state.db.get_repo(p.repo_id).await?;
    let gh = provider_for(state, &repo).await?;
    let m = gh.get_pull_request(&rref(&repo), p.pr_number as u64).await?;
    if let Some(fork) = &m.head_repo {
        // Without the fork's commits the review cannot read the head; a token without
        // access to the fork fails here with a clear error instead of later.
        repo_access::fetch_fork_head(state, &repo, fork, &m.head_ref, p.pr_number).await?;
    }
    let pr = state
        .db
        .upsert_pull_request(&UpsertPullRequest {
            repo_id: repo.id,
            number: Some(p.pr_number),
            title: m.title,
            body: m.body,
            author: m.author,
            base_ref: m.base_ref,
            head_ref: m.head_ref,
            base_sha: m.base_sha,
            head_sha: m.head_sha.clone(),
            state: m.state,
            draft: m.draft,
            url: Some(m.url),
            labels: m.labels,
            additions: m.additions as i32,
            deletions: m.deletions as i32,
            changed_files: m.changed_files as i32,
            merged_at: m.merged_at,
            closed_at: m.closed_at,
        })
        .await?;
    if !p.force {
        let done = state.db.list_reviews_for_pr(pr.id).await?;
        if done.iter().any(|r| r.head_sha == pr.head_sha && r.status == "succeeded") {
            tracing::info!("head already reviewed; use `re-review` to force");
            return Ok(());
        }
    }
    let review = state.db.create_review(pr.id, repo.id, &pr.head_sha, &pr.base_sha, &p.trigger).await?;
    pipeline::review::run(state, review.id, cancel).await
}

pub async fn post_review(state: &AppState, review_id: Uuid) -> Result<()> {
    let review = state.db.get_review(review_id).await?;
    let pr = state.db.get_pull_request(review.pr_id).await?;
    let repo = state.db.get_repo(review.repo_id).await?;
    let org = state.db.get_org(repo.org_id).await?;
    let cfg = review_config::effective(&[&org.settings, &repo.settings])?;
    let gh = provider_for(state, &repo).await?;
    let r = rref(&repo);
    let number = pr.number as u64;

    let rows = state.db.review_findings(review_id).await?;
    let findings: Vec<mantis_core::Finding> =
        rows.iter().filter(|f| f.status == "open").map(|f| f.clone().into_finding()).collect::<Result<_>>()?;
    let git = repo_access::sync_repo(state, &repo).await?;
    let changes = pipeline::review::change_set(&git, &review.base_sha, &review.head_sha, &[])?;
    // Don't re-post inline comments for fingerprints already commented on this PR.
    let already: std::collections::HashSet<String> = state.db.posted_fingerprints(pr.id).await?.into_iter().collect();
    let fix_ctx = mantis_core::FixContext {
        repo: format!("{}/{}", repo.owner, repo.name),
        branch: Some(pr.head_ref.clone()),
        head_sha: Some(review.head_sha.clone()),
    };
    let finding_ids: std::collections::HashMap<String, Uuid> =
        rows.iter().filter(|f| f.status == "open").map(|f| (f.fingerprint.clone(), f.id)).collect();
    let web = state.cfg.web_origin.clone();
    let links = |f: &mantis_core::Finding| {
        cfg.fix_links.then(|| render::FixLinks {
            cursor: Some(mantis_core::fix::cursor_web_link(&mantis_core::fix::fix_prompt(f, &fix_ctx))),
            mantis: finding_ids.get(&f.fingerprint).map(|id| format!("{web}/reviews/{}?finding={id}", review.id)),
        })
    };
    let selection = render::select_for_review(
        &findings,
        &changes,
        &render::SelectOptions { profile: cfg.profile, max_inline: cfg.max_comments as usize, already_posted: &already, links: &links },
    );
    let inline = selection.inline;
    let summary_only = selection.outside;
    let collapsed = selection.collapsed;
    let fix_all = (cfg.fix_links && !findings.is_empty()).then(|| {
        let prompts: Vec<String> = findings.iter().take(10).map(|f| mantis_core::fix::fix_prompt(f, &fix_ctx)).collect();
        mantis_core::fix::cursor_web_link(&format!(
            "Fix the following {} issue(s) from the MANTIS review, one at a time, verifying each first.\n\n{}",
            prompts.len(),
            prompts.join("\n\n---\n\n")
        ))
    });
    let hidden_by_feedback = state.db.count_hidden_by_feedback(review_id).await? as usize;
    let size = review.size();

    let count = state.db.count_reviews_for_pr(pr.id).await?.max(1) as u32;
    let details = format!("{}/reviews/{}", state.cfg.web_origin, review.id);
    let summary = render::render_summary(&SummaryInput {
        summary: review.summary.as_deref().unwrap_or(""),
        merge_score: MergeScore(review.merge_score.unwrap_or(3).clamp(1, 5) as u8),
        findings: &findings,
        summary_only: &summary_only,
        diagram: if cfg.include_diagram { review.diagram.as_deref() } else { None },
        review_count: count,
        reviewed_sha: &review.head_sha,
        providers: &review.providers,
        details_url: Some(&details),
        bot_handle: &state.cfg.bot_handle,
        collapsed: &collapsed,
        size: size.as_ref(),
        hidden_by_feedback,
        fix_all: fix_all.as_deref(),
    });

    if cfg.post_summary {
        let existing = match (&pr.summary_comment_id, cfg.update_existing_summary) {
            (Some(id), true) => Some(id.clone()),
            (None, true) => gh.find_issue_comment(&r, number, SUMMARY_MARKER).await?,
            _ => None,
        };
        let id = gh.upsert_issue_comment(&r, number, existing.as_deref(), &summary).await?;
        state.db.set_summary_comment_id(pr.id, &id).await?;
    }
    if !inline.is_empty() {
        let body = format!("MANTIS found {} issue(s) on lines in this diff. See the summary comment for details.", inline.len());
        let posted = gh.post_review(&r, number, &ReviewPost { commit_sha: review.head_sha.clone(), body, comments: inline }).await?;
        for (fp, cid) in posted.comment_ids {
            if let Some(f) = rows.iter().find(|f| f.fingerprint == fp && f.status == "open") {
                state.db.set_finding_comment_id(f.id, &cid).await?;
            }
        }
    }
    // Low noise: collapse our threads for findings this push fixed.
    if cfg.resolve_fixed_threads {
        let ids = state.db.resolved_comment_ids(pr.id, review_id).await?;
        match gh.resolve_comment_threads(&r, number, &ids).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(resolved = n, "resolved review threads of fixed findings"),
            Err(e) => tracing::warn!(error = %e, "could not resolve fixed review threads"),
        }
    }
    let score = review.merge_score.unwrap_or(3);
    let conclusion = if score >= 4 {
        "success"
    } else if score == 3 {
        "neutral"
    } else {
        "failure"
    };
    let check = CheckRun {
        id: None,
        name: "MANTIS review".into(),
        head_sha: review.head_sha.clone(),
        status: "completed".into(),
        conclusion: Some(conclusion.into()),
        title: format!("Merge confidence {score}/5 · {} finding(s)", findings.len()),
        summary,
        details_url: Some(details),
    };
    if let Err(e) = gh.upsert_check_run(&r, &check).await {
        tracing::warn!(error = %e, "check run not created (missing checks:write permission?)");
    }
    state.db.mark_review_posted(review_id).await
}

pub async fn sync_installation(state: &AppState, integration_id: Uuid) -> Result<()> {
    let i = state.db.get_integration(integration_id).await?;
    let app = state.github_app.as_ref().ok_or_else(|| MantisError::Integration("GitHub App is not configured".into()))?;
    let inst: i64 =
        i.external_id.as_deref().and_then(|s| s.parse().ok()).ok_or_else(|| MantisError::Invalid("no installation id".into()))?;
    let repos = app.provider(inst).list_installation_repos().await?;
    let mut seen = Vec::new();
    for r in repos {
        let row = state
            .db
            .upsert_repo(&NewRepo {
                org_id: i.org_id,
                integration_id: Some(i.id),
                provider: "github".into(),
                owner: r.owner,
                name: r.name,
                clone_url: r.clone_url,
                default_branch: r.default_branch,
                external_id: Some(r.external_id),
                private: r.private,
            })
            .await?;
        seen.push(row.id);
        // Accounts outside MANTIS_ALLOWED_ACCOUNTS are listed but not cloned or indexed.
        if row.last_indexed_sha.is_none() && crate::pipeline::limits::account_allowed(&state.cfg.limits, &row.owner) {
            jobs::enqueue_index(state, row.id, None).await?;
        }
    }
    for r in state.db.list_integration_repos(i.id).await? {
        if !seen.contains(&r.id) {
            state.db.set_repo_status(r.id, "disabled").await?;
        }
    }
    Ok(())
}

/// Reaction polling for providers that have reactions: GitHub (when the App is
/// configured) and GitLab award emoji. Bitbucket has no reactions.
pub async fn schedule_reaction_polls(state: &AppState) {
    let mut repos = Vec::new();
    if state.github_app.is_some() {
        repos.extend(state.db.repos_by_provider("github").await.unwrap_or_default());
    }
    repos.extend(state.db.repos_by_provider("gitlab").await.unwrap_or_default().into_iter().filter(|r| r.integration_id.is_some()));
    for r in repos {
        let _ = jobs::enqueue(
            state,
            &NewJob::new(jobs::POLL_REACTIONS, json!({"repo_id": r.id})).dedupe(format!("reactions:{}", r.id)).priority(-5),
        )
        .await;
    }
}

/// Reactions are not webhooks: poll 👍/👎 on posted inline comments into feedback.
pub async fn poll_reactions(state: &AppState, repo_id: Uuid) -> Result<()> {
    let repo = state.db.get_repo(repo_id).await?;
    let gh = provider_for(state, &repo).await?;
    let r = rref(&repo);
    for f in state.db.posted_findings(repo_id, 200).await? {
        let Some(cid) = &f.posted_comment_id else { continue };
        let reactions = match gh.list_reactions(&r, &ReactionTarget::ReviewComment(cid.clone())).await {
            Ok(x) => x,
            Err(MantisError::NotFound(_)) => continue,
            Err(e) => return Err(e),
        };
        let existing = state.db.list_feedback(f.id).await?;
        for re in reactions {
            let kind = match re.content.as_str() {
                "+1" => "upvote",
                "-1" => "downvote",
                _ => continue,
            };
            let dup = existing.iter().any(|e| e.external_user.as_deref() == Some(&re.user) && e.kind == kind);
            if !dup {
                state.db.add_feedback(f.id, None, Some(&re.user), kind, None).await?;
            }
        }
    }
    Ok(())
}

pub async fn reply(state: &AppState, p: jobs::ReplyPayload) -> Result<()> {
    let repo = state.db.get_repo(p.repo_id).await?;
    let gh = provider_for(state, &repo).await?;
    let r = rref(&repo);
    if let Some(cid) = p.comment_id {
        let _ = gh.add_reaction(&r, &comment_target(&repo, p.pr_number, cid), "eyes").await;
    }
    if !p.body.is_empty() {
        gh.upsert_issue_comment(&r, p.pr_number as u64, None, &p.body).await?;
    }
    Ok(())
}

pub async fn schedule_catch_up(state: &AppState) {
    let Ok(repos) = state.db.repos_by_provider("github").await else { return };
    for r in repos.into_iter().filter(|r| r.status != "disabled") {
        let _ =
            jobs::enqueue(state, &NewJob::new(jobs::CATCH_UP, json!({"repo_id": r.id})).dedupe(format!("catchup:{}", r.id)).priority(-3))
                .await;
    }
}

/// Which open PRs need a review: auto review on, drafts only when enabled,
/// and a head commit with no review yet — new PRs always, updated ones only
/// when `triggerOnUpdates`.
pub fn needs_catch_up(cfg: &mantis_core::ReviewConfig, pr: &mantis_integrations::OpenPull, reviewed_heads: Option<&[String]>) -> bool {
    if !cfg.auto_review || (pr.draft && !cfg.review_drafts) {
        return false;
    }
    match reviewed_heads {
        None => true,
        Some([]) => true,
        Some(heads) => cfg.trigger_on_updates && !heads.iter().any(|h| h == &pr.head_sha),
    }
}

/// Heads that count as reviewed for catch-up: a review that succeeded or is
/// still queued/running. Failed and cancelled attempts must not block a retry.
pub fn reviewed_heads(reviews: impl IntoIterator<Item = (String, String)>) -> Vec<String> {
    reviews.into_iter().filter(|(_, status)| matches!(status.as_str(), "succeeded" | "queued" | "running")).map(|(h, _)| h).collect()
}

pub async fn catch_up(state: &AppState, repo_id: Uuid) -> Result<()> {
    let repo = state.db.get_repo(repo_id).await?;
    let org = state.db.get_org(repo.org_id).await?;
    let cfg = review_config::effective(&[&org.settings, &repo.settings])?;
    let Some(inst) = repo_access::installation_id(state, &repo).await? else { return Ok(()) };
    let Some(app) = state.github_app.as_ref() else { return Ok(()) };
    let gh = app.provider(inst);
    let mut queued = 0;
    for pr in gh.list_open_pulls(&rref(&repo)).await? {
        let heads: Option<Vec<String>> = match state.db.find_pull_request(repo.id, pr.number as i32).await? {
            Some(row) => Some(reviewed_heads(state.db.list_reviews_for_pr(row.id).await?.into_iter().map(|r| (r.head_sha, r.status)))),
            None => None,
        };
        if needs_catch_up(&cfg, &pr, heads.as_deref()) {
            jobs::enqueue_review_by_number(state, repo.id, pr.number as i32, "catch-up", false).await?;
            queued += 1;
        }
    }
    if queued > 0 {
        tracing::info!(repo = %repo.id, queued, "catch-up: queued reviews for PRs whose webhooks were missed");
    }
    Ok(())
}

#[cfg(test)]
mod catch_up_tests {
    use super::{needs_catch_up, reviewed_heads};
    use mantis_core::ReviewConfig;
    use mantis_integrations::OpenPull;

    #[test]
    fn decides_like_the_webhook_path() {
        let cfg = ReviewConfig::default();
        let pr = |draft| OpenPull { number: 1, head_sha: "h2".into(), draft };
        assert!(needs_catch_up(&cfg, &pr(false), None), "unknown PR");
        assert!(needs_catch_up(&cfg, &pr(false), Some(&[])), "known, never reviewed");
        assert!(needs_catch_up(&cfg, &pr(false), Some(&["h1".into()])), "new head, triggerOnUpdates");
        assert!(!needs_catch_up(&cfg, &pr(false), Some(&["h1".into(), "h2".into()])), "head already reviewed");
        assert!(!needs_catch_up(&cfg, &pr(true), None), "drafts skipped by default");
        let no_updates = ReviewConfig { trigger_on_updates: false, ..ReviewConfig::default() };
        assert!(!needs_catch_up(&no_updates, &pr(false), Some(&["h1".into()])));
        let off = ReviewConfig { auto_review: false, ..ReviewConfig::default() };
        assert!(!needs_catch_up(&off, &pr(false), None));
    }

    #[test]
    fn failed_reviews_do_not_block_a_retry() {
        let cfg = ReviewConfig::default();
        let pr = OpenPull { number: 1, head_sha: "h2".into(), draft: false };
        let failed = reviewed_heads([("h2".to_string(), "failed".to_string())]);
        assert!(needs_catch_up(&cfg, &pr, Some(&failed)), "only review of this head failed");
        let cancelled = reviewed_heads([("h1".into(), "succeeded".into()), ("h2".into(), "cancelled".into())]);
        assert!(needs_catch_up(&cfg, &pr, Some(&cancelled)));
        for status in ["succeeded", "queued", "running"] {
            let heads = reviewed_heads([("h2".to_string(), status.to_string())]);
            assert!(!needs_catch_up(&cfg, &pr, Some(&heads)), "{status} counts as reviewed (no duplicates)");
        }
    }
}
