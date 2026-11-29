//! Docker-backed sandbox tests. They use `MANTIS_SANDBOX_TEST_IMAGE`
//! (default `alpine:3.20`) and are skipped with a notice when Docker is unavailable.

use mantis_core::{TestExecutor, TestOutcome, TestRunKind, TestSpec};
use mantis_sandbox::{DockerExecutor, SandboxConfig, TRUNCATION_MARKER};
use std::path::Path;

fn image() -> String {
    std::env::var("MANTIS_SANDBOX_TEST_IMAGE").unwrap_or_else(|_| "alpine:3.20".into())
}

fn spec(dir: &Path, cmd: &str, timeout: u64) -> TestSpec {
    TestSpec {
        kind: TestRunKind::ExistingSuite,
        workdir: dir.to_path_buf(),
        image: image(),
        command: cmd.into(),
        files: vec![],
        timeout_secs: timeout,
        memory_mb: 128,
        cpus: 0.5,
        allow_network: false,
        finding_fingerprint: None,
    }
}

async fn exec() -> Option<DockerExecutor> {
    let ex = DockerExecutor::new(SandboxConfig { pull_missing: false, ..Default::default() });
    if !ex.available().await {
        eprintln!("SKIP: docker not available");
        return None;
    }
    Some(ex)
}

fn workdir() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("hello.txt"), "hello from repo\n").unwrap();
    std::fs::create_dir_all(d.path().join(".git")).unwrap();
    std::fs::write(d.path().join(".git/HEAD"), "ref").unwrap();
    d
}

#[tokio::test]
async fn passes_and_sees_copied_files() {
    let Some(ex) = exec().await else { return };
    let w = workdir();
    let mut s = spec(w.path(), "cat hello.txt && cat gen/test.sh && test ! -e .git && id -u && echo new > created.txt", 60);
    s.files = vec![("gen/test.sh".into(), "echo generated".into())];
    let r = ex.run(s).await.unwrap();
    assert_eq!(r.outcome, TestOutcome::Passed, "{r:?}");
    assert_eq!(r.exit_code, Some(0));
    assert!(r.stdout.contains("hello from repo"));
    assert!(r.stdout.contains("echo generated"));
    assert!(r.stdout.contains("1000"), "runs as uid 1000: {}", r.stdout);
    assert!(!w.path().join("created.txt").exists(), "original workdir untouched");
}

#[tokio::test]
async fn failing_command_is_failed() {
    let Some(ex) = exec().await else { return };
    let w = workdir();
    let r = ex.run(spec(w.path(), "echo oops >&2; exit 3", 60)).await.unwrap();
    assert_eq!(r.outcome, TestOutcome::Failed);
    assert_eq!(r.exit_code, Some(3));
    assert!(r.stderr.contains("oops"));
}

#[tokio::test]
async fn timeout_kills_container() {
    let Some(ex) = exec().await else { return };
    let w = workdir();
    let t = std::time::Instant::now();
    let r = ex.run(spec(w.path(), "sleep 60", 2)).await.unwrap();
    assert_eq!(r.outcome, TestOutcome::TimedOut, "{r:?}");
    assert!(t.elapsed().as_secs() < 30);
    assert!(r.blocker.unwrap().contains("timed out"));
}

#[tokio::test]
async fn network_is_disabled_and_rootfs_readonly() {
    let Some(ex) = exec().await else { return };
    let w = workdir();
    let r = ex
        .run(spec(
            w.path(),
            "ls /sys/class/net; if touch /etc/x 2>/dev/null; then echo ROOTFS_WRITABLE; fi; touch /tmp/ok && echo TMP_OK",
            60,
        ))
        .await
        .unwrap();
    assert_eq!(r.outcome, TestOutcome::Passed, "{r:?}");
    let ifaces: Vec<&str> = r.stdout.lines().filter(|l| !l.contains("OK")).collect();
    assert_eq!(ifaces, vec!["lo"], "only loopback with --network none: {}", r.stdout);
    assert!(!r.stdout.contains("ROOTFS_WRITABLE"));
    assert!(r.stdout.contains("TMP_OK"));
}

#[tokio::test]
async fn output_is_capped() {
    let Some(ex) = exec().await else { return };
    let w = workdir();
    let r = ex.run(spec(w.path(), "yes mantis | head -c 2000000", 60)).await.unwrap();
    assert_eq!(r.outcome, TestOutcome::Passed);
    assert!(r.stdout.len() <= 256 * 1024 + TRUNCATION_MARKER.len());
    assert!(r.stdout.ends_with(TRUNCATION_MARKER));
}

#[tokio::test]
async fn missing_image_and_missing_docker_are_blocked() {
    let w = workdir();
    let no_docker = DockerExecutor::new(SandboxConfig { docker_bin: "/nonexistent/docker".into(), ..Default::default() });
    assert!(!no_docker.available().await);
    let r = no_docker.run(spec(w.path(), "true", 5)).await.unwrap();
    assert_eq!(r.outcome, TestOutcome::Blocked);
    assert!(r.blocker.unwrap().contains("docker"));

    let Some(ex) = exec().await else { return };
    let mut s = spec(w.path(), "true", 5);
    s.image = "mantis-test/definitely-missing:0".into();
    let r = ex.run(s).await.unwrap();
    assert_eq!(r.outcome, TestOutcome::Blocked, "{r:?}");
    assert!(r.blocker.unwrap().contains("not available"));
}

#[tokio::test]
async fn path_escape_in_generated_files_is_rejected() {
    let w = workdir();
    let ex = DockerExecutor::default();
    let mut s = spec(w.path(), "true", 5);
    s.files = vec![("../evil".into(), "x".into())];
    assert!(ex.run(s).await.is_err());
}
