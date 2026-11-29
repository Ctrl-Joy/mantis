//! `index_repo`: incremental (or full) indexing of a repository's default branch.
//!
//! plan → parse changed files (parallel, `spawn_blocking`) → resolve imports over
//! the full file set → persist files / chunks → rebuild the symbol graph from all
//! parsed files → stats. Progress goes to `mantis:index:<repo>`.

use super::resolve_branch;
use crate::{events, repo_access, state::AppState};
use mantis_core::{MantisError, ParsedFile, ProgressEvent, Result};
use mantis_db::{index::FileInput, repos::IndexRunCounts, NewChunk};
use mantis_intel::{CodeGraph, IndexLimits, PreviousIndex};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct IndexResult {
    pub sha: String,
    pub mode: String,
    pub counts: IndexRunCounts,
    pub skipped_unchanged: bool,
}

async fn progress(state: &AppState, org: Uuid, repo: Uuid, ev: ProgressEvent) {
    state.events.publish(&events::index_channel(repo), Some(org), "index", repo, &ev).await;
}

/// Index the default-branch head. `mode`: "full" | "incremental" | None (auto).
/// Returns early (no run row) when the head is already indexed and mode is not full.
pub async fn run(state: &AppState, repo_id: Uuid, mode: Option<&str>, cancel: &CancellationToken) -> Result<IndexResult> {
    let repo = state.db.get_repo(repo_id).await?;
    let org = repo.org_id;
    progress(state, org, repo_id, ProgressEvent::Stage { stage: "fetch".into(), message: "Fetching repository".into() }).await;
    let git = repo_access::sync_repo(state, &repo).await?;
    let sha = match resolve_branch(&git, &repo.default_branch) {
        Ok(s) => s,
        Err(_) => {
            let b = git.default_branch()?;
            state.db.set_repo_default_branch(repo_id, &b).await?;
            resolve_branch(&git, &b)?
        }
    };
    let full = mode == Some("full") || repo.last_indexed_sha.is_none();
    if !full && repo.last_indexed_sha.as_deref() == Some(sha.as_str()) && repo.status == "ready" {
        return Ok(IndexResult { sha, mode: "incremental".into(), counts: IndexRunCounts::default(), skipped_unchanged: true });
    }
    let mode_s = if full { "full" } else { "incremental" };
    let run = state.db.create_index_run(repo_id, &sha, repo.last_indexed_sha.as_deref(), mode_s).await?;
    state.db.set_repo_status(repo_id, "indexing").await?;

    let result = index_inner(state, &repo, git, &sha, full, run.id, cancel).await;
    match result {
        Ok(counts) => {
            state.db.finish_index_run(run.id, &counts, None).await?;
            progress(
                state,
                org,
                repo_id,
                ProgressEvent::Completed {
                    summary: format!("Indexed {} files, {} symbols, {} edges", counts.files_total, counts.symbols, counts.edges),
                },
            )
            .await;
            Ok(IndexResult { sha, mode: mode_s.into(), counts, skipped_unchanged: false })
        }
        Err(e) => {
            let msg = e.to_string();
            state.db.finish_index_run(run.id, &IndexRunCounts::default(), Some(&msg)).await?;
            // A failed incremental run leaves the previous index usable.
            let status = if repo.last_indexed_sha.is_some() { "ready" } else { "failed" };
            state.db.set_repo_status(repo_id, status).await?;
            progress(state, org, repo_id, ProgressEvent::Failed { error: msg }).await;
            Err(e)
        }
    }
}

async fn index_inner(
    state: &AppState,
    repo: &mantis_db::RepoRow,
    git: mantis_git::GitRepo,
    sha: &str,
    full: bool,
    run_id: Uuid,
    cancel: &CancellationToken,
) -> Result<IndexRunCounts> {
    let repo_id = repo.id;
    let org = repo.org_id;
    if full {
        state.db.clear_index(repo_id).await?;
    }
    let prev = if full {
        None
    } else {
        Some(PreviousIndex { sha: repo.last_indexed_sha.clone().unwrap_or_default(), file_hashes: state.db.file_hashes(repo_id).await? })
    };

    progress(state, org, repo_id, ProgressEvent::Stage { stage: "plan".into(), message: "Planning index".into() }).await;
    let git = Arc::new(git);
    let (g, s) = (git.clone(), sha.to_string());
    let (plan, sizes) = tokio::task::spawn_blocking(move || -> Result<_> {
        let plan = mantis_intel::plan(&g, &s, prev.as_ref(), &IndexLimits::default())?;
        let sizes: HashMap<String, u64> = g.list_files(&s)?.into_iter().map(|e| (e.path, e.size)).collect();
        Ok((plan, sizes))
    })
    .await
    .map_err(|e| MantisError::Internal(format!("index plan task: {e}")))??;

    let mut counts = IndexRunCounts {
        files_total: (plan.to_parse.len() + plan.unchanged.len()) as i32,
        files_skipped: plan.skipped.len() as i32,
        ..Default::default()
    };
    state.db.update_index_run_progress(run_id, &counts).await?;
    progress(
        state,
        org,
        repo_id,
        ProgressEvent::Stage {
            stage: "parse".into(),
            message: format!("Parsing {} files ({} unchanged, {} removed)", plan.to_parse.len(), plan.unchanged.len(), plan.removed.len()),
        },
    )
    .await;

    // Parse in a blocking task; a ticker publishes progress meanwhile.
    let done = Arc::new(AtomicUsize::new(0));
    let total = plan.to_parse.len();
    let ticker = {
        let (state, done, cancel) = (state.clone(), done.clone(), cancel.clone());
        tokio::spawn(async move {
            let mut last = usize::MAX;
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(std::time::Duration::from_millis(500)) => {}
                    _ = cancel.cancelled() => break,
                }
                let d = done.load(Ordering::Relaxed);
                if d != last {
                    last = d;
                    progress(&state, org, repo_id, ProgressEvent::Progress { done: d as u64, total: total as u64 }).await;
                }
                if d >= total {
                    break;
                }
            }
        })
    };
    let (g, s, paths, d) = (git.clone(), sha.to_string(), plan.to_parse.clone(), done.clone());
    let parsed = tokio::task::spawn_blocking(move || {
        mantis_intel::parse_files(&g, &s, &paths, &|n, _| {
            d.store(n, Ordering::Relaxed);
        })
    })
    .await
    .map_err(|e| MantisError::Internal(format!("parse task: {e}")));
    ticker.abort();
    let parsed = parsed??;
    if cancel.is_cancelled() {
        return Err(MantisError::Cancelled);
    }

    // Full file set = unchanged (from DB) + freshly parsed; resolve imports across all.
    let removed: HashSet<&str> = plan.removed.iter().map(String::as_str).collect();
    let fresh: HashSet<String> = parsed.iter().map(|(p, _)| p.path.clone()).collect();
    let mut all: Vec<ParsedFile> = if full {
        vec![]
    } else {
        state
            .db
            .load_parsed_files(repo_id)
            .await?
            .into_iter()
            .filter(|f| !removed.contains(f.path.as_str()) && !fresh.contains(&f.path))
            .collect()
    };
    let before: HashMap<String, ParsedFile> = all.iter().map(|f| (f.path.clone(), f.clone())).collect();
    let mut sources: HashMap<String, String> = HashMap::new();
    for (p, src) in parsed {
        sources.insert(p.path.clone(), src);
        all.push(p);
    }
    let all_paths: HashSet<String> = sizes.keys().cloned().collect();
    let (all, chunks) = tokio::task::spawn_blocking(move || {
        let mut all = all;
        mantis_intel::resolve_imports(&mut all, &all_paths);
        let mut chunks = Vec::new();
        for f in &all {
            if let Some(src) = sources.get(&f.path) {
                chunks.extend(mantis_intel::chunk_file(f, src).into_iter().map(|c| NewChunk {
                    path: c.path,
                    start_line: c.start_line,
                    end_line: c.end_line,
                    symbol_key: c.symbol_key,
                    content: c.content,
                }));
            }
        }
        (all, chunks)
    })
    .await
    .map_err(|e| MantisError::Internal(format!("resolve task: {e}")))?;

    progress(state, org, repo_id, ProgressEvent::Stage { stage: "persist".into(), message: "Saving index".into() }).await;
    // Upsert files that are new or whose parsed form changed (e.g. import resolution).
    let changed: Vec<FileInput> = all
        .iter()
        .filter(|f| before.get(&f.path) != Some(*f))
        .map(|f| FileInput { parsed: f.clone(), size_bytes: sizes.get(&f.path).copied().unwrap_or(0), summary: None })
        .collect();
    state.db.upsert_files(repo_id, &changed).await?;
    state.db.delete_files(repo_id, &plan.removed).await?;
    let mut chunk_paths: Vec<String> = fresh.iter().cloned().collect();
    chunk_paths.extend(plan.removed.iter().cloned());
    state.db.replace_chunks(repo_id, &chunk_paths, &chunks).await?;
    // Derived full-text index (Tantivy). Postgres already holds the chunks, so a
    // failure here only degrades search until the next run or an on-demand rebuild.
    if let Err(e) = state.search.sync_paths(repo_id, &chunk_paths, &chunks, full).await {
        tracing::warn!(%repo_id, error = %e, "search index update failed");
    }

    progress(state, org, repo_id, ProgressEvent::Stage { stage: "graph".into(), message: "Building code graph".into() }).await;
    let (symbols, edges, all, gstats) = tokio::task::spawn_blocking(move || {
        let graph = CodeGraph::build(&all);
        let symbols: Vec<_> = all.iter().flat_map(|f| f.symbols.iter().cloned()).collect();
        let edges = graph.edges();
        let stats = serde_json::to_value(graph.stats()).unwrap_or(json!({}));
        (symbols, edges, all, stats)
    })
    .await
    .map_err(|e| MantisError::Internal(format!("graph task: {e}")))?;
    state.db.replace_graph(repo_id, &symbols, &edges).await?;

    counts.files_parsed = fresh.len() as i32;
    counts.symbols = symbols.len() as i32;
    counts.edges = edges.len() as i32;
    let mut langs: HashMap<&str, u32> = HashMap::new();
    for f in &all {
        *langs.entry(f.language.as_str()).or_default() += 1;
    }
    progress(state, org, repo_id, ProgressEvent::Stage { stage: "embed".into(), message: "Embedding code for semantic search".into() })
        .await;
    let embeddings = state.search.embed_pending(repo_id).await;
    let chunks_total = state.db.count_chunks(repo_id).await?;
    let stats = json!({
        "files": all.len(),
        "symbols": symbols.len(),
        "edges": edges.len(),
        "chunks": chunks_total,
        "languages": langs,
        "parse_errors": all.iter().map(|f| f.parse_errors as u64).sum::<u64>(),
        "lines": all.iter().map(|f| f.line_count as u64).sum::<u64>(),
        "skipped": plan.skipped.len(),
        "graph": gstats,
        "embeddings": embeddings,
    });
    state.db.mark_repo_indexed(repo_id, sha, &stats).await?;
    Ok(counts)
}
