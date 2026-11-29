//! Test database provisioning (feature `testing`).
//!
//! [`database_url`] returns `MANTIS_TEST_DATABASE_URL` when it is set (CI
//! service containers, a local Postgres). Otherwise it starts one
//! `pgvector/pgvector:pg16` container per test binary with Testcontainers and
//! returns its URL, so `cargo test` needs nothing but Docker and every run
//! starts from an empty database.
//!
//! The container is removed when the test binary exits. Containers left behind
//! by a run that was killed are labelled with their owner's PID and swept at
//! the next start.

use std::process::Command;
use std::sync::OnceLock;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::{runners::AsyncRunner, ImageExt};
use tokio::sync::OnceCell;

const IMAGE: &str = "pgvector/pgvector";
const TAG: &str = "pg16";
const OWNER_LABEL: &str = "dev.mantis.test-owner-pid";

static URL: OnceCell<String> = OnceCell::const_new();
static CONTAINER_ID: OnceLock<String> = OnceLock::new();

#[dtor::dtor(unsafe)]
fn remove_container() {
    if let Some(id) = CONTAINER_ID.get() {
        let _ = Command::new("docker").args(["rm", "-f", "-v", id]).output();
    }
}

/// Remove containers whose owning test process no longer exists.
fn sweep_orphans() {
    let Ok(out) = Command::new("docker")
        .args([
            "ps",
            "-a",
            "--filter",
            &format!("label={OWNER_LABEL}"),
            "--format",
            &format!("{{{{.ID}}}} {{{{.Label \"{OWNER_LABEL}\"}}}}"),
        ])
        .output()
    else {
        return;
    };
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let mut it = line.split_whitespace();
        let (Some(id), Some(pid)) = (it.next(), it.next()) else { continue };
        if !std::path::Path::new(&format!("/proc/{pid}")).exists() {
            let _ = Command::new("docker").args(["rm", "-f", "-v", id]).output();
        }
    }
}

async fn start() -> String {
    sweep_orphans();
    let container = Postgres::default()
        .with_name(IMAGE)
        .with_tag(TAG)
        .with_label(OWNER_LABEL, std::process::id().to_string())
        .start()
        .await
        .expect("start pgvector test container (is Docker running? or set MANTIS_TEST_DATABASE_URL)");
    let host = container.get_host().await.expect("container host");
    let port = container.get_host_port_ipv4(5432).await.expect("container port");
    let _ = CONTAINER_ID.set(container.id().to_string());
    // Keep the container for the life of the process; the destructor above removes it.
    std::mem::forget(container);
    format!("postgres://postgres:postgres@{host}:{port}/postgres")
}

/// URL of the database integration tests should use (see module docs).
pub async fn database_url() -> String {
    if let Some(url) = std::env::var("MANTIS_TEST_DATABASE_URL").ok().filter(|u| !u.is_empty()) {
        return url;
    }
    URL.get_or_init(start).await.clone()
}
