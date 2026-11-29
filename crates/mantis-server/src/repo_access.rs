//! Locating and synchronising repository checkouts.
//!
//! * `provider = "local"`: `clone_url` is a filesystem path to an existing git
//!   repository, which must live under one of `MANTIS_LOCAL_REPO_ROOTS`.
//! * `provider = "github"`: a bare clone under `MANTIS_DATA_DIR/repos/<id>`,
//!   fetched with the installation token (passed to git via env, never argv).
//! * `provider = "gitlab" | "bitbucket"`: the same, fetched over HTTPS with the
//!   repository's stored access token (Basic `oauth2:` / `x-token-auth:`).

use crate::state::AppState;
use mantis_core::{MantisError, Result};
use mantis_db::RepoRow;
use mantis_git::{GitAuth, GitRepo};
use mantis_integrations::{BitbucketProvider, GitLabProvider, RepoRef, ScmProvider};
use std::path::{Path, PathBuf};

/// Canonicalise `path` and check it is a git repository inside an allowed root.
pub fn validate_local_path(roots: &[PathBuf], path: &str) -> Result<PathBuf> {
    let p = Path::new(path);
    if !p.is_absolute() {
        return Err(MantisError::Invalid("local repository path must be absolute".into()));
    }
    let canon = std::fs::canonicalize(p).map_err(|_| MantisError::Invalid(format!("path {path} does not exist")))?;
    let allowed = roots.iter().filter_map(|r| std::fs::canonicalize(r).ok()).any(|r| canon.starts_with(&r));
    if !allowed {
        return Err(MantisError::Forbidden(format!(
            "path {} is outside MANTIS_LOCAL_REPO_ROOTS ({})",
            canon.display(),
            roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>().join(", ")
        )));
    }
    GitRepo::open(&canon).map_err(|_| MantisError::Invalid(format!("{} is not a git repository", canon.display())))?;
    Ok(canon)
}

pub fn clone_dir(state: &AppState, repo_id: uuid::Uuid) -> PathBuf {
    state.cfg.repos_dir().join(repo_id.to_string())
}

/// Open the repository's checkout without network access.
pub fn open_repo(state: &AppState, repo: &RepoRow) -> Result<GitRepo> {
    match repo.provider.as_str() {
        "local" => GitRepo::open(Path::new(&repo.clone_url)),
        _ => {
            let dir = clone_dir(state, repo.id);
            if !dir.exists() {
                return Err(MantisError::NotFound(format!("repository {} has not been cloned yet (run an index first)", repo.full_name())));
            }
            GitRepo::open(&dir)
        }
    }
}

/// Installation token for a GitHub repository.
pub async fn github_token(state: &AppState, repo: &RepoRow) -> Result<Option<String>> {
    let Some(integration_id) = repo.integration_id else { return Ok(None) };
    let integration = state.db.get_integration(integration_id).await?;
    let app = state.github_app.as_ref().ok_or_else(|| MantisError::Integration("GitHub App is not configured on this server".into()))?;
    let inst: i64 = integration
        .external_id
        .as_deref()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| MantisError::Integration("integration has no installation id".into()))?;
    Ok(Some(app.installation_token(inst).await?))
}

/// Credential `provider` label for a repo-token SCM (`gitlab_token`, `bitbucket_token`).
pub fn token_credential_kind(provider: &str) -> String {
    format!("{provider}_token")
}

/// Decrypted access token of a GitLab / Bitbucket repository (stored per
/// repository, encrypted with `MANTIS_SECRET_KEY`, linked to its integration).
pub async fn scm_token(state: &AppState, repo: &RepoRow) -> Result<String> {
    let iid = repo
        .integration_id
        .ok_or_else(|| MantisError::Integration(format!("{} has no {} access token configured", repo.full_name(), repo.provider)))?;
    let cred = state
        .db
        .get_integration_credential(iid)
        .await?
        .ok_or_else(|| MantisError::Integration(format!("{} has no {} access token configured", repo.full_name(), repo.provider)))?;
    let plain = state.crypto.decrypt(&cred.ciphertext, &cred.nonce)?;
    String::from_utf8(plain).map_err(|_| MantisError::Internal("stored access token is not UTF-8".into()))
}

/// The SCM client for a remote repository: GitHub (App installation), GitLab
/// or Bitbucket (stored repo token).
/// The concrete GitHub client for a GitHub-backed repository (for
/// GitHub-only APIs such as the Git Data API used by autofix).
pub async fn github_provider(state: &AppState, repo: &RepoRow) -> Result<mantis_integrations::GitHubProvider> {
    if repo.provider != "github" {
        return Err(MantisError::Invalid(format!("{} is not a GitHub repository", repo.full_name())));
    }
    match installation_id(state, repo).await? {
        Some(inst) => {
            let app = state.github_app.as_ref().ok_or_else(|| MantisError::Integration("GitHub App is not configured".into()))?;
            Ok(app.provider(inst))
        }
        // A public repository added read-only (no installation): read public data only.
        None if !repo.private => public_github(state),
        None => Err(MantisError::Integration(format!("{} has no GitHub installation", repo.full_name()))),
    }
}

/// Read-only GitHub client for public data (`GITHUB_PUBLIC_TOKEN`, or anonymous).
pub fn public_github(state: &AppState) -> Result<mantis_integrations::GitHubProvider> {
    let token = Some(state.cfg.github.public_token.expose().to_string());
    mantis_integrations::GitHubProvider::public_reader(&state.cfg.github.api_base, token)
}

pub async fn scm_provider(state: &AppState, repo: &RepoRow) -> Result<Box<dyn ScmProvider>> {
    match repo.provider.as_str() {
        "github" => Ok(Box::new(github_provider(state, repo).await?)),
        "gitlab" => Ok(Box::new(GitLabProvider::new(&state.cfg.gitlab.url, scm_token(state, repo).await?)?)),
        "bitbucket" => Ok(Box::new(BitbucketProvider::new(&state.cfg.bitbucket.api_url, scm_token(state, repo).await?)?)),
        other => Err(MantisError::Integration(format!("provider '{other}' has no SCM API"))),
    }
}

/// Whether reviews of this repository can be posted back to its SCM.
pub fn can_post(state: &AppState, repo: &RepoRow) -> bool {
    match repo.provider.as_str() {
        // Read-only repositories (no installation) keep their reviews in the dashboard.
        "github" => state.github_app.is_some() && repo.integration_id.is_some(),
        "gitlab" | "bitbucket" => repo.integration_id.is_some(),
        _ => false,
    }
}

/// Ensure the checkout is present and up to date (clone/fetch for remote repos).
pub async fn sync_repo(state: &AppState, repo: &RepoRow) -> Result<GitRepo> {
    match repo.provider.as_str() {
        "local" => open_repo(state, repo),
        "github" | "gitlab" | "bitbucket" => {
            // One fetch per clone at a time, across worker processes (git's own
            // ref/pack lock files make concurrent fetches into one repo fail).
            let lease = std::time::Duration::from_secs(30 * 60);
            let _lock = state
                .cache
                .lock(&format!("repo-sync:{}", repo.id), lease, lease)
                .await
                .ok_or_else(|| MantisError::Timeout(format!("waiting for another sync of repository {}", repo.id)))?;
            // Tokens reach git through GIT_CONFIG_* env (http.extraHeader), never argv or the URL.
            let auth = match repo.provider.as_str() {
                "gitlab" => Some(GitAuth::basic("oauth2", scm_token(state, repo).await?)),
                "bitbucket" => Some(GitAuth::basic("x-token-auth", scm_token(state, repo).await?)),
                _ => github_token(state, repo).await?.map(GitAuth::token),
            };
            GitRepo::clone_or_fetch(&repo.clone_url, &clone_dir(state, repo.id), auth.as_ref()).await
        }
        other => Err(MantisError::Integration(format!("provider '{other}' is not yet supported"))),
    }
}

/// Bitbucket keeps a fork's commits out of the base repository (there are no
/// pull-request refs), so fetch the fork's branch into the clone as
/// `refs/mantis/forks/<number>`. GitHub and GitLab fork heads arrive with the
/// regular fetch (`refs/pull/*`, `refs/merge-requests/*`).
pub async fn fetch_fork_head(state: &AppState, repo: &RepoRow, fork: &str, branch: &str, number: i32) -> Result<()> {
    if repo.provider != "bitbucket" {
        return Ok(());
    }
    let valid_name = |s: &str| !s.is_empty() && s != "." && s != ".." && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    let Some((ws, name)) = fork.split_once('/').filter(|(w, n)| valid_name(w) && valid_name(n)) else {
        return Err(MantisError::Invalid(format!("unexpected fork name {fork:?}")));
    };
    if branch.is_empty() || branch.contains(':') || branch.starts_with('-') {
        return Err(MantisError::Invalid(format!("unexpected fork branch {branch:?}")));
    }
    let origin = repo.clone_url.find("://").and_then(|i| repo.clone_url[i + 3..].find('/').map(|j| &repo.clone_url[..i + 3 + j]));
    let Some(origin) = origin else { return Err(MantisError::Invalid("repository clone url has no host".into())) };
    let git = sync_repo(state, repo).await?;
    let lease = std::time::Duration::from_secs(30 * 60);
    let _lock = state
        .cache
        .lock(&format!("repo-sync:{}", repo.id), lease, lease)
        .await
        .ok_or_else(|| MantisError::Timeout(format!("waiting for another sync of repository {}", repo.id)))?;
    let auth = GitAuth::basic("x-token-auth", scm_token(state, repo).await?);
    git.fetch_from(&format!("{origin}/{ws}/{name}.git"), &format!("+refs/heads/{branch}:refs/mantis/forks/{number}"), Some(&auth)).await
}

/// Whether a review's head commit can be read (see [`ensure_head_available`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadAvailability {
    Present,
    /// The commit is gone (e.g. the fork was force-pushed) and the PR now
    /// points at `current`: the review is superseded by one of `current`.
    Moved {
        current: String,
    },
}

/// What to do when, after fetching, the requested head may still be missing.
/// Bitbucket reports 12-character hashes, so heads are compared by prefix.
pub fn head_decision(present: bool, requested: &str, current: &str) -> Result<HeadAvailability> {
    if present {
        return Ok(HeadAvailability::Present);
    }
    let same = !current.is_empty() && (requested.starts_with(current) || current.starts_with(requested));
    if !current.is_empty() && !same {
        return Ok(HeadAvailability::Moved { current: current.to_string() });
    }
    Err(MantisError::NotFound(format!("commit {requested} is no longer available in the repository or its fork")))
}

/// Make sure a Bitbucket PR's head commit is in the clone before a review
/// reads it. Every review path calls this (webhook, catch-up and manual), so a
/// fork PR whose commits are not in the base repository is fetched from the
/// fork. If the commit is still missing after the fetch (the fork was
/// force-pushed), the PR's current head decides: moved → [`HeadAvailability::Moved`],
/// unchanged → an explicit "no longer available" error. Other providers, and
/// heads that are already present, need nothing.
pub async fn ensure_head_available(state: &AppState, repo: &RepoRow, number: i32, head_sha: &str) -> Result<HeadAvailability> {
    if repo.provider != "bitbucket" || open_repo(state, repo)?.resolve(head_sha).is_ok() {
        return Ok(HeadAvailability::Present);
    }
    let m = scm_provider(state, repo).await?.get_pull_request(&RepoRef::new(&repo.owner, &repo.name), number as u64).await?;
    if let Some(fork) = &m.head_repo {
        fetch_fork_head(state, repo, fork, &m.head_ref, number).await?;
    }
    let present = open_repo(state, repo)?.resolve(head_sha).is_ok();
    head_decision(present, head_sha, &m.head_sha)
}

/// GitHub installation id for a repo, if it is GitHub-backed.
pub async fn installation_id(state: &AppState, repo: &RepoRow) -> Result<Option<i64>> {
    let Some(iid) = repo.integration_id else { return Ok(None) };
    let i = state.db.get_integration(iid).await?;
    Ok(i.external_id.and_then(|s| s.parse().ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_heads_after_a_fetch() {
        assert_eq!(head_decision(true, "abc", "def").unwrap(), HeadAvailability::Present);
        // Force-pushed fork: the requested commit is gone and the PR moved on.
        assert_eq!(
            head_decision(false, "1111111111112222", "333333333333").unwrap(),
            HeadAvailability::Moved { current: "333333333333".into() }
        );
        // Same head (Bitbucket's short hash) but the commit cannot be fetched: an explicit error.
        let err = head_decision(false, "1111111111112222", "111111111111").unwrap_err();
        assert!(err.to_string().contains("no longer available"), "{err}");
        assert!(head_decision(false, "abc", "").is_err(), "unknown current head");
    }
    #[test]
    fn local_path_validation() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("r");
        std::fs::create_dir_all(&repo).unwrap();
        assert!(validate_local_path(&[root.path().to_path_buf()], repo.to_str().unwrap()).is_err(), "not a git repo");
        std::process::Command::new("git").args(["init", "-q"]).current_dir(&repo).status().unwrap();
        assert!(validate_local_path(&[root.path().to_path_buf()], repo.to_str().unwrap()).is_ok());
        let other = tempfile::tempdir().unwrap();
        let e = validate_local_path(&[other.path().to_path_buf()], repo.to_str().unwrap()).unwrap_err();
        assert!(matches!(e, MantisError::Forbidden(_)));
        assert!(validate_local_path(&[root.path().to_path_buf()], "relative/path").is_err());
        let sneaky = format!("{}/../{}", other.path().display(), repo.strip_prefix("/").unwrap().display());
        assert!(validate_local_path(&[other.path().to_path_buf()], &sneaky).is_err(), "`..` resolved before check");
    }
}
