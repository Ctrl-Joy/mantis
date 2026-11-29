//! Tree-to-tree diffs on gitoxide: rename-aware change detection
//! (`gix::diff::tree_with_rewrites`, 50% similarity like `git diff -M`) and
//! line diffs (imara-diff, Myers + slider post-processing) grouped into
//! git-style hunks with 3 lines of context.

use super::{git_err, ChangedPath, GitRepo};
use gix::bstr::ByteSlice;
use gix::diff::blob::{Algorithm, Diff as LineDiff, InternedInput};
use gix::object::tree::diff::ChangeDetached as Change;
use gix::objs::tree::EntryMode;
use gix::ObjectId;
use mantis_core::{ChangeSet, DiffLine, DiffLineKind, FileChangeKind, FileDiff, Hunk, Result};

const CONTEXT: u32 = 3;
/// git's `buffer_is_binary`: a NUL byte in the first 8000 bytes.
const BINARY_SNIFF: usize = 8000;
/// git truncates hunk-header function context to 80 bytes.
const FUNCNAME_MAX: usize = 80;

struct Delta {
    change: FileChangeKind,
    path: String,
    old_path: Option<String>,
    old_id: Option<ObjectId>,
    new_id: Option<ObjectId>,
}

/// Files only: blobs and symlinks. Trees and submodules (commits) are skipped.
fn is_file(mode: EntryMode) -> bool {
    !mode.is_tree() && !mode.is_commit()
}

fn deltas(repo: &gix::Repository, base: &str, head: &str) -> Result<(ObjectId, ObjectId, Vec<Delta>)> {
    let (b, h) = (GitRepo::commit_oid(repo, base)?, GitRepo::commit_oid(repo, head)?);
    let old = repo.find_commit(b).map_err(git_err)?.tree().map_err(git_err)?;
    let new = repo.find_commit(h).map_err(git_err)?.tree().map_err(git_err)?;
    let opts = gix::diff::Options::default().with_rewrites(Some(gix::diff::Rewrites::default()));
    let changes = repo.diff_tree_to_tree(&old, &new, opts).map_err(git_err)?;
    let path = |p: &gix::bstr::BStr| p.to_str_lossy().into_owned();
    let mut out = Vec::new();
    for change in changes {
        let delta = match change {
            Change::Addition { entry_mode, id, location, .. } if is_file(entry_mode) => {
                Delta { change: FileChangeKind::Added, path: path(location.as_ref()), old_path: None, old_id: None, new_id: Some(id) }
            }
            Change::Deletion { entry_mode, id, location, .. } if is_file(entry_mode) => {
                Delta { change: FileChangeKind::Deleted, path: path(location.as_ref()), old_path: None, old_id: Some(id), new_id: None }
            }
            Change::Modification { previous_entry_mode, previous_id, entry_mode, id, location } => {
                let path = path(location.as_ref());
                match (is_file(previous_entry_mode), is_file(entry_mode)) {
                    (true, true) => {
                        Delta { change: FileChangeKind::Modified, path, old_path: None, old_id: Some(previous_id), new_id: Some(id) }
                    }
                    // A file replaced a submodule (or the reverse) at the same path:
                    // keep the file side, as `git diff` does.
                    (false, true) => Delta { change: FileChangeKind::Added, path, old_path: None, old_id: None, new_id: Some(id) },
                    (true, false) => {
                        Delta { change: FileChangeKind::Deleted, path, old_path: None, old_id: Some(previous_id), new_id: None }
                    }
                    (false, false) => continue,
                }
            }
            Change::Rewrite { source_location, source_entry_mode, source_id, entry_mode, id, copy, location, .. }
                if is_file(source_entry_mode) && is_file(entry_mode) =>
            {
                if copy {
                    Delta { change: FileChangeKind::Added, path: path(location.as_ref()), old_path: None, old_id: None, new_id: Some(id) }
                } else {
                    Delta {
                        change: FileChangeKind::Renamed,
                        path: path(location.as_ref()),
                        old_path: Some(path(source_location.as_ref())),
                        old_id: Some(source_id),
                        new_id: Some(id),
                    }
                }
            }
            _ => continue,
        };
        out.push(delta);
    }
    // Same order as `git diff`: by path.
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok((b, h, out))
}

pub(super) fn changed_paths(git: &GitRepo, base: &str, head: &str) -> Result<Vec<ChangedPath>> {
    let repo = git.repo();
    let (_, _, deltas) = deltas(&repo, base, head)?;
    Ok(deltas.into_iter().map(|d| ChangedPath { path: d.path, old_path: d.old_path, change: d.change }).collect())
}

fn blob(repo: &gix::Repository, id: Option<ObjectId>) -> Result<Vec<u8>> {
    match id {
        Some(id) => Ok(repo.find_object(id).map_err(git_err)?.detach().data),
        None => Ok(Vec::new()),
    }
}

/// Blobs above this size get a metadata-only entry (no line hunks); git uses
/// the same default for `core.bigFileThreshold`.
const MAX_DIFF_BLOB_BYTES: u64 = 512 * 1024 * 1024;

fn blob_size(repo: &gix::Repository, id: Option<ObjectId>) -> Result<u64> {
    match id {
        Some(id) => Ok(repo.find_header(id).map_err(git_err)?.size()),
        None => Ok(0),
    }
}

fn is_binary(data: &[u8]) -> bool {
    data[..data.len().min(BINARY_SNIFF)].contains(&0)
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

/// git's default `funcname` heuristic: the nearest line above the hunk that
/// starts with a letter, `_` or `$`.
fn funcname(lines: &[&[u8]], before: u32) -> Option<String> {
    lines[..before as usize].iter().rev().find_map(|l| {
        let first = *l.first()?;
        if first.is_ascii_alphabetic() || first == b'_' || first == b'$' {
            let text = strip_eol(l);
            let text = text.trim_end();
            let mut cut = text.len().min(FUNCNAME_MAX);
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            Some(text[..cut].to_string())
        } else {
            None
        }
    })
}

/// Line diff of two blobs as git-style hunks (3 context lines; hunks whose
/// context would touch are merged, like `git diff` / libgit2 defaults).
pub(crate) fn hunks(old: &[u8], new: &[u8]) -> Vec<Hunk> {
    let input = InternedInput::new(old, new);
    let mut diff = LineDiff::compute(Algorithm::Myers, &input);
    diff.postprocess_lines(&input);
    let before: Vec<&[u8]> = input.before.iter().map(|t| input.interner[*t]).collect();
    let after: Vec<&[u8]> = input.after.iter().map(|t| input.interner[*t]).collect();

    // Group change regions whose context overlaps.
    let mut groups: Vec<Vec<gix::diff::blob::Hunk>> = Vec::new();
    for h in diff.hunks() {
        match groups.last_mut() {
            Some(g) if h.before.start - g.last().map_or(0, |p| p.before.end) <= 2 * CONTEXT => g.push(h),
            _ => groups.push(vec![h]),
        }
    }

    let (n_old, n_new) = (before.len() as u32, after.len() as u32);
    let mut out = Vec::with_capacity(groups.len());
    for group in groups {
        let (first, last) = (&group[0], &group[group.len() - 1]);
        let lead = (first.before.start).min(CONTEXT);
        let old_start = first.before.start - lead;
        let new_start = first.after.start - lead;
        let old_end = (last.before.end + CONTEXT).min(n_old);
        let new_end = old_end - last.before.end + last.after.end;
        debug_assert!(new_end <= n_new);

        let mut lines = Vec::new();
        let (mut i, mut j) = (old_start, new_start);
        let context = |lines: &mut Vec<DiffLine>, i: &mut u32, j: &mut u32, until: u32| {
            while *i < until {
                lines.push(DiffLine {
                    kind: DiffLineKind::Context,
                    old_line: Some(*i + 1),
                    new_line: Some(*j + 1),
                    content: strip_eol(before[*i as usize]),
                });
                *i += 1;
                *j += 1;
            }
        };
        for h in &group {
            context(&mut lines, &mut i, &mut j, h.before.start);
            for k in h.before.clone() {
                lines.push(DiffLine {
                    kind: DiffLineKind::Removed,
                    old_line: Some(k + 1),
                    new_line: None,
                    content: strip_eol(before[k as usize]),
                });
            }
            for k in h.after.clone() {
                lines.push(DiffLine {
                    kind: DiffLineKind::Added,
                    old_line: None,
                    new_line: Some(k + 1),
                    content: strip_eol(after[k as usize]),
                });
            }
            i = h.before.end;
            j = h.after.end;
        }
        context(&mut lines, &mut i, &mut j, old_end);

        let (old_lines, new_lines) = (old_end - old_start, new_end - new_start);
        // git convention: an empty range starts at the line *before* it (0 for "nothing").
        let os = if old_lines == 0 { old_start } else { old_start + 1 };
        let ns = if new_lines == 0 { new_start } else { new_start + 1 };
        // git omits the count when it is exactly 1 ("@@ -3 +3,2 @@").
        let range = |start: u32, n: u32| if n == 1 { start.to_string() } else { format!("{start},{n}") };
        let mut header = format!("@@ -{} +{} @@", range(os, old_lines), range(ns, new_lines));
        if let Some(f) = funcname(&before, old_start) {
            header.push(' ');
            header.push_str(&f);
        }
        out.push(Hunk { old_start: os, old_lines, new_start: ns, new_lines, header, lines });
    }
    out
}

pub(super) fn diff(git: &GitRepo, base: &str, head: &str) -> Result<ChangeSet> {
    let repo = git.repo();
    let (b, h, deltas) = deltas(&repo, base, head)?;
    let mut files = Vec::with_capacity(deltas.len());
    for d in deltas {
        let too_big = blob_size(&repo, d.old_id)?.max(blob_size(&repo, d.new_id)?) > MAX_DIFF_BLOB_BYTES;
        let (old, new) = if too_big { (Vec::new(), Vec::new()) } else { (blob(&repo, d.old_id)?, blob(&repo, d.new_id)?) };
        let mut fd = FileDiff {
            path: d.path,
            old_path: d.old_path,
            change: d.change,
            // Oversized blobs are reported like binary files: listed, without hunks.
            is_binary: too_big || is_binary(&old) || is_binary(&new),
            additions: 0,
            deletions: 0,
            hunks: Vec::new(),
        };
        if !fd.is_binary && d.old_id != d.new_id {
            fd.hunks = hunks(&old, &new);
            for line in fd.hunks.iter().flat_map(|h| &h.lines) {
                match line.kind {
                    DiffLineKind::Added => fd.additions += 1,
                    DiffLineKind::Removed => fd.deletions += 1,
                    DiffLineKind::Context => {}
                }
            }
        }
        files.push(fd);
    }
    Ok(ChangeSet { base_sha: b.to_string(), head_sha: h.to_string(), files })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hunk_ranges_match_git() {
        let old = b"a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
        let new = b"a\nb\nc\nd\nE\nf\ng\nh\ni\nj\nk\n";
        let hs = hunks(old, new);
        // Two changes 6 lines apart: context touches, so git emits one hunk.
        assert_eq!(hs.len(), 1);
        let h = &hs[0];
        assert_eq!((h.old_start, h.old_lines, h.new_start, h.new_lines), (2, 9, 2, 10));
        assert!(h.header.starts_with("@@ -2,9 +2,10 @@"), "{}", h.header);
    }

    #[test]
    fn new_and_deleted_files_use_zero_ranges() {
        let h = &hunks(b"", b"x\ny\n")[0];
        assert_eq!(h.header, "@@ -0,0 +1,2 @@");
        let h = &hunks(b"x\n", b"")[0];
        assert_eq!(h.header, "@@ -1 +0,0 @@");
    }

    #[test]
    fn far_apart_changes_are_separate_hunks_with_funcname() {
        let mut old = String::from("fn main() {\n");
        for i in 0..20 {
            old.push_str(&format!("    line{i}\n"));
        }
        let new = old.replace("line2\n", "LINE2\n").replace("line18\n", "LINE18\n");
        let hs = hunks(old.as_bytes(), new.as_bytes());
        assert_eq!(hs.len(), 2);
        assert!(hs[1].header.ends_with("@@ fn main() {"), "{}", hs[1].header);
        assert_eq!(hs[1].lines.iter().filter(|l| l.kind == DiffLineKind::Removed).count(), 1);
    }

    #[test]
    fn binary_sniff() {
        assert!(is_binary(b"ab\0cd"));
        assert!(!is_binary(b"plain text"));
    }
}
