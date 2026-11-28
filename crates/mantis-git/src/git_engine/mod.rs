//! `GitRepo`: a `Send + Sync` handle on a local repository (bare or normal).
//!
//! The handle only stores the path; a fresh `git2::Repository` is opened per
//! operation (cheap, and avoids `git2::Repository: !Sync`).

mod diff;
mod net;

use git2::{BranchType, ObjectType, Oid, Repository, RepositoryOpenFlags, Sort, TreeWalkMode, TreeWalkResult};
use mantis_core::{FileChangeKind, MantisError, Result};
use std::ffi::OsStr;
use std::fmt::Display;
use std::path::{Component, Path, PathBuf};

/// HTTPS token credential (GitHub App installation token, PAT, ...).
#[derive(Clone)]
pub struct GitAuth {
    pub token: String,
}

impl std::fmt::Debug for GitAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GitAuth { token: \"***\" }")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    /// Repository-relative path with `/` separators.
    pub path: String,
    /// Blob size in bytes.
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchInfo {
    pub name: String,
    pub sha: String,
    pub is_head: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitInfo {
    pub sha: String,
    pub summary: String,
    pub author: String,
    /// Commit time, seconds since the Unix epoch.
    pub time: i64,
}

/// A changed path between two commits, without content (cheap; used by the
/// incremental indexer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedPath {
    pub path: String,
    pub old_path: Option<String>,
    pub change: FileChangeKind,
}

const MODE_LINK: i32 = 0o120000;
const MODE_COMMIT: i32 = 0o160000;
const MODE_EXEC: i32 = 0o100755;

pub(crate) fn git_err(e: impl Display) -> MantisError {
    MantisError::Git(e.to_string())
}

/// A local git repository. Cloneable and shareable across threads.
#[derive(Debug, Clone)]
pub struct GitRepo {
    path: PathBuf,
}

impl GitRepo {
    /// Open an existing repository (bare or with a work tree) at exactly `path`
    /// (parent directories are not searched).
    pub fn open(path: &Path) -> Result<Self> {
        let repo = GitRepo { path: path.to_path_buf() };
        repo.repo()?;
        Ok(repo)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn repo(&self) -> Result<Repository> {
        Repository::open_ext(&self.path, RepositoryOpenFlags::NO_SEARCH, std::iter::empty::<&OsStr>())
            .map_err(|e| MantisError::Git(format!("open {}: {}", self.path.display(), e.message())))
    }

    /// Clone `url` into `dest` (bare) or, when `dest` already holds a
    /// repository, fetch all heads (and GitHub `refs/pull/*/head`) into it.
    pub async fn clone_or_fetch(url: &str, dest: &Path, auth: Option<&GitAuth>) -> Result<Self> {
        net::clone_or_fetch(url, dest, auth).await
    }

    /// Fetch one refspec from `origin` (e.g. `+refs/pull/12/head:refs/pull/12/head`).
    pub async fn fetch_ref(&self, refspec: &str, auth: Option<&GitAuth>) -> Result<()> {
        net::fetch_ref(self, refspec, auth).await
    }

    fn commit_oid(repo: &Repository, rev: &str) -> Result<Oid> {
        if rev.is_empty() {
            return Err(MantisError::Invalid("empty revision".into()));
        }
        let obj = repo.revparse_single(rev).map_err(|e| MantisError::Git(format!("resolve {rev}: {}", e.message())))?;
        let commit = obj.peel_to_commit().map_err(|e| MantisError::Git(format!("{rev} is not a commit: {}", e.message())))?;
        Ok(commit.id())
    }

    /// Resolve any revision expression to a full commit sha.
    pub fn resolve(&self, rev: &str) -> Result<String> {
        let repo = self.repo()?;
        Ok(Self::commit_oid(&repo, rev)?.to_string())
    }

    /// Name of the default branch (`main`, `master`, ...).
    pub fn default_branch(&self) -> Result<String> {
        let repo = self.repo()?;
        for (reference, prefix) in [("refs/remotes/origin/HEAD", "refs/remotes/origin/"), ("HEAD", "refs/heads/")] {
            if let Ok(r) = repo.find_reference(reference) {
                if let Some(target) = r.symbolic_target() {
                    if let Some(name) = target.strip_prefix(prefix) {
                        return Ok(name.to_string());
                    }
                }
            }
        }
        // Detached HEAD: fall back to the conventional names if present.
        for name in ["main", "master"] {
            if repo.find_branch(name, BranchType::Local).is_ok() {
                return Ok(name.to_string());
            }
        }
        Err(MantisError::Git("cannot determine default branch".into()))
    }

    /// Local branches, plus remote-tracking `origin/*` branches that have no
    /// local counterpart (reported without the `origin/` prefix).
    pub fn branches(&self) -> Result<Vec<BranchInfo>> {
        let repo = self.repo()?;
        let head_name = repo
            .find_reference("HEAD")
            .ok()
            .and_then(|r| r.symbolic_target().map(|t| t.trim_start_matches("refs/heads/").to_string()));
        let mut out: Vec<BranchInfo> = Vec::new();
        for kind in [BranchType::Local, BranchType::Remote] {
            for item in repo.branches(Some(kind)).map_err(git_err)? {
                let (branch, _) = item.map_err(git_err)?;
                let Some(raw) = branch.name().ok().flatten() else { continue };
                let name = match kind {
                    BranchType::Local => raw.to_string(),
                    BranchType::Remote => match raw.strip_prefix("origin/") {
                        Some(n) if n != "HEAD" => n.to_string(),
                        _ => continue,
                    },
                };
                if out.iter().any(|b| b.name == name) {
                    continue;
                }
                let Some(oid) = branch.get().peel_to_commit().ok().map(|c| c.id()) else { continue };
                out.push(BranchInfo {
                    is_head: kind == BranchType::Local && head_name.as_deref() == Some(name.as_str()),
                    name,
                    sha: oid.to_string(),
                });
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn walk_blobs(repo: &Repository, sha: &str, mut f: impl FnMut(String, Oid, i32)) -> Result<()> {
        let commit = repo.find_commit(Self::commit_oid(repo, sha)?).map_err(git_err)?;
        let tree = commit.tree().map_err(git_err)?;
        tree.walk(TreeWalkMode::PreOrder, |root, entry| {
            let mode = entry.filemode();
            if entry.kind() == Some(ObjectType::Blob) && mode != MODE_LINK && mode != MODE_COMMIT {
                if let Some(name) = entry.name() {
                    f(format!("{root}{name}"), entry.id(), mode);
                }
            }
            TreeWalkResult::Ok
        })
        .map_err(git_err)
    }

    /// All regular files (blobs) of a commit. Submodules and symlinks are skipped.
    pub fn list_files(&self, sha: &str) -> Result<Vec<TreeEntry>> {
        let repo = self.repo()?;
        let odb = repo.odb().map_err(git_err)?;
        let mut out = Vec::new();
        let mut err = None;
        Self::walk_blobs(&repo, sha, |path, oid, _| match odb.read_header(oid) {
            Ok((size, _)) => out.push(TreeEntry { path, size: size as u64 }),
            Err(e) => err = Some(git_err(e)),
        })?;
        if let Some(e) = err {
            return Err(e);
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    fn read_in(repo: &Repository, tree: &git2::Tree<'_>, path: &str) -> Result<Option<Vec<u8>>> {
        let entry = match tree.get_path(Path::new(path)) {
            Ok(e) => e,
            Err(e) if e.code() == git2::ErrorCode::NotFound => return Ok(None),
            Err(e) => return Err(git_err(e)),
        };
        if entry.kind() != Some(ObjectType::Blob) {
            return Ok(None);
        }
        let blob = repo.find_blob(entry.id()).map_err(git_err)?;
        Ok(Some(blob.content().to_vec()))
    }

    /// File contents at a commit, or `None` if the path is not a file there.
    pub fn read_file(&self, sha: &str, path: &str) -> Result<Option<Vec<u8>>> {
        let repo = self.repo()?;
        let tree = repo.find_commit(Self::commit_oid(&repo, sha)?).and_then(|c| c.tree()).map_err(git_err)?;
        Self::read_in(&repo, &tree, path)
    }

    /// Batch variant of [`read_file`](Self::read_file) that opens the repository once.
    pub fn read_files(&self, sha: &str, paths: &[String]) -> Result<Vec<Option<Vec<u8>>>> {
        let repo = self.repo()?;
        let tree = repo.find_commit(Self::commit_oid(&repo, sha)?).and_then(|c| c.tree()).map_err(git_err)?;
        paths.iter().map(|p| Self::read_in(&repo, &tree, p)).collect()
    }

    /// Full diff `base..head` with hunks, line numbers, rename detection and binary flags.
    pub fn diff(&self, base: &str, head: &str) -> Result<mantis_core::ChangeSet> {
        diff::diff(self, base, head)
    }

    /// Paths changed between two commits (rename-aware), without content.
    pub fn changed_paths(&self, base: &str, head: &str) -> Result<Vec<ChangedPath>> {
        diff::changed_paths(self, base, head)
    }

    pub fn merge_base(&self, a: &str, b: &str) -> Result<String> {
        let repo = self.repo()?;
        let (oa, ob) = (Self::commit_oid(&repo, a)?, Self::commit_oid(&repo, b)?);
        Ok(repo.merge_base(oa, ob).map_err(git_err)?.to_string())
    }

    /// Up to `limit` commits reachable from `rev`, newest first.
    pub fn commits(&self, rev: &str, limit: usize) -> Result<Vec<CommitInfo>> {
        let repo = self.repo()?;
        let start = Self::commit_oid(&repo, rev)?;
        let mut walk = repo.revwalk().map_err(git_err)?;
        walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME).map_err(git_err)?;
        walk.push(start).map_err(git_err)?;
        let mut out = Vec::new();
        for oid in walk.take(limit) {
            let commit = repo.find_commit(oid.map_err(git_err)?).map_err(git_err)?;
            out.push(CommitInfo {
                sha: commit.id().to_string(),
                summary: String::from_utf8_lossy(commit.summary_bytes().unwrap_or_default()).into_owned(),
                author: String::from_utf8_lossy(commit.author().name_bytes()).into_owned(),
                time: commit.time().seconds(),
            });
        }
        Ok(out)
    }

    /// Write every regular file of commit `sha` under `dest` (which must be
    /// empty or not exist). Symlinks and submodules are skipped; any path that
    /// could escape `dest` aborts the export.
    pub fn export_tree(&self, sha: &str, dest: &Path) -> Result<()> {
        if dest.exists() {
            let mut it = std::fs::read_dir(dest).map_err(|e| MantisError::Git(format!("export dest: {e}")))?;
            if it.next().is_some() {
                return Err(MantisError::Invalid(format!("export destination {} is not empty", dest.display())));
            }
        }
        std::fs::create_dir_all(dest).map_err(|e| MantisError::Git(format!("create {}: {e}", dest.display())))?;
        let repo = self.repo()?;
        let mut files = Vec::new();
        Self::walk_blobs(&repo, sha, |path, oid, mode| files.push((path, oid, mode)))?;
        for (path, oid, mode) in files {
            let rel = safe_relative(&path).ok_or_else(|| MantisError::Invalid(format!("refusing unsafe path in tree: {path:?}")))?;
            let target = dest.join(rel);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| MantisError::Git(format!("create {}: {e}", parent.display())))?;
            }
            let blob = repo.find_blob(oid).map_err(git_err)?;
            std::fs::write(&target, blob.content()).map_err(|e| MantisError::Git(format!("write {}: {e}", target.display())))?;
            #[cfg(unix)]
            if mode == MODE_EXEC {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755));
            }
            #[cfg(not(unix))]
            let _ = mode;
        }
        Ok(())
    }
}

/// Validate a tree path: only normal components, no `..`, no absolute paths,
/// no `.git` directory, no backslashes or NULs.
pub(crate) fn safe_relative(path: &str) -> Option<PathBuf> {
    if path.is_empty() || path.contains('\\') || path.contains('\0') {
        return None;
    }
    let p = Path::new(path);
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(s) if !s.eq_ignore_ascii_case(".git") => out.push(s),
            _ => return None,
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::safe_relative;

    #[test]
    fn rejects_escaping_paths() {
        assert!(safe_relative("a/b.txt").is_some());
        assert!(safe_relative("../x").is_none());
        assert!(safe_relative("a/../../x").is_none());
        assert!(safe_relative("/etc/passwd").is_none());
        assert!(safe_relative(".git/config").is_none());
        assert!(safe_relative("a\\..\\b").is_none());
        assert!(safe_relative("").is_none());
    }
}
