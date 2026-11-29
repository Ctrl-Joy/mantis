//! Materialise cases as git repositories: `main` holds the base files, branch
//! `pr` adds one commit with the head files (title as commit message). Author,
//! committer and dates are fixed, so commit ids are identical on every machine.

use crate::case::Case;
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const BASE_BRANCH: &str = "main";
pub const PR_BRANCH: &str = "pr";

/// Opaque, stable name for a case. Case ids describe the planted defect
/// (`py-sqli-001`), so nothing a reviewer can see — directory, repository
/// name, README, branch, PR title — may contain them.
pub fn opaque(case_id: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("case-{}", &hex::encode(Sha256::digest(case_id.as_bytes()))[..10])
}

/// Environment variables through which a caller's git configuration could
/// reach the bench's git commands (`GIT_CONFIG_COUNT` and its numbered
/// `GIT_CONFIG_KEY_n` / `GIT_CONFIG_VALUE_n`, `-c` style `GIT_CONFIG_PARAMETERS`,
/// an explicit `GIT_CONFIG` file, ...) or redirect where the repository lives
/// (`GIT_DIR`, `GIT_OBJECT_DIRECTORY`, `GIT_COMMON_DIR`, ...).
fn inherited_git_config_vars() -> Vec<std::ffi::OsString> {
    std::env::vars_os()
        .map(|(k, _)| k)
        .filter(|k| {
            let k = k.to_string_lossy();
            k == "GIT_CONFIG"
                || k == "GIT_CONFIG_COUNT"
                || k == "GIT_CONFIG_PARAMETERS"
                || k.starts_with("GIT_CONFIG_KEY_")
                || k.starts_with("GIT_CONFIG_VALUE_")
                || k == "GIT_DIR"
                || k == "GIT_WORK_TREE"
                || k == "GIT_INDEX_FILE"
                || k == "GIT_OBJECT_DIRECTORY"
                || k == "GIT_ALTERNATE_OBJECT_DIRECTORIES"
                || k == "GIT_COMMON_DIR"
                || k == "GIT_NAMESPACE"
                || k == "GIT_CEILING_DIRECTORIES"
                || k == "GIT_DISCOVERY_ACROSS_FILESYSTEM"
        })
        .collect()
}

fn git(dir: &Path, args: &[&str]) -> Result<()> {
    let mut cmd = Command::new("git");
    for k in inherited_git_config_vars() {
        cmd.env_remove(k);
    }
    let out = cmd
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "MANTIS Bench")
        .env("GIT_AUTHOR_EMAIL", "bench@mantis.invalid")
        .env("GIT_COMMITTER_NAME", "MANTIS Bench")
        .env("GIT_COMMITTER_EMAIL", "bench@mantis.invalid")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        // Ignore every system and user git config so the generated repos are identical everywhere.
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("XDG_CONFIG_HOME", dir.join(".git").join("xdg-config"))
        .env("HOME", dir)
        .output()
        .context("running git")?;
    if !out.status.success() {
        bail!("git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(())
}

fn write(dir: &Path, rel: &str, content: &str) -> Result<()> {
    if rel.contains("..") || rel.starts_with('/') {
        bail!("unsafe case path {rel:?}");
    }
    let p = dir.join(rel);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(p, content)?;
    Ok(())
}

/// Create `<root>/<opaque name>` (replacing an existing one) and return its path.
pub fn materialize(case: &Case, root: &Path) -> Result<PathBuf> {
    let name = opaque(&case.id);
    let dir = root.join(&name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    std::fs::create_dir_all(&dir)?;
    git(&dir, &["init", "-q", "-b", BASE_BRANCH])?;
    write(&dir, "README.md", &format!("# {name}\n\nA small {} project.\n", case.language))?;
    for f in &case.files {
        // An omitted `base` means a new file; an empty string is an existing empty file.
        if let Some(base) = f.base.as_deref() {
            write(&dir, &f.path, base)?;
        }
    }
    git(&dir, &["add", "-A"])?;
    git(&dir, &["commit", "-q", "-m", "base"])?;
    git(&dir, &["checkout", "-q", "-b", PR_BRANCH])?;
    for f in &case.files {
        write(&dir, &f.path, &f.head)?;
    }
    git(&dir, &["add", "-A"])?;
    let msg = if case.description.is_empty() { case.title.clone() } else { format!("{}\n\n{}", case.title, case.description) };
    git(&dir, &["commit", "-q", "--allow-empty", "-m", &msg])?;
    git(&dir, &["checkout", "-q", BASE_BRANCH])?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Both tests set process-wide environment variables. Run in parallel, one
    /// test's variables can reach the other's `git` child processes between the
    /// moment `git()` reads the environment and the moment it spawns, so they
    /// take turns.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn runtime_git_config_from_the_caller_is_not_inherited() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Simulates `git -c commit.gpgsign=true` set through the environment: with it,
        // commits would need a signing key and fail.
        std::env::set_var("GIT_CONFIG_COUNT", "1");
        std::env::set_var("GIT_CONFIG_KEY_0", "commit.gpgsign");
        std::env::set_var("GIT_CONFIG_VALUE_0", "true");
        let vars: Vec<String> = inherited_git_config_vars().into_iter().map(|k| k.to_string_lossy().into_owned()).collect();
        for k in ["GIT_CONFIG_COUNT", "GIT_CONFIG_KEY_0", "GIT_CONFIG_VALUE_0"] {
            assert!(vars.iter().any(|v| v == k), "{k} must be cleared: {vars:?}");
        }
        let tmp = tempfile::tempdir().unwrap();
        git(tmp.path(), &["init", "-q", "-b", "main"]).unwrap();
        std::fs::write(tmp.path().join("a.txt"), "a\n").unwrap();
        git(tmp.path(), &["add", "-A"]).unwrap();
        git(tmp.path(), &["commit", "-qm", "base"]).expect("commit succeeds without a signing key");
        for k in ["GIT_CONFIG_COUNT", "GIT_CONFIG_KEY_0", "GIT_CONFIG_VALUE_0"] {
            std::env::remove_var(k);
        }
    }

    #[test]
    fn repository_location_overrides_from_the_caller_are_not_inherited() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // With GIT_OBJECT_DIRECTORY inherited, git would write the bench repo's
        // objects into this directory, leaving a repo nobody else can read.
        let elsewhere = tempfile::tempdir().unwrap();
        std::env::set_var("GIT_OBJECT_DIRECTORY", elsewhere.path());
        std::env::set_var("GIT_COMMON_DIR", elsewhere.path());
        let vars: Vec<String> = inherited_git_config_vars().into_iter().map(|k| k.to_string_lossy().into_owned()).collect();
        for k in ["GIT_OBJECT_DIRECTORY", "GIT_COMMON_DIR"] {
            assert!(vars.iter().any(|v| v == k), "{k} must be cleared: {vars:?}");
        }
        let tmp = tempfile::tempdir().unwrap();
        git(tmp.path(), &["init", "-q", "-b", "main"]).unwrap();
        std::fs::write(tmp.path().join("a.txt"), "a\n").unwrap();
        git(tmp.path(), &["add", "-A"]).unwrap();
        git(tmp.path(), &["commit", "-qm", "base"]).unwrap();
        std::env::remove_var("GIT_OBJECT_DIRECTORY");
        std::env::remove_var("GIT_COMMON_DIR");
        // The repo is self-contained: its own object store has the commit and
        // nothing was written to the redirected directory.
        assert!(std::fs::read_dir(tmp.path().join(".git/objects")).unwrap().count() > 2, "objects live in the repo");
        assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0, "nothing written elsewhere");
        let out = Command::new("git")
            .args(["-C", &tmp.path().to_string_lossy(), "--git-dir", &tmp.path().join(".git").to_string_lossy(), "cat-file", "-t", "HEAD"])
            .env_remove("GIT_OBJECT_DIRECTORY")
            .env_remove("GIT_COMMON_DIR")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "commit");
    }
}
