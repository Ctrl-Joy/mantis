//! `RepoCodeContext` over a real two-commit repository.

mod common;

use common::{commit, git, write};
use mantis_core::{CodeContext, LineRange, RepoId, RepoKnowledge};
use mantis_git::GitRepo;
use mantis_intel::{
    chunk_file, parse_files, plan, resolve_imports, InMemorySearch, IndexLimits, RepoCodeContext, SearchBackend, SymbolChangeKind,
};
use std::collections::HashSet;
use std::sync::Arc;

const DB_BASE: &str = "\
def connect(url):
    return url


def query(sql):
    conn = connect('db://')
    return conn


def legacy():
    return 0
";

const DB_HEAD: &str = "\
def connect(url, timeout=5):
    return url


def query(sql):
    conn = connect('db://')
    print('querying', sql)
    return conn


def fresh_helper():
    return 1
";

const REPO_PY: &str = "\
from app.db import query


def find_user(uid):
    return query('select user')


def list_users():
    return find_user(1)
";

#[tokio::test]
async fn context_over_base_index_and_head_overlay() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    git(dir, &["init", "-q", "-b", "main"]);
    write(dir, "app/__init__.py", "");
    write(dir, "app/db.py", DB_BASE);
    write(dir, "app/repo.py", REPO_PY);
    write(dir, "app/old.py", "def gone():\n    return 1\n");
    write(dir, "tests/test_db.py", "from app.db import query\n\ndef test_query():\n    assert query('x')\n");
    let base = commit(dir, "base");
    write(dir, "app/db.py", DB_HEAD);
    std::fs::remove_file(dir.join("app/old.py")).unwrap();
    write(dir, "app/api.py", "from app.repo import list_users\n\ndef handler():\n    return list_users()\n");
    let head = commit(dir, "head");

    let git_repo = Arc::new(GitRepo::open(dir).unwrap());
    // Base index (what the worker would have persisted).
    let p = plan(&git_repo, &base, None, &IndexLimits::default()).unwrap();
    let parsed = parse_files(&git_repo, &base, &p.to_parse, &|_, _| {}).unwrap();
    let mut base_files: Vec<_> = parsed.iter().map(|(f, _)| f.clone()).collect();
    let all: HashSet<String> = p.to_parse.iter().cloned().collect();
    resolve_imports(&mut base_files, &all);

    let repo_id = RepoId::new();
    let search = Arc::new(InMemorySearch::new());
    search.index(repo_id, parsed.iter().flat_map(|(f, s)| chunk_file(f, s)).collect());
    let backend: Arc<dyn SearchBackend> = search.clone();

    let changes = git_repo.diff(&base, &head).unwrap();
    let knowledge = RepoKnowledge { test_commands: vec!["pytest -q".into()], ..Default::default() };
    let ctx =
        RepoCodeContext::new(repo_id, git_repo.clone(), base.clone(), head.clone(), base_files, &changes, backend, knowledge).unwrap();

    assert_eq!(ctx.revision(), head);
    assert_eq!(ctx.repo_id(), repo_id);
    assert_eq!(ctx.knowledge().test_commands, vec!["pytest -q"]);

    // Changed symbols.
    let mut changed: Vec<(String, SymbolChangeKind)> =
        ctx.changed_symbols().iter().map(|c| (c.symbol().unwrap().id.clone(), c.kind)).collect();
    changed.sort();
    assert_eq!(
        changed,
        vec![
            ("app/api.py::handler".to_string(), SymbolChangeKind::Added),
            ("app/db.py::connect".to_string(), SymbolChangeKind::SignatureChanged),
            ("app/db.py::fresh_helper".to_string(), SymbolChangeKind::Added),
            ("app/db.py::legacy".to_string(), SymbolChangeKind::Removed),
            ("app/db.py::query".to_string(), SymbolChangeKind::Modified),
            ("app/old.py::gone".to_string(), SymbolChangeKind::Removed),
        ]
    );
    let sig = ctx.changed_symbols().into_iter().find(|c| c.kind == SymbolChangeKind::SignatureChanged).unwrap();
    assert_eq!(sig.before.unwrap().signature.as_deref(), Some("def connect(url)"));
    assert_eq!(sig.after.unwrap().signature.as_deref(), Some("def connect(url, timeout=5)"));

    // Head graph: unchanged base files + overlay.
    assert!(ctx.graph().symbol("app/old.py::gone").is_none());
    assert!(ctx.graph().symbol("app/db.py::legacy").is_none());
    let deps = ctx.dependents("app/db.py::connect", 3).await.unwrap();
    let ids: Vec<&str> = deps.dependents.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, vec!["app/db.py::query", "app/repo.py::find_user", "tests/test_db.py::test_query", "app/repo.py::list_users"]);
    let deps4 = ctx.dependents("app/db.py::connect", 4).await.unwrap();
    assert!(deps4.dependents.iter().any(|s| s.id == "app/api.py::handler"), "new head file is wired into the graph");
    assert!(ctx.dependents("nope", 1).await.is_err());
    let callees: Vec<String> = ctx.callees("app/db.py::query").await.unwrap().into_iter().map(|s| s.id).collect();
    assert_eq!(callees, vec!["app/db.py::connect"]);
    assert_eq!(ctx.importers("app/db.py").await.unwrap(), vec!["app/repo.py", "tests/test_db.py"]);
    assert_eq!(ctx.importers("app/repo.py").await.unwrap(), vec!["app/api.py"]);
    assert_eq!(ctx.symbols_in_file("app/db.py").await.unwrap().len(), 3);
    let found = ctx.find_symbols("query", 5).await.unwrap();
    assert_eq!(found[0].id, "app/db.py::query");

    // File access at head / base.
    assert_eq!(ctx.read_file("app/db.py").await.unwrap().as_deref(), Some(DB_HEAD));
    assert_eq!(ctx.read_base_file("app/db.py").await.unwrap().as_deref(), Some(DB_BASE));
    assert!(ctx.read_file("app/old.py").await.unwrap().is_none());
    assert_eq!(ctx.read_base_file("app/old.py").await.unwrap().as_deref(), Some("def gone():\n    return 1\n"));
    assert_eq!(
        ctx.read_lines("app/db.py", LineRange::new(5, 6)).await.unwrap().as_deref(),
        Some("def query(sql):\n    conn = connect('db://')")
    );
    assert_eq!(ctx.read_lines("app/db.py", LineRange::new(11, 99)).await.unwrap().as_deref(), Some("def fresh_helper():\n    return 1"));
    assert_eq!(ctx.read_lines("app/repo.py", LineRange::single(1)).await.unwrap().as_deref(), Some("from app.db import query"));

    // Search: stale base chunks for changed files are replaced by head content.
    let hits = ctx.search("fresh_helper", 5).await.unwrap();
    assert_eq!(hits[0].location.path, "app/db.py");
    assert_eq!(hits[0].symbol_id.as_deref(), Some("app/db.py::fresh_helper"));
    assert!(ctx.search("legacy", 5).await.unwrap().is_empty(), "removed code is not returned");
    assert!(ctx.search("gone", 5).await.unwrap().is_empty(), "deleted file is not returned");
    let hits = ctx.search("find_user", 5).await.unwrap();
    assert!(hits.iter().any(|h| h.location.path == "app/repo.py"), "unchanged files come from the backend");

    // Related tests.
    assert_eq!(ctx.related_tests("app/db.py").await.unwrap(), vec!["tests/test_db.py"]);
    assert!(ctx.related_tests("app/api.py").await.unwrap().is_empty());
}
