//! `mantis [serve|worker|all-in-one|migrate]` (also accepts `--worker`, `--all-in-one`, ...).

use anyhow::Context;
use mantis_server::{config::AppConfig, state::AppState};
use tokio_util::sync::CancellationToken;

#[derive(Debug, PartialEq)]
enum Cmd {
    Serve,
    Worker,
    AllInOne,
    Migrate,
}

fn parse_args() -> anyhow::Result<Cmd> {
    let mut cmd = Cmd::Serve;
    for a in std::env::args().skip(1) {
        cmd = match a.trim_start_matches("--") {
            "serve" => Cmd::Serve,
            "worker" => Cmd::Worker,
            "all-in-one" => Cmd::AllInOne,
            "migrate" => Cmd::Migrate,
            "help" | "h" | "-h" => {
                println!("usage: mantis [serve|worker|all-in-one|migrate]\n  serve       API + webhooks + SSE (default)\n  worker      job runner\n  all-in-one  both in one process\n  migrate     apply database migrations and exit");
                std::process::exit(0);
            }
            other => anyhow::bail!("unknown argument '{other}' (try --help)"),
        };
    }
    Ok(cmd)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    let cmd = parse_args()?;
    let cfg = AppConfig::from_env()?;
    mantis_server::init_tracing(cfg.log_format);
    let state = AppState::build(cfg).await.context("initialising (is Postgres running? check DATABASE_URL)")?;
    state.db.migrate().await?;
    if cmd == Cmd::Migrate {
        tracing::info!("migrations applied");
        return Ok(());
    }
    let shutdown = CancellationToken::new();
    {
        let sd = shutdown.clone();
        tokio::spawn(async move {
            let ctrl_c = tokio::signal::ctrl_c();
            #[cfg(unix)]
            {
                let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal");
                tokio::select! { _ = ctrl_c => {}, _ = term.recv() => {} }
            }
            #[cfg(not(unix))]
            let _ = ctrl_c.await;
            tracing::info!("shutdown requested");
            sd.cancel();
        });
    }
    let worker = matches!(cmd, Cmd::Worker | Cmd::AllInOne)
        .then(|| tokio::spawn(mantis_server::workers::run(state.clone(), shutdown.clone())));
    if matches!(cmd, Cmd::Serve | Cmd::AllInOne) {
        let listener = tokio::net::TcpListener::bind(state.cfg.bind).await.with_context(|| format!("binding {}", state.cfg.bind))?;
        tracing::info!(addr = %state.cfg.bind, mode = ?cmd, review_engine = cfg!(feature = "review-pipeline"), "MANTIS listening");
        let sd = shutdown.clone();
        axum::serve(listener, mantis_server::app(state.clone())).with_graceful_shutdown(async move { sd.cancelled().await }).await?;
    }
    if let Some(w) = worker {
        w.await?;
    }
    Ok(())
}
