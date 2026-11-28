//! Isolated execution of untrusted repository code for the Testing agent.
//!
//! `DockerExecutor` drives the `docker` CLI through `tokio::process` rather than
//! the Docker HTTP API (bollard): the CLI is what operators already have, it
//! honours `DOCKER_HOST`/contexts/rootless setups without extra configuration,
//! it keeps the dependency tree small, and every security flag we pass is
//! visible and auditable as a plain argument list (see [`DockerExecutor::run_args`]).
//!
//! Isolation per run:
//! * the PR checkout is **copied** into a fresh temp dir (the original is never mounted),
//! * `--network none` unless `allow_network`,
//! * `--memory`/`--memory-swap`, `--cpus`, `--pids-limit 256`,
//! * `--read-only` root filesystem with a `--tmpfs /tmp`,
//! * `--security-opt no-new-privileges`, `--cap-drop ALL`, `--user 1000:1000`,
//! * wall-clock timeout (container killed by name), stdout/stderr capped at 256 KiB each.
//!
//! Honesty: if Docker is unreachable or the image is missing, the outcome is
//! `Blocked` with a reason — never `Passed`.

use async_trait::async_trait;
use mantis_core::{MantisError, Result, TestExecution, TestExecutor, TestOutcome, TestSpec};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

pub const DEFAULT_OUTPUT_CAP: usize = 256 * 1024;
pub const TRUNCATION_MARKER: &str = "\n[mantis: output truncated at 256 KiB]";

#[derive(Debug, Clone)]
pub struct SandboxConfig {
    /// Docker CLI binary (default `docker`).
    pub docker_bin: String,
    /// Where per-run copies are created (must be visible to the Docker daemon).
    pub scratch_root: Option<PathBuf>,
    pub output_cap_bytes: usize,
    pub pids_limit: u32,
    pub user: String,
    /// Upper bounds applied on top of each `TestSpec`.
    pub max_memory_mb: u64,
    pub max_cpus: f32,
    pub max_timeout_secs: u64,
    /// Try `docker pull` when the image is not present locally.
    pub pull_missing: bool,
    pub pull_timeout_secs: u64,
    /// Skip `.git` when copying the workdir (tests rarely need history).
    pub skip_git_dir: bool,
    /// Size of the `/tmp` tmpfs.
    pub tmpfs_size_mb: u64,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            docker_bin: "docker".into(),
            scratch_root: None,
            output_cap_bytes: DEFAULT_OUTPUT_CAP,
            pids_limit: 256,
            user: "1000:1000".into(),
            max_memory_mb: 4096,
            max_cpus: 4.0,
            max_timeout_secs: 1800,
            pull_missing: true,
            pull_timeout_secs: 300,
            skip_git_dir: true,
            tmpfs_size_mb: 512,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct DockerExecutor {
    cfg: SandboxConfig,
}

impl DockerExecutor {
    pub fn new(cfg: SandboxConfig) -> Self {
        Self { cfg }
    }

    pub fn config(&self) -> &SandboxConfig {
        &self.cfg
    }

    /// The exact `docker run` argument list used for a spec (exposed for auditing/tests).
    pub fn run_args(&self, spec: &TestSpec, container: &str, host_dir: &Path) -> Vec<String> {
        let mem = spec.memory_mb.clamp(64, self.cfg.max_memory_mb.max(64));
        let cpus = if spec.cpus.is_finite() && spec.cpus > 0.0 { spec.cpus.min(self.cfg.max_cpus) } else { 1.0 };
        let mut a: Vec<String> = vec![
            "run".into(),
            "--rm".into(),
            "--name".into(),
            container.into(),
            "--label".into(),
            "mantis.sandbox=1".into(),
        ];
        if !spec.allow_network {
            a.extend(["--network".into(), "none".into()]);
        }
        a.extend([
            "--memory".into(),
            format!("{mem}m"),
            "--memory-swap".into(),
            format!("{mem}m"),
            "--cpus".into(),
            format!("{cpus:.2}"),
            "--pids-limit".into(),
            self.cfg.pids_limit.to_string(),
            "--read-only".into(),
            "--tmpfs".into(),
            format!("/tmp:rw,exec,nosuid,size={}m", self.cfg.tmpfs_size_mb),
            "--security-opt".into(),
            "no-new-privileges".into(),
            "--cap-drop".into(),
            "ALL".into(),
            "--user".into(),
            self.cfg.user.clone(),
            "-e".into(),
            "HOME=/tmp".into(),
            "-e".into(),
            "CI=true".into(),
            "-v".into(),
            format!("{}:/work:rw", host_dir.display()),
            "-w".into(),
            "/work".into(),
            "--entrypoint".into(),
            "sh".into(),
            spec.image.clone(),
            "-c".into(),
            spec.command.clone(),
        ]);
        a
    }

    async fn docker(&self, args: &[&str], timeout: Duration) -> std::io::Result<Option<std::process::Output>> {
        let fut = Command::new(&self.cfg.docker_bin)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .output();
        match tokio::time::timeout(timeout, fut).await {
            Ok(r) => r.map(Some),
            Err(_) => Ok(None),
        }
    }

    async fn image_present(&self, image: &str) -> bool {
        matches!(
            self.docker(&["image", "inspect", "--format", "{{.Id}}", image], Duration::from_secs(20)).await,
            Ok(Some(o)) if o.status.success()
        )
    }

    /// Ensure the image exists locally, pulling if allowed. Err(reason) = blocked.
    async fn ensure_image(&self, image: &str) -> std::result::Result<(), String> {
        if self.image_present(image).await {
            return Ok(());
        }
        if !self.cfg.pull_missing {
            return Err(format!("image '{image}' is not available locally (pulling disabled)"));
        }
        tracing::info!(image, "sandbox: pulling missing image");
        match self.docker(&["pull", "--quiet", image], Duration::from_secs(self.cfg.pull_timeout_secs)).await {
            Ok(Some(o)) if o.status.success() => Ok(()),
            Ok(Some(o)) => Err(format!(
                "image '{image}' is not available and could not be pulled: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            )),
            Ok(None) => Err(format!("image '{image}' pull timed out after {}s", self.cfg.pull_timeout_secs)),
            Err(e) => Err(format!("docker pull failed to start: {e}")),
        }
    }

    async fn kill_container(&self, name: &str) {
        let _ = self.docker(&["kill", name], Duration::from_secs(15)).await;
        let _ = self.docker(&["rm", "-f", name], Duration::from_secs(15)).await;
    }

    fn blocked(spec: &TestSpec, reason: impl Into<String>, started: Instant) -> TestExecution {
        TestExecution {
            outcome: TestOutcome::Blocked,
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            duration_ms: started.elapsed().as_millis() as u64,
            blocker: Some(reason.into()),
            image: spec.image.clone(),
            command: spec.command.clone(),
        }
    }
}

/// Reject image references that could be parsed as flags or contain shell/odd characters.
pub fn validate_image(image: &str) -> Result<()> {
    let ok = !image.is_empty()
        && image.len() <= 255
        && !image.starts_with('-')
        && image.chars().all(|c| c.is_ascii_alphanumeric() || "._-/:@".contains(c));
    if ok {
        Ok(())
    } else {
        Err(MantisError::Invalid(format!("invalid container image reference '{image}'")))
    }
}

/// Validate a generated file path: relative, no `..`, no root/prefix components.
pub fn safe_relative(path: &str) -> Result<PathBuf> {
    let p = Path::new(path);
    if path.is_empty() || p.is_absolute() {
        return Err(MantisError::Invalid(format!("sandbox file path must be relative: '{path}'")));
    }
    for c in p.components() {
        match c {
            Component::Normal(_) | Component::CurDir => {}
            _ => return Err(MantisError::Invalid(format!("sandbox file path escapes workdir: '{path}'"))),
        }
    }
    Ok(p.to_path_buf())
}

/// Recursively copy `src` into `dst`, preserving symlinks as symlinks (they then
/// resolve inside the container, not on the host) and making everything
/// writable for the unprivileged sandbox user.
fn copy_tree(src: &Path, dst: &Path, skip_git: bool) -> std::io::Result<u64> {
    use std::os::unix::fs::PermissionsExt;
    let mut bytes = 0u64;
    std::fs::create_dir_all(dst)?;
    std::fs::set_permissions(dst, std::fs::Permissions::from_mode(0o777))?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if skip_git && name == ".git" {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            let target = std::fs::read_link(&from)?;
            std::os::unix::fs::symlink(target, &to)?;
        } else if ft.is_dir() {
            bytes += copy_tree(&from, &to, skip_git)?;
        } else if ft.is_file() {
            bytes += std::fs::copy(&from, &to)?;
            let mode = std::fs::metadata(&from)?.permissions().mode();
            std::fs::set_permissions(&to, std::fs::Permissions::from_mode((mode & 0o777) | 0o666))?;
        }
        // sockets/fifos/devices are skipped
    }
    Ok(bytes)
}

fn write_files(root: &Path, files: &[(String, String)]) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for (rel, content) in files {
        let rel = safe_relative(rel)?;
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| MantisError::Sandbox(format!("create dir: {e}")))?;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o777));
        }
        // Do not follow a symlink planted in the checkout.
        if path.symlink_metadata().map(|m| m.file_type().is_symlink()).unwrap_or(false) {
            std::fs::remove_file(&path).map_err(|e| MantisError::Sandbox(format!("remove symlink: {e}")))?;
        }
        std::fs::write(&path, content).map_err(|e| MantisError::Sandbox(format!("write {}: {e}", path.display())))?;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666));
    }
    Ok(())
}

/// Read a stream to EOF keeping at most `cap` bytes (the rest is drained and discarded
/// so the child never blocks on a full pipe). Returns (bytes, truncated).
pub async fn read_capped<R: AsyncRead + Unpin>(mut r: R, cap: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::with_capacity(cap.min(64 * 1024));
    let mut buf = vec![0u8; 16 * 1024];
    let mut truncated = false;
    loop {
        match r.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let room = cap.saturating_sub(out.len());
                if room >= n {
                    out.extend_from_slice(&buf[..n]);
                } else {
                    out.extend_from_slice(&buf[..room]);
                    truncated = true;
                }
            }
        }
    }
    (out, truncated)
}

fn finish_output(bytes: Vec<u8>, truncated: bool) -> String {
    let mut s = String::from_utf8_lossy(&bytes).into_owned();
    if truncated {
        s.push_str(TRUNCATION_MARKER);
    }
    s
}

/// Map a `docker run` exit status to an outcome. 125 = docker itself failed,
/// 126/127 = command not runnable/not found, 137 = SIGKILL (usually OOM).
pub fn map_exit(code: Option<i32>, stderr: &str) -> (TestOutcome, Option<String>) {
    match code {
        Some(0) => (TestOutcome::Passed, None),
        Some(125) if stderr.contains("Unable to find image") || stderr.contains("pull access denied") => {
            (TestOutcome::Blocked, Some(format!("image unavailable: {}", last_line(stderr))))
        }
        Some(125) => (TestOutcome::Error, Some(format!("docker failed to start the container: {}", last_line(stderr)))),
        Some(126) => (TestOutcome::Error, Some("command could not be executed in the sandbox (126)".into())),
        Some(127) => (TestOutcome::Error, Some("command not found in the sandbox image (127)".into())),
        Some(137) => (TestOutcome::Error, Some("container was killed (exit 137; likely out of memory)".into())),
        Some(_) => (TestOutcome::Failed, None),
        None => (TestOutcome::Error, Some("container terminated by a signal".into())),
    }
}

fn last_line(s: &str) -> String {
    s.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string()
}

#[async_trait]
impl TestExecutor for DockerExecutor {
    async fn available(&self) -> bool {
        matches!(
            self.docker(&["info", "--format", "{{.ServerVersion}}"], Duration::from_secs(10)).await,
            Ok(Some(o)) if o.status.success()
        )
    }

    async fn run(&self, spec: TestSpec) -> Result<TestExecution> {
        let started = Instant::now();
        validate_image(&spec.image)?;
        if spec.command.trim().is_empty() {
            return Err(MantisError::Invalid("sandbox command must not be empty".into()));
        }
        for (p, _) in &spec.files {
            safe_relative(p)?;
        }
        if !spec.workdir.is_dir() {
            return Ok(Self::blocked(&spec, format!("workdir {} does not exist", spec.workdir.display()), started));
        }
        if !self.available().await {
            return Ok(Self::blocked(&spec, "docker daemon is not reachable (`docker info` failed)", started));
        }
        if let Err(reason) = self.ensure_image(&spec.image).await {
            return Ok(Self::blocked(&spec, reason, started));
        }

        // Fresh copy of the checkout (+ generated files).
        let scratch = match &self.cfg.scratch_root {
            Some(root) => {
                std::fs::create_dir_all(root).map_err(|e| MantisError::Sandbox(format!("scratch root: {e}")))?;
                tempfile::Builder::new().prefix("mantis-sbx-").tempdir_in(root)
            }
            None => tempfile::Builder::new().prefix("mantis-sbx-").tempdir(),
        }
        .map_err(|e| MantisError::Sandbox(format!("create temp dir: {e}")))?;
        let work = scratch.path().join("work");
        let (src, dst, skip) = (spec.workdir.clone(), work.clone(), self.cfg.skip_git_dir);
        let copied = tokio::task::spawn_blocking(move || copy_tree(&src, &dst, skip))
            .await
            .map_err(|e| MantisError::Sandbox(format!("copy task: {e}")))?
            .map_err(|e| MantisError::Sandbox(format!("copy workdir: {e}")))?;
        write_files(&work, &spec.files)?;

        let name = format!("mantis-sbx-{}", uuid::Uuid::new_v4().simple());
        let args = self.run_args(&spec, &name, &work);
        tracing::debug!(container = %name, image = %spec.image, copied_bytes = copied, "sandbox: starting");

        let mut child = Command::new(&self.cfg.docker_bin)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| MantisError::Sandbox(format!("spawn docker: {e}")))?;
        let cap = self.cfg.output_cap_bytes;
        let out_task = tokio::spawn(read_capped(child.stdout.take().expect("piped"), cap));
        let err_task = tokio::spawn(read_capped(child.stderr.take().expect("piped"), cap));

        let timeout = Duration::from_secs(spec.timeout_secs.clamp(1, self.cfg.max_timeout_secs.max(1)));
        let (status, timed_out) = match tokio::time::timeout(timeout, child.wait()).await {
            Ok(r) => (r.map_err(|e| MantisError::Sandbox(format!("wait docker: {e}")))?, false),
            Err(_) => {
                tracing::warn!(container = %name, secs = timeout.as_secs(), "sandbox: timeout, killing");
                self.kill_container(&name).await;
                let _ = child.start_kill();
                (child.wait().await.map_err(|e| MantisError::Sandbox(format!("wait docker: {e}")))?, true)
            }
        };
        let (out, out_trunc) = out_task.await.unwrap_or_default();
        let (err, err_trunc) = err_task.await.unwrap_or_default();
        let stdout = finish_output(out, out_trunc);
        let stderr = finish_output(err, err_trunc);

        let (outcome, blocker) = if timed_out {
            (TestOutcome::TimedOut, Some(format!("timed out after {}s", timeout.as_secs())))
        } else {
            map_exit(status.code(), &stderr)
        };
        drop(scratch); // removes the copy
        Ok(TestExecution {
            outcome,
            exit_code: if timed_out { None } else { status.code() },
            stdout,
            stderr,
            duration_ms: started.elapsed().as_millis() as u64,
            blocker,
            image: spec.image,
            command: spec.command,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_validation() {
        assert!(safe_relative("tests/gen_test.rs").is_ok());
        assert!(safe_relative("./a").is_ok());
        assert!(safe_relative("../etc/passwd").is_err());
        assert!(safe_relative("/etc/passwd").is_err());
        assert!(safe_relative("a/../../b").is_err());
        assert!(safe_relative("").is_err());
    }

    #[test]
    fn image_validation() {
        assert!(validate_image("rust:1-slim").is_ok());
        assert!(validate_image("ghcr.io/org/img@sha256:abc").is_ok());
        assert!(validate_image("--privileged").is_err());
        assert!(validate_image("alpine; rm -rf /").is_err());
    }

    #[test]
    fn exit_mapping() {
        assert_eq!(map_exit(Some(0), "").0, TestOutcome::Passed);
        assert_eq!(map_exit(Some(1), "").0, TestOutcome::Failed);
        assert_eq!(map_exit(Some(125), "Unable to find image 'x' locally").0, TestOutcome::Blocked);
        assert_eq!(map_exit(Some(125), "bad flag").0, TestOutcome::Error);
        assert_eq!(map_exit(Some(127), "").0, TestOutcome::Error);
        assert_eq!(map_exit(Some(137), "").0, TestOutcome::Error);
    }

    #[test]
    fn args_are_locked_down() {
        let ex = DockerExecutor::default();
        let spec = TestSpec {
            kind: mantis_core::TestRunKind::ExistingSuite,
            workdir: "/w".into(),
            image: "alpine:3.20".into(),
            command: "true".into(),
            files: vec![],
            timeout_secs: 5,
            memory_mb: 999_999,
            cpus: 64.0,
            allow_network: false,
            finding_fingerprint: None,
        };
        let a = ex.run_args(&spec, "c1", Path::new("/tmp/x"));
        let s = a.join(" ");
        for needle in [
            "--network none", "--read-only", "--cap-drop ALL", "--security-opt no-new-privileges",
            "--pids-limit 256", "--user 1000:1000", "--memory 4096m", "--cpus 4.00", "-v /tmp/x:/work:rw",
        ] {
            assert!(s.contains(needle), "missing {needle} in {s}");
        }
        let net = ex.run_args(&TestSpec { allow_network: true, ..spec }, "c1", Path::new("/tmp/x"));
        assert!(!net.join(" ").contains("--network none"));
    }

    #[tokio::test]
    async fn capped_reader_truncates_and_drains() {
        let data = vec![b'x'; 1000];
        let (out, t) = read_capped(&data[..], 100).await;
        assert_eq!(out.len(), 100);
        assert!(t);
        let (out, t) = read_capped(&data[..], 5000).await;
        assert_eq!(out.len(), 1000);
        assert!(!t);
    }
}
