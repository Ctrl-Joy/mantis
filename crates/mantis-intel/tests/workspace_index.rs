//! Index this workspace's `crates/mantis-core` through a temporary git repo.

mod common;

use common::{commit, git, write};
use mantis_core::{EdgeKind, Language, SymbolKind};
use mantis_git::GitRepo;
use mantis_intel::{
    build_repo_knowledge, chunk_file, detect_test_commands, generate_static, parse_files, plan, resolve_imports, CodeGraph, IndexLimits,
    PreviousIndex,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

fn copy_core(dest: &Path) -> usize {
    let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../mantis-core");
    let mut n = 0;
    let cargo = std::fs::read_to_string(core.join("Cargo.toml")).unwrap();
    write(dest, "crates/mantis-core/Cargo.toml", &cargo);
    n += 1;
    for entry in std::fs::read_dir(core.join("src")).unwrap() {
        let p = entry.unwrap().path();
        if p.extension().is_some_and(|e| e == "rs") {
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            write(dest, &format!("crates/mantis-core/src/{name}"), &std::fs::read_to_string(&p).unwrap());
            n += 1;
        }
    }
    n
}

#[test]
fn indexes_mantis_core() {
    let tmp = tempfile::tempdir().unwrap();
    git(tmp.path(), &["init", "-q", "-b", "main"]);
    let copied = copy_core(tmp.path());
    write(tmp.path(), "node_modules/x/index.js", "module.exports = 1;\n");
    std::fs::write(tmp.path().join("logo.png"), [0x89u8, b'P', b'N', b'G', 0, 0]).unwrap();
    write(tmp.path(), "data.bin.txt", "a\0b");
    let sha = commit(tmp.path(), "import core");
    let repo = GitRepo::open(tmp.path()).unwrap();

    let p = plan(&repo, &sha, None, &IndexLimits::default()).unwrap();
    assert_eq!(p.to_parse.len(), copied, "{:?}", p.to_parse);
    let reasons: HashMap<&str, &str> = p.skipped.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    assert_eq!(reasons.get("node_modules/x/index.js"), Some(&"vendored"));
    assert_eq!(reasons.get("logo.png"), Some(&"binary"));
    assert_eq!(reasons.get("data.bin.txt"), Some(&"binary"));

    let progress = AtomicUsize::new(0);
    let parsed = parse_files(&repo, &sha, &p.to_parse, &|done, total| {
        assert!(done <= total);
        progress.fetch_max(done, Ordering::Relaxed);
    })
    .unwrap();
    assert_eq!(progress.load(Ordering::Relaxed), copied);
    let mut files: Vec<_> = parsed.iter().map(|(f, _)| f.clone()).collect();
    let all: HashSet<String> = repo.list_files(&sha).unwrap().into_iter().map(|e| e.path).collect();
    resolve_imports(&mut files, &all);

    let rust: Vec<_> = files.iter().filter(|f| f.language == Language::Rust).collect();
    assert_eq!(rust.len(), copied - 1);
    assert!(rust.iter().all(|f| f.parse_errors == 0), "core parses cleanly");
    let symbols: usize = files.iter().map(|f| f.symbols.len()).sum();
    assert!(symbols > 80, "symbols = {symbols}");

    let lib = files.iter().find(|f| f.path == "crates/mantis-core/src/lib.rs").unwrap();
    let mods: Vec<_> = lib.imports.iter().filter(|i| i.raw.starts_with("mod ")).collect();
    assert_eq!(mods.len(), copied - 2);
    assert!(mods.iter().all(|i| i.resolved_path.is_some()), "{mods:?}");

    let g = CodeGraph::build(&files);
    let st = g.stats();
    assert_eq!(st.files, copied);
    assert!(st.import_edges >= 9 + 5, "{st:?}");
    assert!(g.importers("crates/mantis-core/src/code.rs").contains(&"crates/mantis-core/src/context.rs".to_string()));

    let from_path = g.symbol("crates/mantis-core/src/code.rs::Language::from_path").expect("Language::from_path");
    assert_eq!(from_path.kind, SymbolKind::Method);
    assert!(from_path.exported);
    let ctx = g.symbol("crates/mantis-core/src/context.rs::CodeContext").expect("CodeContext trait");
    assert_eq!(ctx.kind, SymbolKind::Trait);
    assert!(ctx.doc.as_deref().unwrap_or("").contains("Read-only code access"));
    let sev = g.symbol("crates/mantis-core/src/review.rs::Severity").unwrap();
    assert_eq!(sev.kind, SymbolKind::Enum);
    // A resolved intra-crate call: compute_fingerprint -> content_hash (imported via crate::code).
    let fp = "crates/mantis-core/src/review.rs::Finding::compute_fingerprint";
    let callees: Vec<String> = g.callees(fp).into_iter().map(|s| s.id.clone()).collect();
    assert!(callees.contains(&"crates/mantis-core/src/code.rs::content_hash".to_string()), "{callees:?}");
    assert!(g.edges().iter().any(|e| e.kind == EdgeKind::Calls && e.resolved));
    let dep = g.dependents("crates/mantis-core/src/code.rs::content_hash", 2).unwrap();
    assert!(dep.dependents.iter().any(|s| s.id == fp));

    // Chunks cover every parsed file and respect the size bound.
    let chunks: Vec<_> = parsed.iter().flat_map(|(f, src)| chunk_file(f, src)).collect();
    assert!(chunks.len() >= symbols / 3);
    assert!(chunks.iter().all(|c| c.end_line - c.start_line < 80));
    assert!(chunks.iter().any(|c| c.symbol_key.as_deref() == Some("crates/mantis-core/src/context.rs::CodeContext")));

    // Knowledge base.
    let paths: Vec<String> = all.iter().cloned().collect();
    let hints = detect_test_commands(&paths, |p| repo.read_file(&sha, p).ok().flatten().map(|b| String::from_utf8_lossy(&b).into_owned()));
    assert_eq!(hints.len(), 1);
    assert_eq!(hints[0].command, "cd crates/mantis-core && cargo test");
    let docs = generate_static(&g, &files, &[], None);
    assert!(docs.iter().any(|d| d.slug == "module-crates-mantis-core"));
    let index = &docs[0].content;
    assert!(index.contains(&format!("| Rust | {} |", copied - 1)), "{index}");
    let k = build_repo_knowledge(&g, &files, &[], &hints, None);
    assert_eq!(k.test_commands, vec!["cd crates/mantis-core && cargo test"]);
    assert!(k.conventions.iter().any(|c| c.starts_with("Rust functions/methods:") && c.contains("snake_case")), "{:?}", k.conventions);
    assert!(k.conventions.iter().any(|c| c.starts_with("Rust types:") && c.contains("PascalCase")), "{:?}", k.conventions);

    // Incremental: modify one file, delete one, add one.
    let prev = PreviousIndex { sha: sha.clone(), file_hashes: files.iter().map(|f| (f.path.clone(), f.content_hash.clone())).collect() };
    let ids = tmp.path().join("crates/mantis-core/src/ids.rs");
    let mut text = std::fs::read_to_string(&ids).unwrap();
    text.push_str("\npub fn extra() {}\n");
    std::fs::write(&ids, text).unwrap();
    std::fs::remove_file(tmp.path().join("crates/mantis-core/src/testing.rs")).unwrap();
    write(tmp.path(), "crates/mantis-core/src/extra.rs", "pub struct Extra;\n");
    let sha2 = commit(tmp.path(), "change");
    let p2 = plan(&repo, &sha2, Some(&prev), &IndexLimits::default()).unwrap();
    assert_eq!(p2.to_parse, vec!["crates/mantis-core/src/extra.rs", "crates/mantis-core/src/ids.rs"]);
    assert_eq!(p2.removed, vec!["crates/mantis-core/src/testing.rs"]);
    assert_eq!(p2.unchanged.len(), copied - 2);

    // Unknown previous sha falls back to hash comparison with the same result.
    let stale = PreviousIndex { sha: "0".repeat(40), ..prev };
    let p3 = plan(&repo, &sha2, Some(&stale), &IndexLimits::default()).unwrap();
    assert_eq!(p3.to_parse, p2.to_parse);
    assert_eq!(p3.removed, p2.removed);

    // Size limit.
    let tiny = IndexLimits { max_file_bytes: 200, ..IndexLimits::default() };
    let p4 = plan(&repo, &sha2, None, &tiny).unwrap();
    assert!(p4.skipped.iter().any(|(_, r)| r == "too_large"));
}
