use super::{git_err, ChangedPath, GitRepo};
use git2::{Delta, Diff, DiffFindOptions, DiffOptions, Patch, Repository};
use mantis_core::{ChangeSet, DiffLine, DiffLineKind, FileChangeKind, FileDiff, Hunk, Result};

fn tree_diff<'r>(repo: &'r Repository, base: git2::Oid, head: git2::Oid) -> Result<Diff<'r>> {
    let old = repo.find_commit(base).and_then(|c| c.tree()).map_err(git_err)?;
    let new = repo.find_commit(head).and_then(|c| c.tree()).map_err(git_err)?;
    let mut opts = DiffOptions::new();
    opts.context_lines(3).interhunk_lines(0).ignore_submodules(true);
    let mut diff = repo.diff_tree_to_tree(Some(&old), Some(&new), Some(&mut opts)).map_err(git_err)?;
    let mut find = DiffFindOptions::new();
    find.renames(true);
    diff.find_similar(Some(&mut find)).map_err(git_err)?;
    Ok(diff)
}

fn change_kind(status: Delta) -> Option<FileChangeKind> {
    Some(match status {
        Delta::Added | Delta::Copied => FileChangeKind::Added,
        Delta::Deleted => FileChangeKind::Deleted,
        Delta::Renamed => FileChangeKind::Renamed,
        Delta::Modified | Delta::Typechange => FileChangeKind::Modified,
        _ => return None,
    })
}

fn path_str(p: Option<&std::path::Path>) -> Option<String> {
    p.map(|p| p.to_string_lossy().replace('\\', "/"))
}

fn delta_paths(delta: &git2::DiffDelta<'_>) -> Option<(FileChangeKind, String, Option<String>)> {
    if delta.old_file().mode() == git2::FileMode::Commit || delta.new_file().mode() == git2::FileMode::Commit {
        return None;
    }
    let kind = change_kind(delta.status())?;
    let old = path_str(delta.old_file().path());
    let new = path_str(delta.new_file().path());
    let path = match kind {
        FileChangeKind::Deleted => old.clone()?,
        _ => new.or_else(|| old.clone())?,
    };
    let old_path = if kind == FileChangeKind::Renamed { old } else { None };
    Some((kind, path, old_path))
}

pub(super) fn changed_paths(git: &GitRepo, base: &str, head: &str) -> Result<Vec<ChangedPath>> {
    let repo = git.repo()?;
    let (b, h) = (GitRepo::commit_oid(&repo, base)?, GitRepo::commit_oid(&repo, head)?);
    let diff = tree_diff(&repo, b, h)?;
    Ok(diff
        .deltas()
        .filter_map(|d| delta_paths(&d))
        .map(|(change, path, old_path)| ChangedPath { path, old_path, change })
        .collect())
}

fn strip_eol(bytes: &[u8]) -> String {
    let mut s = String::from_utf8_lossy(bytes).into_owned();
    if s.ends_with('\n') {
        s.pop();
        if s.ends_with('\r') {
            s.pop();
        }
    }
    s
}

pub(super) fn diff(git: &GitRepo, base: &str, head: &str) -> Result<ChangeSet> {
    let repo = git.repo()?;
    let (b, h) = (GitRepo::commit_oid(&repo, base)?, GitRepo::commit_oid(&repo, head)?);
    let diff = tree_diff(&repo, b, h)?;
    let mut files = Vec::new();
    for idx in 0..diff.deltas().len() {
        let Some(delta) = diff.get_delta(idx) else { continue };
        let Some((change, path, old_path)) = delta_paths(&delta) else { continue };
        let patch = Patch::from_diff(&diff, idx).map_err(git_err)?;
        let mut fd = FileDiff {
            path,
            old_path,
            change,
            is_binary: delta.flags().is_binary(),
            additions: 0,
            deletions: 0,
            hunks: Vec::new(),
        };
        if let Some(patch) = patch {
            let pd = patch.delta();
            if pd.flags().is_binary() || pd.old_file().is_binary() || pd.new_file().is_binary() {
                fd.is_binary = true;
            }
            if !fd.is_binary {
                for hi in 0..patch.num_hunks() {
                    let (hunk, n_lines) = patch.hunk(hi).map_err(git_err)?;
                    let mut lines = Vec::with_capacity(n_lines);
                    for li in 0..n_lines {
                        let line = patch.line_in_hunk(hi, li).map_err(git_err)?;
                        let kind = match line.origin() {
                            ' ' => DiffLineKind::Context,
                            '+' => DiffLineKind::Added,
                            '-' => DiffLineKind::Removed,
                            _ => continue, // EOF-newline markers etc.
                        };
                        match kind {
                            DiffLineKind::Added => fd.additions += 1,
                            DiffLineKind::Removed => fd.deletions += 1,
                            DiffLineKind::Context => {}
                        }
                        lines.push(DiffLine {
                            kind,
                            old_line: if kind == DiffLineKind::Added { None } else { line.old_lineno() },
                            new_line: if kind == DiffLineKind::Removed { None } else { line.new_lineno() },
                            content: strip_eol(line.content()),
                        });
                    }
                    fd.hunks.push(Hunk {
                        old_start: hunk.old_start(),
                        old_lines: hunk.old_lines(),
                        new_start: hunk.new_start(),
                        new_lines: hunk.new_lines(),
                        header: strip_eol(hunk.header()),
                        lines,
                    });
                }
            }
        }
        files.push(fd);
    }
    Ok(ChangeSet { base_sha: b.to_string(), head_sha: h.to_string(), files })
}
