use mantis_core::{DiffLineKind, FileChangeKind};
use mantis_git::{GitAuth, GitRepo};
use std::path::Path;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Ada")
        .env("GIT_AUTHOR_EMAIL", "ada@example.com")
        .env("GIT_COMMITTER_NAME", "Ada")
        .env("GIT_COMMITTER_EMAIL", "ada@example.com")
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write(dir: &Path, path: &str, content: &[u8]) {
    let p = dir.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, content).unwrap();
}

const RENAMED: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n";

/// Two commits: modify a.txt, delete b.txt, rename old.txt -> sub/new.txt (with one
/// line changed), add c.txt, modify a binary file.
fn fixture(dir: &Path) -> (String, String) {
    git(dir, &["init", "-q", "-b", "main"]);
    write(dir, "a.txt", b"l1\nl2\nl3\nl4\nl5\n");
    write(dir, "b.txt", b"gone\n");
    write(dir, "old.txt", RENAMED.as_bytes());
    write(dir, "bin.dat", b"\x00\x01\x02binary");
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "first commit"]);
    let c1 = git(dir, &["rev-parse", "HEAD"]);

    write(dir, "a.txt", b"l1\nl2\nL3 changed\nl4\nl5\nl6 added\n");
    std::fs::remove_file(dir.join("b.txt")).unwrap();
    std::fs::remove_file(dir.join("old.txt")).unwrap();
    write(dir, "sub/new.txt", RENAMED.replace("five", "FIVE").as_bytes());
    write(dir, "c.txt", b"new file\n");
    write(dir, "bin.dat", b"\x00\x01\x03binary!");
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "second commit"]);
    let c2 = git(dir, &["rev-parse", "HEAD"]);
    (c1, c2)
}

#[test]
fn diff_hunks_and_line_numbers() {
    let tmp = tempfile::tempdir().unwrap();
    let (c1, c2) = fixture(tmp.path());
    let repo = GitRepo::open(tmp.path()).unwrap();
    let cs = repo.diff(&c1, &c2).unwrap();
    assert_eq!(cs.base_sha, c1);
    assert_eq!(cs.head_sha, c2);
    let by = |p: &str| cs.files.iter().find(|f| f.path == p).unwrap_or_else(|| panic!("{p} missing: {:?}", cs.files));

    let a = by("a.txt");
    assert_eq!(a.change, FileChangeKind::Modified);
    assert_eq!((a.additions, a.deletions), (2, 1));
    assert_eq!(a.hunks.len(), 1);
    let h = &a.hunks[0];
    assert_eq!((h.old_start, h.old_lines, h.new_start, h.new_lines), (1, 5, 1, 6));
    assert!(h.header.starts_with("@@ -1,5 +1,6 @@"), "{}", h.header);
    let got: Vec<(DiffLineKind, Option<u32>, Option<u32>, &str)> =
        h.lines.iter().map(|l| (l.kind, l.old_line, l.new_line, l.content.as_str())).collect();
    use DiffLineKind::*;
    assert_eq!(
        got,
        vec![
            (Context, Some(1), Some(1), "l1"),
            (Context, Some(2), Some(2), "l2"),
            (Removed, Some(3), None, "l3"),
            (Added, None, Some(3), "L3 changed"),
            (Context, Some(4), Some(4), "l4"),
            (Context, Some(5), Some(5), "l5"),
            (Added, None, Some(6), "l6 added"),
        ]
    );
    assert_eq!(a.added_lines(), vec![3, 6]);
    assert!(a.is_commentable(4));

    let b = by("b.txt");
    assert_eq!(b.change, FileChangeKind::Deleted);
    assert_eq!(b.deletions, 1);
    assert_eq!(b.hunks[0].lines[0].old_line, Some(1));

    let r = by("sub/new.txt");
    assert_eq!(r.change, FileChangeKind::Renamed);
    assert_eq!(r.old_path.as_deref(), Some("old.txt"));
    assert_eq!((r.additions, r.deletions), (1, 1));
    let h = &r.hunks[0];
    assert_eq!((h.old_start, h.new_start), (2, 2));
    let removed: Vec<_> = h.lines.iter().filter(|l| l.kind == Removed).map(|l| (l.old_line, l.content.as_str())).collect();
    assert_eq!(removed, vec![(Some(5), "five")]);
    let added: Vec<_> = h.lines.iter().filter(|l| l.kind == Added).map(|l| (l.new_line, l.content.as_str())).collect();
    assert_eq!(added, vec![(Some(5), "FIVE")]);

    let c = by("c.txt");
    assert_eq!(c.change, FileChangeKind::Added);
    assert_eq!(c.hunks[0].lines[0].new_line, Some(1));

    let bin = by("bin.dat");
    assert!(bin.is_binary);
    assert!(bin.hunks.is_empty());
    assert_eq!(cs.files.len(), 5);

    let changed = repo.changed_paths(&c1, &c2).unwrap();
    assert_eq!(changed.len(), 5);
    assert!(changed.iter().any(|c| c.path == "sub/new.txt" && c.old_path.as_deref() == Some("old.txt")));
}

#[test]
fn reads_trees_history_and_exports() {
    let tmp = tempfile::tempdir().unwrap();
    let (c1, c2) = fixture(tmp.path());
    let repo = GitRepo::open(tmp.path()).unwrap();

    assert_eq!(repo.resolve("HEAD").unwrap(), c2);
    assert_eq!(repo.resolve("HEAD~1").unwrap(), c1);
    assert_eq!(repo.resolve("main").unwrap(), c2);
    assert!(repo.resolve("does-not-exist").is_err());
    assert_eq!(repo.default_branch().unwrap(), "main");
    let br = repo.branches().unwrap();
    assert_eq!(br.len(), 1);
    assert_eq!(br[0].name, "main");
    assert!(br[0].is_head);
    assert_eq!(br[0].sha, c2);

    let files: Vec<String> = repo.list_files(&c2).unwrap().into_iter().map(|e| e.path).collect();
    assert_eq!(files, vec!["a.txt", "bin.dat", "c.txt", "sub/new.txt"]);
    let a = repo.list_files(&c1).unwrap().into_iter().find(|e| e.path == "a.txt").unwrap();
    assert_eq!(a.size, 15);

    assert_eq!(repo.read_file(&c1, "b.txt").unwrap().unwrap(), b"gone\n");
    assert!(repo.read_file(&c2, "b.txt").unwrap().is_none());
    assert!(repo.read_file(&c2, "sub").unwrap().is_none());
    let many = repo.read_files(&c2, &["c.txt".into(), "nope".into()]).unwrap();
    assert_eq!(many[0].as_deref(), Some(&b"new file\n"[..]));
    assert!(many[1].is_none());

    assert_eq!(repo.merge_base(&c1, &c2).unwrap(), c1);
    let log = repo.commits("HEAD", 10).unwrap();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].sha, c2);
    assert_eq!(log[0].summary, "second commit");
    assert_eq!(log[1].author, "Ada");
    assert!(log[0].time > 0);
    assert_eq!(repo.commits("HEAD", 1).unwrap().len(), 1);

    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("export");
    repo.export_tree(&c2, &dest).unwrap();
    assert_eq!(std::fs::read_to_string(dest.join("sub/new.txt")).unwrap(), RENAMED.replace("five", "FIVE"));
    assert!(!dest.join("b.txt").exists());
    // Non-empty destination is refused.
    assert!(repo.export_tree(&c2, &dest).is_err());
}

#[tokio::test]
async fn clone_then_fetch_from_local_remote() {
    let src = tempfile::tempdir().unwrap();
    let (_c1, c2) = fixture(src.path());
    git(src.path(), &["update-ref", "refs/pull/7/head", "HEAD~1"]);
    git(src.path(), &["branch", "feature", "HEAD~1"]);

    let work = tempfile::tempdir().unwrap();
    let dest = work.path().join("mirror.git");
    let url = src.path().to_string_lossy().to_string();
    let auth = GitAuth { token: "dummy-token".into(), username: None };
    let repo = GitRepo::clone_or_fetch(&url, &dest, Some(&auth)).await.unwrap();
    assert_eq!(repo.resolve("main").unwrap(), c2);
    assert_eq!(repo.default_branch().unwrap(), "main");
    assert!(repo.resolve("refs/pull/7/head").is_ok());
    let names: Vec<String> = repo.branches().unwrap().into_iter().map(|b| b.name).collect();
    assert_eq!(names, vec!["feature", "main"]);

    // New upstream commit, then fetch into the existing clone.
    write(src.path(), "d.txt", b"d\n");
    git(src.path(), &["add", "-A"]);
    git(src.path(), &["commit", "-q", "-m", "third"]);
    let c3 = git(src.path(), &["rev-parse", "HEAD"]);
    let repo = GitRepo::clone_or_fetch(&url, &dest, None).await.unwrap();
    assert_eq!(repo.resolve("main").unwrap(), c3);

    git(src.path(), &["update-ref", "refs/pull/8/head", "HEAD"]);
    repo.fetch_ref("+refs/pull/8/head:refs/pull/8/head", None).await.unwrap();
    assert_eq!(repo.resolve("refs/pull/8/head").unwrap(), c3);
    assert!(repo.fetch_ref("--upload-pack=x", None).await.is_err());
}

#[test]
fn grepo_is_send_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<GitRepo>();
}

/// Git paths need not be UTF-8. Listing skips such a path (it cannot be a
/// `String` without aliasing), but exporting keeps it byte-for-byte on Unix,
/// so a sandbox worktree is complete.
#[cfg(unix)]
#[test]
fn export_keeps_non_utf8_paths() {
    use std::os::unix::ffi::OsStrExt;
    let tmp = tempfile::tempdir().unwrap();
    git(tmp.path(), &["init", "-q", "-b", "main"]);
    let raw = std::ffi::OsStr::from_bytes(b"src-\xff.rs");
    std::fs::write(tmp.path().join(raw), b"fn raw() {}\n").unwrap();
    write(tmp.path(), "src-\u{fffd}.rs", b"fn lookalike() {}\n");
    git(tmp.path(), &["add", "-A"]);
    git(tmp.path(), &["commit", "-qm", "names"]);
    let sha = git(tmp.path(), &["rev-parse", "HEAD"]);
    let repo = GitRepo::open(tmp.path()).unwrap();

    let listed: Vec<String> = repo.list_files(&sha).unwrap().into_iter().map(|e| e.path).collect();
    assert_eq!(listed, vec!["src-\u{fffd}.rs".to_string()], "non-UTF-8 path skipped, no alias");

    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("tree");
    repo.export_tree(&sha, &dest).unwrap();
    assert_eq!(std::fs::read(dest.join(raw)).unwrap(), b"fn raw() {}\n");
    assert_eq!(std::fs::read(dest.join("src-\u{fffd}.rs")).unwrap(), b"fn lookalike() {}\n");
}

#[cfg(unix)]
#[test]
fn file_modes() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    git(tmp.path(), &["init", "-q", "-b", "main"]);
    write(tmp.path(), "run.sh", b"echo hi\n");
    std::fs::set_permissions(tmp.path().join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    write(tmp.path(), "src/a.rs", b"fn a() {}\n");
    git(tmp.path(), &["add", "-A"]);
    git(tmp.path(), &["commit", "-qm", "modes"]);
    let sha = git(tmp.path(), &["rev-parse", "HEAD"]);
    let repo = GitRepo::open(tmp.path()).unwrap();
    assert_eq!(repo.file_mode(&sha, "run.sh").unwrap(), Some("100755"));
    assert_eq!(repo.file_mode(&sha, "src/a.rs").unwrap(), Some("100644"));
    assert_eq!(repo.file_mode(&sha, "src").unwrap(), None, "a directory is not a file");
    assert_eq!(repo.file_mode(&sha, "missing.rs").unwrap(), None);
}
