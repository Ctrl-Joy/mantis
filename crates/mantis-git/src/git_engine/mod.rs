//! `GitRepo`: a `Send + Sync` handle on a local repository (bare or normal).
//!
//! Local operations use gitoxide (`gix`, pure Rust). The handle keeps a
//! `gix::ThreadSafeRepository` and hands out a cheap thread-local
//! `gix::Repository` per operation. Objects written by an external `git fetch`
//! are picked up automatically (the object database refreshes packs on miss).

mod diff;
mod net;

use gix::bstr::ByteSlice;
use gix::ObjectId;
use mantis_core::{FileChangeKind, MantisError, Result};
use std::fmt::Display;
use std::path::{Component, Path, PathBuf};

/// HTTPS token credential (GitHub App installation token, PAT, GitLab /
/// Bitbucket access token, ...), sent as HTTP Basic `username:token`.
#[derive(Clone, Default)]
pub struct GitAuth {
    pub token: String,
    /// Basic-auth username; `None` = `x-access-token` (GitHub). GitLab accepts
    /// any non-empty name (`oauth2`); Bitbucket access tokens use `x-token-auth`.
    pub username: Option<String>,
}

impl GitAuth {
    pub fn token(token: impl Into<String>) -> Self {
        Self { token: token.into(), username: None }
    }
    pub fn basic(username: impl Into<String>, token: impl Into<String>) -> Self {
        Self { token: token.into(), username: Some(username.into()) }
    }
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

pub(crate) fn git_err(e: impl Display) -> MantisError {
    MantisError::Git(e.to_string())
}

/// A local git repository. Cloneable and shareable across threads.
#[derive(Clone)]
pub struct GitRepo {
    path: PathBuf,
    inner: gix::ThreadSafeRepository,
}

impl std::fmt::Debug for GitRepo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitRepo").field("path", &self.path).finish()
    }
}

/// A regular file entry of a tree walk.
pub(crate) struct BlobEntry {
    pub path: String,
    pub id: ObjectId,
}

impl GitRepo {
    /// Open an existing repository (bare or with a work tree) at exactly `path`
    /// (parent directories are not searched). Global and system git config are
    /// ignored so behaviour does not depend on the host.
    pub fn open(path: &Path) -> Result<Self> {
        let inner =
            gix::open_opts(path, gix::open::Options::isolated()).map_err(|e| MantisError::Git(format!("open {}: {e}", path.display())))?;
        Ok(GitRepo { path: path.to_path_buf(), inner: inner.into() })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn repo(&self) -> gix::Repository {
        let mut repo = self.inner.to_thread_local();
        // Large blobs are read once; keep memory bounded.
        repo.object_cache_size_if_unset(4 * 1024 * 1024);
        repo
    }

    pub(crate) fn is_bare(&self) -> bool {
        self.repo().is_bare()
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

    /// Fetch one refspec from `url` (e.g. a fork's branch) into this repository.
    pub async fn fetch_from(&self, url: &str, refspec: &str, auth: Option<&GitAuth>) -> Result<()> {
        net::fetch_from(self, url, refspec, auth).await
    }

    pub(crate) fn commit_oid(repo: &gix::Repository, rev: &str) -> Result<ObjectId> {
        if rev.is_empty() {
            return Err(MantisError::Invalid("empty revision".into()));
        }
        let id = repo.rev_parse_single(rev).map_err(|e| MantisError::Git(format!("resolve {rev}: {e}")))?;
        let commit = id.object().map_err(git_err)?.peel_to_commit().map_err(|e| MantisError::Git(format!("{rev} is not a commit: {e}")))?;
        Ok(commit.id)
    }

    pub(crate) fn tree_of<'r>(repo: &'r gix::Repository, rev: &str) -> Result<gix::Tree<'r>> {
        let oid = Self::commit_oid(repo, rev)?;
        repo.find_commit(oid).map_err(git_err)?.tree().map_err(git_err)
    }

    /// Resolve any revision expression to a full commit sha.
    pub fn resolve(&self, rev: &str) -> Result<String> {
        Ok(Self::commit_oid(&self.repo(), rev)?.to_string())
    }

    /// Name of the default branch (`main`, `master`, ...).
    pub fn default_branch(&self) -> Result<String> {
        let repo = self.repo();
        for (reference, prefix) in [("refs/remotes/origin/HEAD", "refs/remotes/origin/"), ("HEAD", "refs/heads/")] {
            if let Ok(Some(r)) = repo.try_find_reference(reference) {
                if let gix::refs::TargetRef::Symbolic(target) = r.target() {
                    if let Some(name) = target.as_bstr().to_str().ok().and_then(|t| t.strip_prefix(prefix)) {
                        return Ok(name.to_string());
                    }
                }
            }
        }
        // Detached HEAD: fall back to the conventional names if present.
        for name in ["main", "master"] {
            if matches!(repo.try_find_reference(format!("refs/heads/{name}").as_str()), Ok(Some(_))) {
                return Ok(name.to_string());
            }
        }
        Err(MantisError::Git("cannot determine default branch".into()))
    }

    /// Local branches, plus remote-tracking `origin/*` branches that have no
    /// local counterpart (reported without the `origin/` prefix).
    pub fn branches(&self) -> Result<Vec<BranchInfo>> {
        let repo = self.repo();
        let head_name = repo
            .head_name()
            .ok()
            .flatten()
            .and_then(|n| n.as_bstr().to_str().ok().and_then(|s| s.strip_prefix("refs/heads/")).map(str::to_string));
        let platform = repo.references().map_err(git_err)?;
        let mut out: Vec<BranchInfo> = Vec::new();
        for (local, iter) in [(true, platform.local_branches().map_err(git_err)?), (false, platform.remote_branches().map_err(git_err)?)] {
            for item in iter {
                let mut reference = item.map_err(git_err)?;
                let Ok(full) = reference.name().as_bstr().to_str().map(str::to_string) else { continue };
                let name = if local {
                    match full.strip_prefix("refs/heads/") {
                        Some(n) => n.to_string(),
                        None => continue,
                    }
                } else {
                    match full.strip_prefix("refs/remotes/origin/") {
                        Some(n) if n != "HEAD" => n.to_string(),
                        _ => continue,
                    }
                };
                if out.iter().any(|b| b.name == name) {
                    continue;
                }
                let Ok(commit) = reference.peel_to_commit() else { continue };
                out.push(BranchInfo { is_head: local && head_name.as_deref() == Some(name.as_str()), name, sha: commit.id.to_string() });
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    /// All regular-file entries (blobs; no symlinks or submodules) of a tree.
    /// Paths that are not valid UTF-8 are skipped: a lossy conversion could
    /// alias two distinct git paths to one name.
    pub(crate) fn walk_blobs(tree: &gix::Tree<'_>) -> Result<Vec<BlobEntry>> {
        Ok(Self::walk_raw_blobs(tree)?
            .into_iter()
            .filter_map(|(raw, id, _)| Some(BlobEntry { path: String::from_utf8(raw).ok()?, id }))
            .collect())
    }

    /// Like [`Self::walk_blobs`], but keeps every path as raw bytes (git paths
    /// need not be UTF-8).
    fn walk_raw_blobs(tree: &gix::Tree<'_>) -> Result<Vec<(Vec<u8>, ObjectId, bool)>> {
        let mut recorder = gix::traverse::tree::Recorder::default();
        tree.traverse().breadthfirst(&mut recorder).map_err(git_err)?;
        Ok(recorder
            .records
            .into_iter()
            .filter(|e| e.mode.is_blob())
            .map(|e| (Vec::from(e.filepath.as_slice()), e.oid, e.mode.is_executable()))
            .collect())
    }

    /// All regular files (blobs) of a commit. Submodules and symlinks are skipped.
    pub fn list_files(&self, sha: &str) -> Result<Vec<TreeEntry>> {
        let repo = self.repo();
        let tree = Self::tree_of(&repo, sha)?;
        let mut out = Vec::new();
        for entry in Self::walk_blobs(&tree)? {
            let header = repo.find_header(entry.id).map_err(git_err)?;
            out.push(TreeEntry { path: entry.path, size: header.size() });
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    fn read_in(tree: &gix::Tree<'_>, path: &str) -> Result<Option<Vec<u8>>> {
        if path.is_empty() {
            return Ok(None);
        }
        let Some(entry) = tree.lookup_entry_by_path(path).map_err(git_err)? else { return Ok(None) };
        if !(entry.mode().is_blob() || entry.mode().is_link()) {
            return Ok(None);
        }
        let object = entry.object().map_err(git_err)?;
        Ok(Some(object.detach().data))
    }

    /// File contents at a commit, or `None` if the path is not a file there.
    pub fn read_file(&self, sha: &str, path: &str) -> Result<Option<Vec<u8>>> {
        let repo = self.repo();
        let tree = Self::tree_of(&repo, sha)?;
        Self::read_in(&tree, path)
    }

    /// Git mode of a regular file at a commit (`100644` or `100755`), or
    /// `None` if the path is not a regular file there.
    pub fn file_mode(&self, sha: &str, path: &str) -> Result<Option<&'static str>> {
        let repo = self.repo();
        let tree = Self::tree_of(&repo, sha)?;
        let Some(entry) = tree.lookup_entry_by_path(path).map_err(git_err)? else { return Ok(None) };
        let mode = entry.mode();
        Ok(match (mode.is_blob(), mode.is_executable()) {
            (true, true) => Some("100755"),
            (true, false) => Some("100644"),
            _ => None,
        })
    }

    /// Batch variant of [`read_file`](Self::read_file) that resolves the tree once.
    pub fn read_files(&self, sha: &str, paths: &[String]) -> Result<Vec<Option<Vec<u8>>>> {
        let repo = self.repo();
        let tree = Self::tree_of(&repo, sha)?;
        paths.iter().map(|p| Self::read_in(&tree, p)).collect()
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
        let repo = self.repo();
        let (oa, ob) = (Self::commit_oid(&repo, a)?, Self::commit_oid(&repo, b)?);
        repo.merge_base(oa, ob)
            .map_err(git_err)?
            .map(|id| id.to_string())
            .ok_or_else(|| MantisError::Git(format!("no merge base between {a} and {b}")))
    }

    /// Up to `limit` commits reachable from `rev`, newest first.
    pub fn commits(&self, rev: &str, limit: usize) -> Result<Vec<CommitInfo>> {
        let repo = self.repo();
        let start = Self::commit_oid(&repo, rev)?;
        let walk = repo.rev_walk([start]).sorting(gix::revision::walk::Sorting::ByCommitTime(Default::default())).all().map_err(git_err)?;
        let mut out = Vec::new();
        for info in walk.take(limit) {
            let info = info.map_err(git_err)?;
            let commit = repo.find_commit(info.id).map_err(git_err)?;
            let summary = commit.message().map(|m| m.summary().to_str_lossy().into_owned()).unwrap_or_default();
            let (author, time) = match commit.author() {
                Ok(sig) => (sig.name.to_str_lossy().into_owned(), sig.time().map(|t| t.seconds).unwrap_or(0)),
                Err(_) => (String::new(), 0),
            };
            out.push(CommitInfo { sha: info.id.to_string(), summary, author, time });
        }
        Ok(out)
    }

    /// Write every regular file of commit `sha` under `dest` (which must be
    /// empty or not exist). Symlinks and submodules are skipped; any path that
    /// could escape `dest` aborts the export. Paths are exported byte-for-byte
    /// on Unix, so non-UTF-8 names are kept; elsewhere such a path is an error
    /// rather than a silently incomplete export.
    pub fn export_tree(&self, sha: &str, dest: &Path) -> Result<()> {
        if dest.exists() {
            let mut it = std::fs::read_dir(dest).map_err(|e| MantisError::Git(format!("export dest: {e}")))?;
            if it.next().is_some() {
                return Err(MantisError::Invalid(format!("export destination {} is not empty", dest.display())));
            }
        }
        std::fs::create_dir_all(dest).map_err(|e| MantisError::Git(format!("create {}: {e}", dest.display())))?;
        let repo = self.repo();
        let tree = Self::tree_of(&repo, sha)?;
        for (raw, id, executable) in Self::walk_raw_blobs(&tree)? {
            let shown = String::from_utf8_lossy(&raw).into_owned();
            let rel = safe_relative_bytes(&raw)
                .ok_or_else(|| MantisError::Invalid(format!("refusing unsafe or unrepresentable path in tree: {shown:?}")))?;
            let target = dest.join(rel);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| MantisError::Git(format!("create {}: {e}", parent.display())))?;
            }
            let blob = repo.find_object(id).map_err(git_err)?;
            std::fs::write(&target, &blob.data).map_err(|e| MantisError::Git(format!("write {}: {e}", target.display())))?;
            #[cfg(unix)]
            if executable {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755));
            }
        }
        Ok(())
    }
}

/// Validate a raw git tree path for export: only normal components, no `..`,
/// no absolute paths, no `.git` directory, no backslashes or NULs. On Unix
/// any other bytes are a valid file name; elsewhere the path must be UTF-8.
pub(crate) fn safe_relative_bytes(raw: &[u8]) -> Option<PathBuf> {
    if raw.is_empty() || raw.contains(&b'\\') || raw.contains(&0) {
        return None;
    }
    #[cfg(unix)]
    let path = {
        use std::os::unix::ffi::OsStrExt;
        Path::new(std::ffi::OsStr::from_bytes(raw))
    };
    #[cfg(not(unix))]
    let path = Path::new(std::str::from_utf8(raw).ok()?);
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::Normal(s) if !s.eq_ignore_ascii_case(".git") => out.push(s),
            _ => return None,
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::safe_relative_bytes as safe;

    #[test]
    fn rejects_escaping_paths() {
        assert!(safe(b"a/b.txt").is_some());
        assert!(safe(b"../x").is_none());
        assert!(safe(b"a/../../x").is_none());
        assert!(safe(b"/etc/passwd").is_none());
        assert!(safe(b".git/config").is_none());
        assert!(safe(b"a\\..\\b").is_none());
        assert!(safe(b"").is_none());
    }
}
