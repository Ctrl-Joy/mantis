//! Job runner: claims jobs (FOR UPDATE SKIP LOCKED) up to
//! `MANTIS_WORKER_CONCURRENCY`, heartbeats them (a cancelled job cancels its
//! token), reaps stale locks, retries with backoff, and shuts down gracefully.

mod autofix;
mod github;

use crate::{jobs, pipeline, state::AppState};
use mantis_core::{MantisError, Result};
use mantis_db::{jobs::Backoff, Job};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

pub async fn run(state: AppState, shutdown: CancellationToken) {
    let worker_id = format!("{}-{}", hostname(), &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let concurrency = state.cfg.worker_concurrency;
    let sem = Arc::new(Semaphore::new(concurrency));
    let kinds: Vec<String> = jobs::ALL_KINDS.iter().map(|s| s.to_string()).collect();
    tracing::info!(worker_id, concurrency, "worker started");

    let maint = tokio::spawn(maintenance(state.clone(), shutdown.clone()));
    // Enqueue notifications (Redis pub/sub, or in-process in all-in-one mode).
    let (mut wake, _) = state.events.subscribe(vec![jobs::WAKE_CHANNEL.to_string()]).await;
    loop {
        if shutdown.is_cancelled() {
            break;
        }
        let free = sem.available_permits();
        if free == 0 {
            tokio::select! {
                _ = shutdown.cancelled() => break,
                p = sem.clone().acquire_owned() => drop(p),
            }
            continue;
        }
        let claimed = match state.db.claim(&worker_id, &kinds, free as i64).await {
            Ok(j) => j,
            Err(e) => {
                tracing::warn!(error = %e, "claim failed");
                vec![]
            }
        };
        if claimed.is_empty() {
            tokio::select! {
                _ = shutdown.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_millis(state.cfg.job_poll_ms)) => {}
                Some(_) = wake.recv() => {
                    // Coalesce a burst of enqueues into one claim round.
                    while wake.try_recv().is_ok() {}
                }
            }
            continue;
        }
        for job in claimed {
            let permit = sem.clone().acquire_owned().await.expect("semaphore open");
            let (state, wid, sd) = (state.clone(), worker_id.clone(), shutdown.clone());
            tokio::spawn(async move {
                execute(&state, &wid, job, sd).await;
                drop(permit);
            });
        }
    }
    tracing::info!("worker draining in-flight jobs");
    let _ = tokio::time::timeout(Duration::from_secs(60), sem.acquire_many(concurrency as u32)).await;
    maint.abort();
    tracing::info!("worker stopped");
}

fn hostname() -> String {
    std::env::var("HOSTNAME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "worker".into())
}

async fn maintenance(state: AppState, shutdown: CancellationToken) {
    let mut tick = tokio::time::interval(Duration::from_secs(60));
    let mut n: u64 = 0;
    loop {
        tokio::select! { _ = shutdown.cancelled() => break, _ = tick.tick() => {} }
        match state.db.reap_stale(Duration::from_secs(state.cfg.stale_lock_secs)).await {
            Ok(k) if k > 0 => tracing::warn!(reaped = k, "requeued jobs with stale locks"),
            Err(e) => tracing::warn!(error = %e, "reap failed"),
            _ => {}
        }
        // Every 5 minutes (and right after start): review open PRs whose head was
        // never reviewed — webhooks can be lost while the host sleeps or restarts.
        if n.is_multiple_of(5) && state.github_app.is_some() {
            github::schedule_catch_up(&state).await;
        }
        if n.is_multiple_of(15) {
            let _ = state.db.purge_expired_sessions().await;
            github::schedule_reaction_polls(&state).await;
        }
        n += 1;
    }
}

async fn execute(state: &AppState, worker_id: &str, job: Job, shutdown: CancellationToken) {
    let cancel = shutdown.child_token();
    // Heartbeat: keep the lock fresh; a cancelled job cancels the token.
    let hb = {
        let (state, id, wid, cancel) = (state.clone(), job.id, worker_id.to_string(), cancel.clone());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(10)).await;
                match state.db.heartbeat(id, &wid).await.as_deref() {
                    Ok("cancelled") => {
                        cancel.cancel();
                        break;
                    }
                    Ok("running") => {}
                    _ => break,
                }
            }
        })
    };
    let span = tracing::info_span!("job", id = %job.id, kind = %job.kind, attempt = job.attempts);
    let _e = span.enter();
    tracing::info!("job started");
    let res = dispatch(state, &job, cancel.clone()).await;
    hb.abort();
    match res {
        Ok(()) => {
            if let Err(e) = state.db.complete(job.id).await {
                tracing::error!(error = %e, "complete failed");
            }
            tracing::info!("job succeeded");
        }
        Err(MantisError::Cancelled) => tracing::info!("job cancelled"),
        Err(e) => {
            let retryable = e.is_retryable() || matches!(e, MantisError::Git(_) | MantisError::Integration(_) | MantisError::Database(_));
            let status = state.db.fail(job.id, &e.to_string(), retryable, Backoff::default()).await.unwrap_or_default();
            tracing::warn!(error = %e, status, "job failed");
        }
    }
}

async fn dispatch(state: &AppState, job: &Job, cancel: CancellationToken) -> Result<()> {
    fn payload<T: serde::de::DeserializeOwned>(job: &Job) -> Result<T> {
        serde_json::from_value(job.payload.clone()).map_err(|e| MantisError::Invalid(format!("bad {} payload: {e}", job.kind)))
    }
    match job.kind.as_str() {
        jobs::INDEX_REPO => {
            let p: jobs::IndexPayload = payload(job)?;
            let r = pipeline::index::run(state, p.repo_id, p.mode.as_deref(), &cancel).await?;
            if !r.skipped_unchanged {
                jobs::enqueue_knowledge(state, p.repo_id).await?;
            }
            Ok(())
        }
        jobs::REVIEW_PR => {
            if job.payload.get("review_id").is_some() {
                let p: jobs::ReviewPayload = payload(job)?;
                pipeline::review::run(state, p.review_id, cancel).await
            } else {
                let p: jobs::ReviewByNumberPayload = payload(job)?;
                github::review_by_number(state, p, cancel).await
            }
        }
        jobs::POST_REVIEW => github::post_review(state, payload::<jobs::PostPayload>(job)?.review_id).await,
        jobs::SYNC_INSTALLATION => github::sync_installation(state, payload::<jobs::SyncInstallationPayload>(job)?.integration_id).await,
        jobs::REBUILD_KNOWLEDGE => pipeline::knowledge::rebuild(state, payload::<jobs::RepoPayload>(job)?.repo_id).await.map(|_| ()),
        jobs::POLL_REACTIONS => github::poll_reactions(state, payload::<jobs::RepoPayload>(job)?.repo_id).await,
        jobs::REPLY_COMMAND => github::reply(state, payload(job)?).await,
        jobs::ANSWER_QUESTION => crate::chat::answer_on_pull_request(state, payload(job)?).await,
        jobs::AUTOFIX => autofix::run(state, payload(job)?).await,
        jobs::CATCH_UP => github::catch_up(state, payload::<jobs::RepoPayload>(job)?.repo_id).await,
        other => Err(MantisError::Invalid(format!("unknown job kind '{other}'"))),
    }
}
