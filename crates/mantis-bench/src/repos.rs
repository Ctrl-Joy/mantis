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

fn git(dir: &Path, args: &[&str]) -> Result<()> {
    let out = Command::new("git")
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
