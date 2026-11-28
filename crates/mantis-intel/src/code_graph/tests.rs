use super::*;
use crate::indexer::resolve_imports;
use crate::parser::parse_file;

fn build(files: &[(&str, &str)]) -> (CodeGraph, Vec<ParsedFile>) {
    let mut parsed: Vec<ParsedFile> = files.iter().map(|(p, s)| parse_file(p, s)).collect();
    let all: HashSet<String> = files.iter().map(|(p, _)| p.to_string()).collect();
    resolve_imports(&mut parsed, &all);
    (CodeGraph::build(&parsed), parsed)
}

const DB: &str = "def connect():\n    return 1\n\ndef query(sql):\n    c = connect()\n    return c\n";
const REPO: &str = "from app.db import query\n\nclass UserRepo:\n    def find(self, id):\n        return query('x')\n\n    def all(self):\n        return self.find(1)\n";
const API: &str = "from app.repo import UserRepo\n\ndef handler():\n    return UserRepo().all()\n";

fn app() -> (CodeGraph, Vec<ParsedFile>) {
    build(&[("app/db.py", DB), ("app/repo.py", REPO), ("app/api.py", API)])
}

#[test]
fn call_resolution_and_dependents_depth() {
    let (g, _) = app();
    let callees: Vec<&str> = g.callees("app/db.py::query").iter().map(|s| s.id.as_str()).collect();
    assert_eq!(callees, vec!["app/db.py::connect"]);
    let e = g.edges().into_iter().find(|e| e.kind == EdgeKind::Calls && e.to == "app/db.py::query").unwrap();
    assert_eq!(e.from, "app/repo.py::UserRepo::find");
    assert!(e.resolved, "unique match in an imported file");
    assert_eq!(e.site.as_ref().unwrap().lines.start, 5);

    let d1 = g.dependents("app/db.py::query", 1).unwrap();
    let ids: Vec<&str> = d1.dependents.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, vec!["app/repo.py::UserRepo::find"]);
    let d3 = g.dependents("app/db.py::query", 3).unwrap();
    let ids: Vec<&str> = d3.dependents.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, vec!["app/repo.py::UserRepo::find", "app/repo.py::UserRepo::all", "app/api.py::handler"]);
    assert_eq!(d3.paths.len(), 3);
    assert!(g.dependents("app/db.py::query", 0).unwrap().dependents.is_empty());
    assert!(g.dependents("nope", 2).is_none());

    // Container: dependents of the class include callers of its methods and constructor calls.
    let cls = g.dependents("app/repo.py::UserRepo", 1).unwrap();
    assert_eq!(cls.dependents.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["app/api.py::handler"]);

    assert_eq!(g.fan_in("app/db.py::connect"), 1);
    assert_eq!(g.importers("app/db.py"), vec!["app/repo.py"]);
    assert_eq!(g.imports_of("app/api.py"), vec!["app/repo.py"]);
    assert_eq!(g.find_by_name("find").len(), 1);
    assert_eq!(g.symbols_in_file("app/repo.py").len(), 3);
    let st = g.stats();
    assert_eq!((st.files, st.symbols, st.import_edges), (3, 6, 2));
    assert_eq!(st.import_cycles, 0);
    assert!(st.resolved_calls >= 4);
}

#[test]
fn ambiguity_is_not_marked_resolved() {
    let (g, _) = build(&[
        ("a.py", "def helper():\n    pass\n"),
        ("b.py", "def helper():\n    pass\n"),
        ("c.py", "def run():\n    helper()\n"),
        ("d.py", "def helper():\n    pass\n\ndef go():\n    helper()\n"),
    ]);
    let from_c: Vec<Edge> = g.edges().into_iter().filter(|e| e.from == "c.py::run").collect();
    assert_eq!(from_c.len(), 3, "fans out to the 3 candidates");
    assert!(from_c.iter().all(|e| !e.resolved));
    // Same-file definition wins and is resolved.
    let from_d: Vec<Edge> = g.edges().into_iter().filter(|e| e.from == "d.py::go" && e.kind == EdgeKind::Calls).collect();
    assert_eq!(from_d.len(), 1);
    assert_eq!(from_d[0].to, "d.py::helper");
    assert!(from_d[0].resolved);
}

#[test]
fn import_cycles_found_with_tarjan() {
    let (g, _) = build(&[
        ("src/a.ts", "import { b } from './b';\nexport function a() { b(); }\n"),
        ("src/b.ts", "import { c } from './c';\nexport function b() { c(); }\n"),
        ("src/c.ts", "import { a } from './a';\nexport function c() { a(); }\n"),
        ("src/d.ts", "import { a } from './a';\n"),
    ]);
    assert_eq!(g.import_cycles(), vec![vec!["src/a.ts".to_string(), "src/b.ts".into(), "src/c.ts".into()]]);
    assert_eq!(g.importers("src/a.ts"), vec!["src/c.ts", "src/d.ts"]);
    // Cyclic call graph terminates.
    let d = g.dependents("src/a.ts::a", 10).unwrap();
    assert_eq!(d.dependents.len(), 2);
}

#[test]
fn overlay_replaces_and_removes_files() {
    let (base, _) = app();
    let mut head_api = parse_file("app/api.py", "from app.db import query\n\ndef handler():\n    return query('y')\n");
    let all: HashSet<String> = ["app/db.py", "app/api.py"].iter().map(|s| s.to_string()).collect();
    resolve_imports(std::slice::from_mut(&mut head_api), &all);
    let head = base.overlay(&[head_api], &["app/repo.py".to_string()]);

    assert!(head.symbol("app/repo.py::UserRepo").is_none());
    assert!(head.symbols_in_file("app/repo.py").is_empty());
    let deps: Vec<String> = head.dependents("app/db.py::query", 2).unwrap().dependents.into_iter().map(|s| s.id).collect();
    assert_eq!(deps, vec!["app/api.py::handler"]);
    assert_eq!(head.importers("app/db.py"), vec!["app/api.py"]);
    // Base graph is untouched.
    assert!(base.symbol("app/repo.py::UserRepo").is_some());
    assert_eq!(base.importers("app/db.py"), vec!["app/repo.py"]);
}

#[test]
fn generic_names_do_not_resolve_globally() {
    let (g, _) = build(&[("a.rs", "pub fn new() -> u8 { 1 }\n"), ("b.rs", "fn f() { let m = HashMap::new(); }\n")]);
    assert!(g.edges().iter().all(|e| e.kind != EdgeKind::Calls));
    assert_eq!(g.stats().external_calls, 1);
}
