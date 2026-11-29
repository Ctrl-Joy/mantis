//! `review_pr`: prepare → orchestrate → persist.
//!
//! Preparation (fetch, ensure index, ChangeSet, config/rules/suppressions) and
//! persistence are always compiled. The orchestrator call needs the
//! `review-pipeline` feature (mantis-agents + mantis-ai).

use super::sink::DbSink;
use crate::{events, jobs, repo_access, review_config, state::AppState};
use mantis_core::{
    ChangeSet, FindingStatus, MantisError, ProgressEvent, Result, ReviewConfig, ReviewOutcome, ReviewRequest, ReviewRule, RuleId,
};
use mantis_db::{PullRequestRow, RepoRow, ReviewRow};
use mantis_git::GitRepo;
use mantis_intel::PathMatcher;
use std::path::PathBuf;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub struct Prepared {
    pub repo: RepoRow,
    pub pr: PullRequestRow,
    pub review: ReviewRow,
    pub git: Arc<GitRepo>,
    pub base: String,
    pub request: ReviewRequest,
    pub worktree: Option<PathBuf>,
    pub size: mantis_core::PrSizeReport,
}

pub async fn emit(state: &AppState, review: &ReviewRow, org: Uuid, ev: ProgressEvent) {
    state.events.publish(&events::review_channel(review.id), Some(org), "review", review.id, &ev).await;
}

/// Compute the PR change set (merge-base..head), applying ignore patterns.
pub fn change_set(git: &GitRepo, base_sha: &str, head_sha: &str, ignore: &[String]) -> Result<ChangeSet> {
    Ok(change_set_counted(git, base_sha, head_sha, ignore)?.0)
}

/// Changes to review plus how many changed files were left out: `ignore`
/// patterns and paths marked `linguist-generated` in `.gitattributes` at head.
pub fn change_set_counted(git: &GitRepo, base_sha: &str, head_sha: &str, ignore: &[String]) -> Result<(ChangeSet, u32)> {
    let base = git.merge_base(base_sha, head_sha).unwrap_or_else(|_| base_sha.to_string());
    let mut cs = git.diff(&base, head_sha)?;
    let generated = match git.read_file(head_sha, ".gitattributes") {
        Ok(Some(bytes)) => mantis_intel::pr_size::LinguistGenerated::parse(&String::from_utf8_lossy(&bytes)),
        _ => mantis_intel::pr_size::LinguistGenerated::parse(""),
    };
    let before = cs.files.len();
    if !ignore.is_empty() || !generated.is_empty() {
        let m = PathMatcher::new(ignore);
        cs.files.retain(|f| !m.is_match(&f.path) && !generated.is_generated(&f.path));
    }
    let excluded = (before - cs.files.len()) as u32;
    Ok((cs, excluded))
}

pub async fn prepare(state: &AppState, review_id: Uuid, cancel: &CancellationToken) -> Result<Prepared> {
    let review = state.db.get_review(review_id).await?;
    let pr = state.db.get_pull_request(review.pr_id).await?;
    let repo = state.db.get_repo(review.repo_id).await?;
    let org = state.db.get_org(repo.org_id).await?;
    emit(
        state,
        &review,
        org.id,
        ProgressEvent::Stage { stage: "prepare".into(), message: "Fetching repository and checking index".into() },
    )
    .await;

    // Ensure the base index is current (incremental; no-op when up to date).
    super::index::run(state, repo.id, None, cancel).await?;
    let repo = state.db.get_repo(repo.id).await?;
    // Bitbucket fork PRs: the head commit lives in the fork (manual reviews and
    // retries reach this without the webhook path's fetch).
    if let repo_access::HeadAvailability::Moved { current } =
        repo_access::ensure_head_available(state, &repo, pr.number, &review.head_sha).await?
    {
        // The fork was force-pushed: this commit is gone. Review the PR's current head instead.
        let msg = format!("superseded: the pull request moved from {} to {current}", review.head_sha);
        state.db.set_review_status(review.id, "cancelled", Some(&msg)).await?;
        crate::jobs::enqueue_review_by_number(state, repo.id, pr.number, "superseded", false).await?;
        tracing::info!(review = %review.id, %msg);
        return Err(MantisError::Cancelled);
    }
    let git = Arc::new(repo_access::open_repo(state, &repo)?);

    // Config: defaults → org → repo settings → mantis.json at head.
    let db_cfg: ReviewConfig = review_config::effective(&[&org.settings, &repo.settings])?;
    let overlay = mantis_intel::load_repo_config(&git, &review.head_sha)?;
    let (config, file_rules) = match &overlay {
        Some(v) => {
            let (c, warnings) = mantis_intel::merge_config(&db_cfg, v);
            for w in warnings {
                tracing::warn!(review = %review.id, "mantis.json: {w}");
            }
            (c, mantis_intel::parse_config_rules(v))
        }
        None => (db_cfg.clone(), vec![]),
    };

    let (changes, excluded) = change_set_counted(&git, &review.base_sha, &review.head_sha, &config.ignore_patterns)?;
    let base = changes.base_sha.clone();
    // PR size report (Graphite-style small-PR nudge), stored with the review.
    let parsed = state.db.load_parsed_files(repo.id).await?;
    let size = mantis_intel::pr_size::analyze(&changes, excluded, &parsed, config.large_pr_lines, config.large_pr_files);
    state.db.set_review_size(review.id, &size).await?;
    state
        .db
        .set_pr_diff_stats(
            pr.id,
            changes.files.iter().map(|f| f.additions as i32).sum(),
            changes.files.iter().map(|f| f.deletions as i32).sum(),
            changes.files.len() as i32,
        )
        .await?;

    // Rules: DB (repo + org) + DB-config strings + mantis.json rules + instruction files.
    let mut rules: Vec<ReviewRule> = Vec::new();
    for r in state.db.enabled_rules_for_repo(repo.org_id, repo.id).await? {
        rules.push(r.into_rule()?);
    }
    for (i, text) in db_cfg.rules.iter().enumerate() {
        rules.push(ReviewRule {
            id: RuleId(Uuid::new_v5(&repo.id, format!("settings-rule:{i}:{text}").as_bytes())),
            text: text.clone(),
            scope: vec![],
            severity: mantis_core::Severity::Medium,
            enabled: true,
            origin: "user".into(),
        });
    }
    rules.extend(file_rules);
    let (g, head) = (git.clone(), review.head_sha.clone());
    let instructions = tokio::task::spawn_blocking(move || mantis_intel::discover_instruction_files(&g, &head))
        .await
        .map_err(|e| MantisError::Internal(e.to_string()))??;
    for (path, content) in instructions {
        let text: String = content.chars().take(4000).collect();
        rules.push(ReviewRule {
            id: RuleId(Uuid::new_v5(&repo.id, format!("instruction:{path}").as_bytes())),
            text: format!("Follow the repository instructions in {path}:\n{text}"),
            scope: vec![],
            severity: mantis_core::Severity::Low,
            enabled: true,
            origin: "instruction_file".into(),
        });
    }

    let request = ReviewRequest {
        changes,
        title: pr.title.clone(),
        description: pr.body.clone(),
        author: pr.author.clone(),
        previous_fingerprints: state.db.open_fingerprints(pr.id).await?,
        suppressed_categories: state.db.suppressed_categories(repo.id).await?,
        tuning: state.db.feedback_tuning(repo.id).await?,
        config,
        rules,
    };

    // Head checkout for the sandbox (only when runtime validation can actually run).
    let worktree = if request.config.runtime_validation && state.docker_available().await {
        let dest = state.cfg.worktrees_dir().join(review.id.to_string());
        let _ = std::fs::remove_dir_all(&dest);
        let (g, head, d) = (git.clone(), review.head_sha.clone(), dest.clone());
        tokio::task::spawn_blocking(move || g.export_tree(&head, &d)).await.map_err(|e| MantisError::Internal(e.to_string()))??;
        Some(dest)
    } else {
        None
    };
    Ok(Prepared { repo, pr, review, git, base, request, worktree, size })
}

/// Persist an outcome: findings (rejected kept with status `rejected`), resolution of
/// previous fingerprints, the review row, then enqueue posting for SCM-backed repos.
/// `analyzed` is false for a skipped review: it saw no code, so earlier findings
/// must not be marked resolved by it.
pub async fn persist(state: &AppState, p: &Prepared, outcome: &ReviewOutcome, providers: &[String], analyzed: bool) -> Result<()> {
    let mut all = outcome.findings.clone();
    for f in &outcome.rejected {
        let mut f = f.clone();
        f.status = FindingStatus::Rejected;
        all.push(f);
    }
    for f in all.iter_mut().filter(|f| f.status != FindingStatus::Rejected) {
        f.status = FindingStatus::Open;
    }
    state.db.insert_findings(p.review.id, p.pr.id, p.repo.id, &all).await?;
    if analyzed {
        let present: Vec<String> = outcome.findings.iter().map(|f| f.fingerprint.clone()).collect();
        state.db.resolve_missing_fingerprints(p.pr.id, p.review.id, &present).await?;
    }
    state.db.complete_review(p.review.id, outcome, providers).await?;
    if repo_access::can_post(state, &p.repo) && p.pr.number > 0 {
        jobs::enqueue_post(state, p.review.id).await?;
    }
    Ok(())
}

/// Full review job. Marks the review failed on error.
pub async fn run(state: &AppState, review_id: Uuid, cancel: CancellationToken) -> Result<()> {
    let review = state.db.get_review(review_id).await?;
    if !state.db.mark_review_running(review_id).await? {
        return Ok(()); // cancelled or already finished
    }
    let repo = state.db.get_repo(review.repo_id).await?;
    let res = run_inner(state, review_id, cancel.clone()).await;
    match &res {
        Ok(summary) => emit(state, &review, repo.org_id, ProgressEvent::Completed { summary: summary.clone() }).await,
        Err(e) => {
            let cancelled = matches!(e, MantisError::Cancelled) || cancel.is_cancelled();
            let status = if cancelled { "cancelled" } else { "failed" };
            // A superseded review already stored its status and reason.
            if !(cancelled && state.db.review_status(review_id).await? == "cancelled") {
                state.db.set_review_status(review_id, status, Some(&e.to_string())).await?;
            }
            emit(state, &review, repo.org_id, ProgressEvent::Failed { error: e.to_string() }).await;
        }
    }
    let wt = state.cfg.worktrees_dir().join(review_id.to_string());
    if wt.exists() {
        let _ = tokio::fs::remove_dir_all(wt).await;
    }
    res.map(|_| ())
}

async fn run_inner(state: &AppState, review_id: Uuid, cancel: CancellationToken) -> Result<String> {
    // Usage limits (public servers): stop before fetching code or calling a model,
    // and say why on the pull request.
    if let Some(reason) = skip_for_limits(state, review_id).await? {
        return Ok(reason);
    }
    let p = prepare(state, review_id, &cancel).await?;
    if cancel.is_cancelled() {
        return Err(MantisError::Cancelled);
    }
    // Bugbot-style: above the configured size, skip the review and ask for a split.
    let limit = p.request.config.skip_review_above_lines;
    if limit > 0 && p.size.lines > limit {
        let outcome = ReviewOutcome {
            summary: format!(
                "Review skipped: this pull request changes {} lines, above this repository's limit of {limit}. \
                 Split it into smaller pull requests (see the suggested split) and MANTIS will review each one.",
                p.size.lines
            ),
            file_summaries: vec![],
            merge_score: mantis_core::MergeScore(3),
            diagram: None,
            findings: vec![],
            rejected: vec![],
            stats: Default::default(),
        };
        persist(state, &p, &outcome, &["skipped:too-large".to_string()], false).await?;
        return Ok(outcome.summary);
    }
    let sink = Arc::new(DbSink { state: state.clone(), review_id, org_id: p.repo.org_id });
    let (outcome, providers) = orchestrate(state, &p, sink, cancel).await?;
    persist(state, &p, &outcome, &providers, true).await?;
    Ok(outcome.summary.clone())
}

async fn skip_for_limits(state: &AppState, review_id: Uuid) -> Result<Option<String>> {
    let review = state.db.get_review(review_id).await?;
    let repo = state.db.get_repo(review.repo_id).await?;
    let Some(reason) = super::limits::check(state, &repo, review_id).await? else { return Ok(None) };
    let outcome = ReviewOutcome {
        summary: reason.clone(),
        file_summaries: vec![],
        merge_score: mantis_core::MergeScore(3),
        diagram: None,
        findings: vec![],
        rejected: vec![],
        stats: Default::default(),
    };
    state.db.complete_review(review_id, &outcome, &["skipped:limit".to_string()]).await?;
    let pr = state.db.get_pull_request(review.pr_id).await?;
    if repo_access::can_post(state, &repo) && pr.number > 0 {
        jobs::enqueue_post(state, review_id).await?;
    }
    Ok(Some(reason))
}

#[cfg(feature = "review-pipeline")]
async fn orchestrate(state: &AppState, p: &Prepared, sink: Arc<DbSink>, cancel: CancellationToken) -> Result<(ReviewOutcome, Vec<String>)> {
    use super::sink::RecordingExecutor;
    use mantis_core::{RepoId, TestExecutor};
    let base_files = state.db.load_parsed_files(p.repo.id).await?;
    let search: Arc<dyn mantis_intel::SearchBackend> = Arc::new(crate::search::HybridSearchBackend(state.search.clone()));
    let (git, base, head, changes, repo_id) =
        (p.git.clone(), p.base.clone(), p.review.head_sha.clone(), p.request.changes.clone(), RepoId(p.repo.id));
    let ctx = tokio::task::spawn_blocking(move || -> Result<_> {
        let graph = mantis_intel::CodeGraph::build(&base_files);
        let instructions = mantis_intel::discover_instruction_files(&git, &head).unwrap_or_default();
        let paths: Vec<String> = git.list_files(&head)?.into_iter().map(|e| e.path).collect();
        let hints = mantis_intel::detect_test_commands(&paths, |p| {
            git.read_file(&head, p).ok().flatten().map(|b| String::from_utf8_lossy(&b).into_owned())
        });
        let readme = super::read_readme(&git, &head);
        let knowledge = mantis_intel::build_repo_knowledge(&graph, &base_files, &instructions, &hints, readme.as_deref());
        mantis_intel::RepoCodeContext::new(repo_id, git, base, head, base_files, &changes, search, knowledge)
    })
    .await
    .map_err(|e| MantisError::Internal(e.to_string()))??;

    let router = crate::ai::router(state);
    let executor: Option<Arc<dyn TestExecutor>> = match (&state.sandbox, &p.worktree) {
        (Some(sb), Some(_)) => {
            Some(Arc::new(RecordingExecutor { inner: sb.clone(), state: state.clone(), review_id: p.review.id, repo_id: p.repo.id }))
        }
        _ => None,
    };
    let orch = mantis_agents::Orchestrator::new(router.clone(), executor, mantis_agents::OrchestratorConfig::default());
    let report = orch.run_detailed(Arc::new(ctx), Arc::new(p.request.clone()), sink, cancel, p.worktree.clone()).await?;
    if report.cancelled {
        return Err(MantisError::Cancelled);
    }
    let outcome = report.outcome;
    let mut providers: Vec<String> = report.providers;
    providers.extend(outcome.findings.iter().filter_map(|f| f.provider.clone()));
    if report.is_mock && !providers.iter().any(|p| p.starts_with("mock:")) {
        providers.push("mock:deterministic".into());
    }
    providers.sort();
    providers.dedup();
    Ok((outcome, providers))
}

#[cfg(not(feature = "review-pipeline"))]
async fn orchestrate(
    _state: &AppState,
    _p: &Prepared,
    _sink: Arc<DbSink>,
    _cancel: CancellationToken,
) -> Result<(ReviewOutcome, Vec<String>)> {
    // TODO(review-pipeline): enabled once mantis-agents compiles; see the cfg'd function above
    // for the wired call site. Never fabricate a review outcome here.
    Err(MantisError::Internal("review engine not built into this binary (build mantis-server with --features review-pipeline)".into()))
}
