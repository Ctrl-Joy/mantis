//! Network operations via the `git` CLI.
//!
//! Security properties:
//! - the token is never placed in argv or in the remote URL; it is passed as an
//!   `http.extraHeader` through `GIT_CONFIG_COUNT/KEY_0/VALUE_0`;
//! - `GIT_TERMINAL_PROMPT=0` so a missing/invalid credential fails fast;
//! - `GIT_ALLOW_PROTOCOL` blocks `ext::` and other exotic transports;
//! - user-supplied values are placed after `--` or validated not to start with `-`;
//! - stderr is redacted before it is surfaced in errors.

use super::{GitAuth, GitRepo};
use base64::Engine;
use mantis_core::{MantisError, Result};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

const NET_TIMEOUT: Duration = Duration::from_secs(30 * 60);

fn auth_header(auth: &GitAuth) -> String {
    let raw = format!("{}:{}", auth.username.as_deref().unwrap_or("x-access-token"), auth.token);
    format!("Authorization: Basic {}", base64::engine::general_purpose::STANDARD.encode(raw))
}

fn git_command(auth: Option<&GitAuth>) -> Command {
    let mut cmd = Command::new("git");
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "")
        .env("SSH_ASKPASS", "")
        .env("GIT_ALLOW_PROTOCOL", "https:http:ssh:git:file")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    match auth {
        Some(a) => {
            cmd.env("GIT_CONFIG_COUNT", "1").env("GIT_CONFIG_KEY_0", "http.extraHeader").env("GIT_CONFIG_VALUE_0", auth_header(a));
        }
        None => {
            cmd.env_remove("GIT_CONFIG_COUNT");
        }
    }
    cmd
}

fn redact(text: &str, auth: Option<&GitAuth>) -> String {
    let mut out = text.trim().to_string();
    if let Some(a) = auth {
        if !a.token.is_empty() {
            out = out.replace(&a.token, "***");
            out = out.replace(&auth_header(a), "Authorization: ***");
        }
    }
    // Strip userinfo from any URL that slipped into the message.
    let mut cleaned = String::with_capacity(out.len());
    for word in out.split_inclusive(char::is_whitespace) {
        match (word.find("://"), word.find('@')) {
            (Some(s), Some(at)) if at > s => {
                cleaned.push_str(&word[..s + 3]);
                cleaned.push_str("***@");
                cleaned.push_str(&word[at + 1..]);
            }
            _ => cleaned.push_str(word),
        }
    }
    cleaned
}

async fn run(mut cmd: Command, what: &str, auth: Option<&GitAuth>) -> Result<()> {
    let child = cmd.spawn().map_err(|e| MantisError::Git(format!("{what}: cannot run git: {e}")))?;
    let output = match tokio::time::timeout(NET_TIMEOUT, child.wait_with_output()).await {
        Ok(r) => r.map_err(|e| MantisError::Git(format!("{what}: {e}")))?,
        Err(_) => return Err(MantisError::Timeout(format!("{what} exceeded {}s", NET_TIMEOUT.as_secs()))),
    };
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(MantisError::Git(format!("{what} failed ({}): {}", output.status, redact(&stderr, auth))))
    }
}

fn validate_url(url: &str) -> Result<()> {
    if url.is_empty() || url.starts_with('-') || url.contains('\n') || url.contains('\0') {
        return Err(MantisError::Invalid("invalid repository url".into()));
    }
    if url.to_ascii_lowercase().starts_with("ext::") {
        return Err(MantisError::Invalid("unsupported git transport".into()));
    }
    Ok(())
}

fn validate_refspec(spec: &str) -> Result<()> {
    if spec.is_empty() || spec.starts_with('-') || spec.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(MantisError::Invalid(format!("invalid refspec {spec:?}")));
    }
    Ok(())
}

async fn fetch_all(repo: &GitRepo, url: &str, auth: Option<&GitAuth>) -> Result<()> {
    let heads = if repo.is_bare() { "+refs/heads/*:refs/heads/*" } else { "+refs/heads/*:refs/remotes/origin/*" };
    let mut cmd = git_command(auth);
    cmd.arg("-C")
        .arg(repo.path())
        .args(["fetch", "--prune", "--no-tags", "--quiet", "--"])
        .arg(url)
        .arg(heads)
        // Glob refspecs that match nothing are not an error, so both are safe on any remote:
        // GitHub PR heads, and GitLab MR heads (fork merge requests live only there).
        .arg("+refs/pull/*/head:refs/pull/*/head")
        .arg("+refs/merge-requests/*/head:refs/merge-requests/*/head");
    run(cmd, "git fetch", auth).await
}

pub(super) async fn clone_or_fetch(url: &str, dest: &Path, auth: Option<&GitAuth>) -> Result<GitRepo> {
    validate_url(url)?;
    if dest.exists() {
        if let Ok(repo) = GitRepo::open(dest) {
            // Keep origin pointing at the (credential-free) URL for later fetch_ref calls.
            let mut set = git_command(None);
            set.arg("-C").arg(dest).args(["remote", "set-url", "origin", "--"]).arg(url);
            if run(set, "git remote set-url", None).await.is_err() {
                let mut add = git_command(None);
                add.arg("-C").arg(dest).args(["remote", "add", "origin", "--"]).arg(url);
                run(add, "git remote add", None).await?;
            }
            fetch_all(&repo, url, auth).await?;
            return Ok(repo);
        }
        let non_empty = std::fs::read_dir(dest).map(|mut d| d.next().is_some()).unwrap_or(true);
        if non_empty {
            return Err(MantisError::Invalid(format!("{} exists and is not a git repository", dest.display())));
        }
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| MantisError::Git(format!("create {}: {e}", parent.display())))?;
    }
    let mut cmd = git_command(auth);
    cmd.args(["clone", "--bare", "--quiet", "--"]).arg(url).arg(dest);
    run(cmd, "git clone", auth).await?;
    let repo = GitRepo::open(dest)?;
    fetch_all(&repo, url, auth).await?;
    Ok(repo)
}

pub(super) async fn fetch_ref(repo: &GitRepo, refspec: &str, auth: Option<&GitAuth>) -> Result<()> {
    validate_refspec(refspec)?;
    let mut cmd = git_command(auth);
    cmd.arg("-C").arg(repo.path()).args(["fetch", "--no-tags", "--quiet", "origin", refspec]);
    run(cmd, "git fetch", auth).await
}

/// Fetch one refspec from another repository (a pull request's fork).
pub(super) async fn fetch_from(repo: &GitRepo, url: &str, refspec: &str, auth: Option<&GitAuth>) -> Result<()> {
    validate_url(url)?;
    validate_refspec(refspec)?;
    let mut cmd = git_command(auth);
    cmd.arg("-C").arg(repo.path()).args(["fetch", "--no-tags", "--quiet", "--"]).arg(url).arg(refspec);
    run(cmd, "git fetch", auth).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_is_basic_x_access_token() {
        let h = auth_header(&GitAuth { token: "abc".into(), username: None });
        assert_eq!(h, "Authorization: Basic eC1hY2Nlc3MtdG9rZW46YWJj");
        // x-token-auth:abc (Bitbucket access tokens)
        assert_eq!(auth_header(&GitAuth::basic("x-token-auth", "abc")), "Authorization: Basic eC10b2tlbi1hdXRoOmFiYw==");
        assert_eq!(format!("{:?}", GitAuth::basic("oauth2", "glpat-x")), "GitAuth { token: \"***\" }");
    }

    #[test]
    fn redacts_tokens_and_userinfo() {
        let a = GitAuth { token: "s3cret".into(), username: None };
        let r = redact("fatal: https://user:s3cret@github.com/x denied s3cret", Some(&a));
        assert!(!r.contains("s3cret"), "{r}");
        assert!(r.contains("https://***@github.com/x"), "{r}");
    }

    #[test]
    fn rejects_option_like_inputs() {
        assert!(validate_url("--upload-pack=evil").is_err());
        assert!(validate_url("ext::sh -c x").is_err());
        assert!(validate_url("https://github.com/a/b.git").is_ok());
        assert!(validate_refspec("-x").is_err());
        assert!(validate_refspec("+refs/pull/1/head:refs/pull/1/head").is_ok());
    }
}
