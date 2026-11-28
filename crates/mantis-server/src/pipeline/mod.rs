//! Job pipelines that use repository intelligence (`mantis-git`,
//! `mantis-intel`) and, for reviews, the agent engine (`mantis-agents`,
//! `mantis-ai`, behind the `review-pipeline` feature).

pub mod index;
pub mod knowledge;
pub mod review;
pub mod sink;

use async_trait::async_trait;
use mantis_core::{RepoId, Result, SearchHit};
use mantis_db::PgSearch;
use mantis_git::GitRepo;

/// Adapter: Postgres FTS + trigram search as mantis-intel's `SearchBackend`.
pub struct PgSearchBackend(pub PgSearch);

#[async_trait]
impl mantis_intel::SearchBackend for PgSearchBackend {
    async fn search(&self, repo: RepoId, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        self.0.search_chunks(repo, query, limit).await
    }
}

/// Resolve a branch name in a work-tree or bare clone.
pub fn resolve_branch(git: &GitRepo, branch: &str) -> Result<String> {
    let candidates = [
        branch.to_string(),
        format!("refs/heads/{branch}"),
        format!("refs/remotes/origin/{branch}"),
        format!("origin/{branch}"),
    ];
    let mut last = None;
    for c in candidates {
        match git.resolve(&c) {
            Ok(s) => return Ok(s),
            Err(e) => last = Some(e),
        }
    }
    Err(last.expect("at least one candidate"))
}

/// README at the repository root, if any (for knowledge generation).
pub fn read_readme(git: &GitRepo, sha: &str) -> Option<String> {
    for name in ["README.md", "README", "readme.md", "README.rst", "README.txt"] {
        if let Ok(Some(b)) = git.read_file(sha, name) {
            return Some(String::from_utf8_lossy(&b).into_owned());
        }
    }
    None
}
