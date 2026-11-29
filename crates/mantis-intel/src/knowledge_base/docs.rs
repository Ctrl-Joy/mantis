//! Markdown knowledge docs derived from parsed files and the code graph.

use super::{KnowledgeDocDraft, KnowledgeDocKind, TestCommandHint};
use crate::code_graph::CodeGraph;
use crate::retrieval::is_test_path;
use mantis_core::{EdgeKind, Language, ParsedFile, RepoKnowledge, Symbol, SymbolKind};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

/// Directories whose children are the real modules (`crates/foo`, `packages/bar`, `src/x`).
const CONTAINER_DIRS: &[&str] =
    &["crates", "packages", "apps", "libs", "services", "cmd", "internal", "pkg", "modules", "plugins", "src", "lib"];

const ENTRY_FILES: &[&str] = &[
    "main.rs",
    "main.go",
    "main.py",
    "__main__.py",
    "app.py",
    "manage.py",
    "wsgi.py",
    "asgi.py",
    "index.js",
    "index.ts",
    "index.tsx",
    "main.ts",
    "main.tsx",
    "main.js",
    "server.js",
    "server.ts",
    "app.ts",
    "app.js",
    "lib.rs",
];

const TOP_SYMBOLS: usize = 15;
const MODULE_SYMBOLS: usize = 25;

fn basename(path: &str) -> &str {
    path.rsplit_once('/').map(|(_, f)| f).unwrap_or(path)
}

/// Module a path belongs to: its top-level directory, or two levels for
/// container directories such as `crates/` or `packages/`; `(root)` for
/// files at the repository root.
pub fn module_key(path: &str) -> String {
    let segs: Vec<&str> = path.split('/').collect();
    match segs.len() {
        0 | 1 => "(root)".to_string(),
        2 => segs[0].to_string(),
        _ if CONTAINER_DIRS.contains(&segs[0]) => format!("{}/{}", segs[0], segs[1]),
        _ => segs[0].to_string(),
    }
}

fn slugify(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

fn first_line(s: &str) -> &str {
    s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("")
}

fn md_escape(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

fn kind_label(k: SymbolKind) -> &'static str {
    match k {
        SymbolKind::Module => "module",
        SymbolKind::Class => "class",
        SymbolKind::Struct => "struct",
        SymbolKind::Enum => "enum",
        SymbolKind::Interface => "interface",
        SymbolKind::Trait => "trait",
        SymbolKind::Impl => "impl",
        SymbolKind::Function => "function",
        SymbolKind::Method => "method",
        SymbolKind::Constant => "constant",
        SymbolKind::TypeAlias => "type alias",
    }
}

fn lang_label(l: Language) -> &'static str {
    match l {
        Language::Rust => "Rust",
        Language::Python => "Python",
        Language::JavaScript => "JavaScript",
        Language::TypeScript => "TypeScript",
        Language::Tsx => "TSX",
        Language::Go => "Go",
        Language::Java => "Java",
        Language::Unknown => "Other",
    }
}

fn pct(n: usize, d: usize) -> String {
    if d == 0 {
        "0%".into()
    } else {
        format!("{:.0}%", n as f64 * 100.0 / d as f64)
    }
}

#[derive(Default)]
struct LangStats {
    files: usize,
    lines: u64,
    symbols: usize,
}

fn language_stats(files: &[ParsedFile]) -> Vec<(Language, LangStats)> {
    let mut m: HashMap<Language, LangStats> = HashMap::new();
    for f in files {
        let e = m.entry(f.language).or_default();
        e.files += 1;
        e.lines += f.line_count as u64;
        e.symbols += f.symbols.len();
    }
    let mut v: Vec<(Language, LangStats)> = m.into_iter().collect();
    v.sort_by(|a, b| {
        (a.0 == Language::Unknown).cmp(&(b.0 == Language::Unknown)).then(b.1.files.cmp(&a.1.files)).then(a.0.as_str().cmp(b.0.as_str()))
    });
    v
}

fn readme_excerpt(readme: &str) -> Option<String> {
    // First prose paragraph (skip headings, badges, html, code fences).
    let mut para: Vec<&str> = Vec::new();
    let mut in_code = false;
    for line in readme.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        if t.is_empty() {
            if !para.is_empty() {
                break;
            }
            continue;
        }
        if t.starts_with('#') || t.starts_with('<') || t.starts_with("[![") || t.starts_with("![") || t.starts_with("---") {
            if !para.is_empty() {
                break;
            }
            continue;
        }
        para.push(t);
    }
    let text = para.join(" ");
    if text.is_empty() {
        return None;
    }
    let mut t = text;
    if t.len() > 600 {
        let mut cut = 600;
        while !t.is_char_boundary(cut) {
            cut -= 1;
        }
        t.truncate(cut);
        t.push('…');
    }
    Some(t)
}

fn entry_points(files: &[ParsedFile]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for f in files {
        if is_test_path(&f.path) {
            continue;
        }
        let name = basename(&f.path);
        let mut reasons = Vec::new();
        if ENTRY_FILES.contains(&name) {
            reasons.push(format!("conventional entry file `{name}`"));
        }
        if f.path.contains("/bin/") && f.language == Language::Rust {
            reasons.push("Rust binary target (`src/bin/`)".to_string());
        }
        if f.symbols.iter().any(|s| s.name == "main" && matches!(s.kind, SymbolKind::Function | SymbolKind::Method)) {
            reasons.push("defines `main`".to_string());
        }
        if !reasons.is_empty() {
            out.push((f.path.clone(), reasons.join(", ")));
        }
    }
    out.sort();
    out
}

#[derive(Default)]
struct ModuleInfo<'a> {
    files: Vec<&'a ParsedFile>,
    lines: u64,
    symbols: usize,
    exported: usize,
    langs: BTreeMap<&'static str, usize>,
}

fn modules(files: &[ParsedFile]) -> BTreeMap<String, ModuleInfo<'_>> {
    let mut m: BTreeMap<String, ModuleInfo> = BTreeMap::new();
    for f in files {
        let e = m.entry(module_key(&f.path)).or_default();
        e.files.push(f);
        e.lines += f.line_count as u64;
        e.symbols += f.symbols.len();
        e.exported += f.symbols.iter().filter(|s| s.exported).count();
        if f.language != Language::Unknown {
            *e.langs.entry(lang_label(f.language)).or_default() += 1;
        }
    }
    m
}

fn langs_str(l: &BTreeMap<&'static str, usize>) -> String {
    let mut v: Vec<(&&str, &usize)> = l.iter().collect();
    v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let s: Vec<String> = v.iter().map(|(k, n)| format!("{k} ({n})")).collect();
    if s.is_empty() {
        "—".into()
    } else {
        s.join(", ")
    }
}

/// Module-to-module import and call counts: (from, to) -> (imports, calls).
fn module_edges(graph: &CodeGraph) -> BTreeMap<(String, String), (usize, usize)> {
    let mut m: BTreeMap<(String, String), (usize, usize)> = BTreeMap::new();
    for e in graph.edges_ref() {
        let (from, to) = match e.kind {
            EdgeKind::Imports => (module_key(&e.from), module_key(&e.to)),
            EdgeKind::Calls => match (graph.symbol(&e.from), graph.symbol(&e.to)) {
                (Some(a), Some(b)) => (module_key(&a.location.path), module_key(&b.location.path)),
                _ => continue,
            },
            _ => continue,
        };
        if from == to {
            continue;
        }
        let entry = m.entry((from, to)).or_default();
        if e.kind == EdgeKind::Imports {
            entry.0 += 1;
        } else {
            entry.1 += 1;
        }
    }
    m
}

fn index_doc(graph: &CodeGraph, files: &[ParsedFile], readme: Option<&str>) -> KnowledgeDocDraft {
    let mut c = String::new();
    let total_lines: u64 = files.iter().map(|f| f.line_count as u64).sum();
    let total_syms: usize = files.iter().map(|f| f.symbols.len()).sum();
    let _ = writeln!(c, "# Repository overview\n");
    let _ = writeln!(c, "{} files, {} lines, {} symbols (derived from static parsing).\n", files.len(), total_lines, total_syms);

    if let Some(ex) = readme.and_then(readme_excerpt) {
        let _ = writeln!(c, "## From the README\n\n> {ex}\n");
    }

    let _ = writeln!(c, "## Languages\n\n| Language | Files | Lines | Symbols |\n|---|---:|---:|---:|");
    for (l, s) in language_stats(files) {
        let _ = writeln!(c, "| {} | {} | {} | {} |", lang_label(l), s.files, s.lines, s.symbols);
    }

    let mods = modules(files);
    let medges = module_edges(graph);
    let _ = writeln!(
        c,
        "\n## Modules\n\n| Module | Files | Lines | Symbols | Exported | Languages | Depends on |\n|---|---:|---:|---:|---:|---|---|"
    );
    for (name, m) in &mods {
        let deps: BTreeSet<&str> = medges.keys().filter(|(f, _)| f == name).map(|(_, t)| t.as_str()).collect();
        let deps = if deps.is_empty() { "—".to_string() } else { deps.iter().map(|d| format!("`{d}`")).collect::<Vec<_>>().join(", ") };
        let _ = writeln!(
            c,
            "| [`{name}`](module-{}) | {} | {} | {} | {} | {} | {} |",
            slugify(name),
            m.files.len(),
            m.lines,
            m.symbols,
            m.exported,
            langs_str(&m.langs),
            deps
        );
    }

    let eps = entry_points(files);
    let _ = writeln!(c, "\n## Entry points\n");
    if eps.is_empty() {
        let _ = writeln!(c, "None detected.");
    }
    for (p, why) in eps.iter().take(30) {
        let _ = writeln!(c, "- `{p}` — {why}");
    }

    let top = graph.top_by_fan_in(TOP_SYMBOLS);
    let _ = writeln!(c, "\n## Most depended-on symbols\n");
    if top.is_empty() {
        let _ = writeln!(c, "No resolved call relationships.");
    } else {
        let _ = writeln!(c, "| Symbol | Kind | Callers | Location |\n|---|---|---:|---|");
        for (s, n) in top {
            let _ = writeln!(
                c,
                "| `{}` | {} | {} | `{}:{}` |",
                md_escape(&s.qualified_name),
                kind_label(s.kind),
                n,
                s.location.path,
                s.location.lines.start
            );
        }
    }

    let cycles = graph.import_cycles();
    let _ = writeln!(c, "\n## Import cycles\n");
    if cycles.is_empty() {
        let _ = writeln!(c, "None detected.");
    }
    for cyc in &cycles {
        let _ = writeln!(c, "- {} files: {}", cyc.len(), cyc.iter().map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", "));
    }

    KnowledgeDocDraft { slug: "index".into(), kind: KnowledgeDocKind::Index, title: "Repository overview".into(), content: c }
}

fn module_doc(
    name: &str,
    m: &ModuleInfo<'_>,
    graph: &CodeGraph,
    medges: &BTreeMap<(String, String), (usize, usize)>,
    cycles: &[Vec<String>],
) -> KnowledgeDocDraft {
    let mut c = String::new();
    let _ = writeln!(c, "# Module `{name}`\n");
    let _ = writeln!(
        c,
        "{} files · {} lines · {} symbols ({} exported) · {}\n",
        m.files.len(),
        m.lines,
        m.symbols,
        m.exported,
        langs_str(&m.langs)
    );

    // Responsibilities: exported, non-test symbols ranked by fan-in, with their doc's first line.
    let mut exported: Vec<(&Symbol, usize)> = m
        .files
        .iter()
        .filter(|f| !is_test_path(&f.path))
        .flat_map(|f| f.symbols.iter())
        .filter(|s| s.exported && !matches!(s.kind, SymbolKind::Impl))
        .map(|s| (s, graph.fan_in(&s.id)))
        .collect();
    let rank = |k: SymbolKind| match k {
        SymbolKind::Trait | SymbolKind::Interface | SymbolKind::Class | SymbolKind::Struct | SymbolKind::Enum => 0,
        SymbolKind::Function => 1,
        SymbolKind::Module | SymbolKind::TypeAlias => 2,
        SymbolKind::Method => 3,
        _ => 4,
    };
    exported.sort_by(|a, b| b.1.cmp(&a.1).then(rank(a.0.kind).cmp(&rank(b.0.kind))).then_with(|| a.0.id.cmp(&b.0.id)));
    let _ = writeln!(c, "## Responsibilities\n\nExported symbols (by number of callers), with the first line of their documentation:\n");
    if exported.is_empty() {
        let _ = writeln!(c, "No exported symbols.");
    }
    for (s, n) in exported.iter().take(MODULE_SYMBOLS) {
        let doc = s.doc.as_deref().map(first_line).filter(|d| !d.is_empty());
        let callers = if *n > 0 { format!(", {n} callers") } else { String::new() };
        match doc {
            Some(d) => {
                let _ = writeln!(c, "- `{}` ({}{callers}) — {}", s.qualified_name, kind_label(s.kind), md_escape(d));
            }
            None => {
                let _ = writeln!(c, "- `{}` ({}{callers})", s.qualified_name, kind_label(s.kind));
            }
        }
    }
    if exported.len() > MODULE_SYMBOLS {
        let _ = writeln!(c, "- … and {} more", exported.len() - MODULE_SYMBOLS);
    }

    // Key files.
    let mut files: Vec<(&ParsedFile, usize)> = m.files.iter().map(|f| (*f, graph.importers(&f.path).len())).collect();
    files.sort_by(|a, b| (b.1 + b.0.symbols.len()).cmp(&(a.1 + a.0.symbols.len())).then_with(|| a.0.path.cmp(&b.0.path)));
    let _ = writeln!(c, "\n## Key files\n\n| File | Lines | Symbols | Exported | Imported by |\n|---|---:|---:|---:|---:|");
    for (f, imp) in files.iter().take(15) {
        let _ = writeln!(
            c,
            "| `{}` | {} | {} | {} | {} |",
            f.path,
            f.line_count,
            f.symbols.len(),
            f.symbols.iter().filter(|s| s.exported).count(),
            imp
        );
    }

    // Dependencies.
    let out: Vec<String> =
        medges.iter().filter(|((f, _), _)| f == name).map(|((_, t), (i, k))| format!("`{t}` ({i} imports, {k} calls)")).collect();
    let inn: Vec<String> =
        medges.iter().filter(|((_, t), _)| t == name).map(|((f, _), (i, k))| format!("`{f}` ({i} imports, {k} calls)")).collect();
    let _ = writeln!(c, "\n## Dependencies\n");
    let _ = writeln!(c, "- Depends on: {}", if out.is_empty() { "none".into() } else { out.join(", ") });
    let _ = writeln!(c, "- Used by: {}", if inn.is_empty() { "none".into() } else { inn.join(", ") });

    // Risk areas: high fan-in symbols and files in cycles.
    let mut risky: Vec<(&Symbol, usize, usize)> = m
        .files
        .iter()
        .flat_map(|f| f.symbols.iter())
        .map(|s| {
            let callers = graph.callers(&s.id);
            let other_modules: BTreeSet<String> = callers.iter().map(|c| module_key(&c.location.path)).filter(|k| k != name).collect();
            (s, callers.len(), other_modules.len())
        })
        .filter(|(_, n, _)| *n >= 3)
        .collect();
    risky.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.id.cmp(&b.0.id)));
    let in_cycles: Vec<&String> = cycles.iter().flatten().filter(|p| m.files.iter().any(|f| f.path == **p)).collect();
    let _ = writeln!(c, "\n## Risk areas\n");
    if risky.is_empty() && in_cycles.is_empty() {
        let _ = writeln!(c, "No symbol has 3 or more callers and no file is in an import cycle.");
    }
    for (s, n, om) in risky.iter().take(10) {
        let _ = writeln!(
            c,
            "- `{}` — {n} callers, from {om} other module(s); changes here have a wide blast radius (`{}:{}`)",
            s.qualified_name, s.location.path, s.location.lines.start
        );
    }
    for p in in_cycles {
        let _ = writeln!(c, "- `{p}` is part of an import cycle");
    }

    KnowledgeDocDraft {
        slug: format!("module-{}", slugify(name)),
        kind: KnowledgeDocKind::Module,
        title: format!("Module {name}"),
        content: c,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Case {
    Snake,
    Camel,
    Pascal,
    Screaming,
    /// Single lowercase word: compatible with snake and camel.
    Lower,
    Other,
}

impl Case {
    fn label(self) -> &'static str {
        match self {
            Case::Snake => "snake_case",
            Case::Camel => "camelCase",
            Case::Pascal => "PascalCase",
            Case::Screaming => "SCREAMING_SNAKE_CASE",
            Case::Lower => "lowercase",
            Case::Other => "mixed",
        }
    }
}

fn classify_case(name: &str) -> Case {
    let n = name.trim_start_matches(['_', '#', '$']).trim_end_matches('_');
    if n.is_empty() {
        return Case::Other;
    }
    let has_lower = n.chars().any(|c| c.is_lowercase());
    let has_upper = n.chars().any(|c| c.is_uppercase());
    let has_us = n.contains('_');
    let first_upper = n.chars().next().is_some_and(char::is_uppercase);
    match (has_lower, has_upper, has_us) {
        (false, true, _) => Case::Screaming,
        (true, false, true) => Case::Snake,
        (true, false, false) => Case::Lower,
        (true, true, false) if first_upper => Case::Pascal,
        (true, true, false) => Case::Camel,
        _ => Case::Other,
    }
}

/// Naming-style statement for a group of names, or None if too few samples.
fn naming_line(lang: &str, what: &str, names: &[&str]) -> Option<String> {
    if names.len() < 3 {
        return None;
    }
    let mut counts: BTreeMap<Case, usize> = BTreeMap::new();
    for n in names {
        *counts.entry(classify_case(n)).or_default() += 1;
    }
    let lower = counts.get(&Case::Lower).copied().unwrap_or(0);
    let (dom, dom_n) = counts.iter().filter(|(c, _)| **c != Case::Lower).max_by_key(|(_, n)| **n).map(|(c, n)| (*c, *n))?;
    // Single lowercase words are consistent with snake_case and camelCase.
    let consistent = if matches!(dom, Case::Snake | Case::Camel) { dom_n + lower } else { dom_n };
    let mut line = format!("{lang} {what}: {} of {} names ({}) are {}", consistent, names.len(), pct(consistent, names.len()), dom.label());
    let outliers: Vec<&str> = names
        .iter()
        .copied()
        .filter(|n| {
            let c = classify_case(n);
            c != dom && !(c == Case::Lower && matches!(dom, Case::Snake | Case::Camel))
        })
        .take(5)
        .collect();
    if !outliers.is_empty() {
        let _ = write!(line, "; exceptions include {}", outliers.iter().map(|o| format!("`{o}`")).collect::<Vec<_>>().join(", "));
    }
    Some(line)
}

/// Convention statements derived from symbol names, signatures and call sites.
pub(crate) fn conventions(files: &[ParsedFile]) -> Vec<String> {
    let mut out = Vec::new();
    let mut by_lang: BTreeMap<&'static str, Vec<&ParsedFile>> = BTreeMap::new();
    for f in files.iter().filter(|f| f.language != Language::Unknown) {
        by_lang.entry(lang_label(f.language)).or_default().push(f);
    }
    for (lang, fs) in &by_lang {
        let syms: Vec<&Symbol> = fs.iter().flat_map(|f| f.symbols.iter()).collect();
        let names = |pred: &dyn Fn(&Symbol) -> bool| -> Vec<&str> {
            syms.iter().filter(|s| pred(s)).map(|s| s.name.as_str()).filter(|n| !n.starts_with("__")).collect()
        };
        let funcs = names(&|s| matches!(s.kind, SymbolKind::Function | SymbolKind::Method));
        let types = names(&|s| {
            matches!(
                s.kind,
                SymbolKind::Class
                    | SymbolKind::Struct
                    | SymbolKind::Enum
                    | SymbolKind::Interface
                    | SymbolKind::Trait
                    | SymbolKind::TypeAlias
            )
        });
        let consts = names(&|s| s.kind == SymbolKind::Constant);
        out.extend(naming_line(lang, "functions/methods", &funcs));
        out.extend(naming_line(lang, "types", &types));
        out.extend(naming_line(lang, "constants", &consts));

        // Documentation coverage of exported symbols.
        let exported: Vec<&&Symbol> = syms.iter().filter(|s| s.exported && s.kind != SymbolKind::Impl).collect();
        if exported.len() >= 3 {
            let documented = exported.iter().filter(|s| s.doc.is_some()).count();
            out.push(format!(
                "{lang} docs: {documented} of {} exported symbols ({}) have doc comments",
                exported.len(),
                pct(documented, exported.len())
            ));
        }

        // Error handling idioms.
        let calls: HashMap<&str, usize> = fs.iter().flat_map(|f| f.calls.iter()).fold(HashMap::new(), |mut m, c| {
            *m.entry(c.callee_name.as_str()).or_default() += 1;
            m
        });
        let count = |names: &[&str]| names.iter().map(|n| calls.get(n).copied().unwrap_or(0)).sum::<usize>();
        let error_types: Vec<&str> = syms
            .iter()
            .filter(|s| matches!(s.kind, SymbolKind::Class | SymbolKind::Struct | SymbolKind::Enum))
            .map(|s| s.name.as_str())
            .filter(|n| n.ends_with("Error") || n.ends_with("Exception"))
            .collect();
        let fns: Vec<&&Symbol> = syms.iter().filter(|s| matches!(s.kind, SymbolKind::Function | SymbolKind::Method)).collect();
        let sig = |s: &Symbol| s.signature.clone().unwrap_or_default();
        let mut parts: Vec<String> = Vec::new();
        match *lang {
            "Rust" => {
                let result_fns = fns.iter().filter(|s| sig(s).split("->").nth(1).is_some_and(|r| r.contains("Result"))).count();
                if !fns.is_empty() {
                    parts.push(format!("{result_fns} of {} functions return `Result`", fns.len()));
                }
                for (label, names) in [
                    ("`map_err`", &["map_err"][..]),
                    ("`unwrap()`", &["unwrap"][..]),
                    ("`expect()`", &["expect"][..]),
                    ("`ok_or`/`ok_or_else`", &["ok_or", "ok_or_else"][..]),
                    ("`context`/`with_context`", &["context", "with_context"][..]),
                ] {
                    let n = count(names);
                    if n > 0 {
                        parts.push(format!("{label} called {n} time{}", if n == 1 { "" } else { "s" }));
                    }
                }
            }
            "Go" => {
                let err_fns = fns.iter().filter(|s| {
                    let t = sig(s);
                    t.ends_with(" error") || t.ends_with(", error)") || t.ends_with("error)")
                });
                let n = err_fns.count();
                if !fns.is_empty() {
                    parts.push(format!("{n} of {} functions return `error`", fns.len()));
                }
                for (label, names) in
                    [("`fmt.Errorf`", &["Errorf"][..]), ("`errors.Wrap`/`Wrapf`", &["Wrap", "Wrapf"][..]), ("`panic`", &["panic"][..])]
                {
                    let n = count(names);
                    if n > 0 {
                        parts.push(format!("{label} called {n} time{}", if n == 1 { "" } else { "s" }));
                    }
                }
            }
            "Java" => {
                let n = fns.iter().filter(|s| sig(s).contains(" throws ")).count();
                if n > 0 {
                    parts.push(format!("{n} methods declare `throws`"));
                }
            }
            "JavaScript" | "TypeScript" | "TSX" => {
                for (label, names) in [("`.catch()`", &["catch"][..]), ("`reject()`", &["reject"][..])] {
                    let n = count(names);
                    if n > 0 {
                        parts.push(format!("{label} called {n} time{}", if n == 1 { "" } else { "s" }));
                    }
                }
            }
            _ => {}
        }
        if !error_types.is_empty() {
            let mut et = error_types.clone();
            et.sort_unstable();
            et.dedup();
            let shown: Vec<String> = et.iter().take(8).map(|e| format!("`{e}`")).collect();
            parts.push(format!("{} error types defined ({})", et.len(), shown.join(", ")));
        }
        if !parts.is_empty() {
            out.push(format!("{lang} error handling: {}", parts.join("; ")));
        }
    }

    // Test layout.
    let tests: Vec<&ParsedFile> = files.iter().filter(|f| is_test_path(&f.path)).collect();
    let sources = files.iter().filter(|f| f.language != Language::Unknown && !is_test_path(&f.path)).count();
    let mut layout: BTreeMap<&str, usize> = BTreeMap::new();
    for f in &tests {
        let p = f.path.as_str();
        let name = basename(p);
        let key = if p.split('/').any(|d| d == "__tests__") {
            "`__tests__/` directories"
        } else if name.ends_with("_test.go") {
            "`*_test.go` next to sources"
        } else if name.starts_with("test_") && name.ends_with(".py") {
            "`test_*.py` files"
        } else if name.ends_with("_test.py") {
            "`*_test.py` files"
        } else if name.contains(".test.") || name.contains(".spec.") {
            "`*.test.*` / `*.spec.*` files"
        } else if name.ends_with("Test.java") || name.ends_with("Tests.java") {
            "`*Test.java` classes"
        } else if p.split('/').any(|d| d == "tests" || d == "test") {
            "`tests/` directories"
        } else {
            "other test files"
        };
        *layout.entry(key).or_default() += 1;
    }
    let inline = files
        .iter()
        .filter(|f| f.language == Language::Rust && f.symbols.iter().any(|s| s.kind == SymbolKind::Module && s.name == "tests"))
        .count();
    if !tests.is_empty() || inline > 0 {
        let mut parts: Vec<String> = layout.iter().map(|(k, n)| format!("{n} in {k}")).collect();
        if inline > 0 {
            parts.push(format!("{inline} Rust files with inline `mod tests`"));
        }
        out.push(format!("Tests: {} test files for {} source files; {}", tests.len(), sources, parts.join(", ")));
    } else if sources > 0 {
        out.push(format!("Tests: no test files detected among {sources} source files"));
    }
    out
}

fn conventions_doc(files: &[ParsedFile]) -> KnowledgeDocDraft {
    let lines = conventions(files);
    let mut c = String::from("# Conventions\n\nDetected statistically from parsed symbols, signatures and call sites.\n\n");
    if lines.is_empty() {
        c.push_str("Not enough parsed code to infer conventions.\n");
    }
    for l in lines {
        let _ = writeln!(c, "- {l}");
    }
    KnowledgeDocDraft { slug: "conventions".into(), kind: KnowledgeDocKind::Conventions, title: "Conventions".into(), content: c }
}

/// Generate the static knowledge docs: one index, one per module, one
/// conventions doc and one per instruction file.
pub fn generate_static(
    graph: &CodeGraph,
    files: &[ParsedFile],
    instruction_files: &[(String, String)],
    readme: Option<&str>,
) -> Vec<KnowledgeDocDraft> {
    let mut docs = vec![index_doc(graph, files, readme)];
    let mods = modules(files);
    let medges = module_edges(graph);
    let cycles = graph.import_cycles();
    for (name, m) in &mods {
        docs.push(module_doc(name, m, graph, &medges, &cycles));
    }
    docs.push(conventions_doc(files));
    for (path, content) in instruction_files {
        docs.push(KnowledgeDocDraft {
            slug: format!("instructions-{}", slugify(path)),
            kind: KnowledgeDocKind::Instructions,
            title: path.clone(),
            content: format!("<!-- source: {path} -->\n\n{content}"),
        });
    }
    docs
}

/// Assemble `RepoKnowledge` for `CodeContext::knowledge()`.
pub fn build_repo_knowledge(
    graph: &CodeGraph,
    files: &[ParsedFile],
    instruction_files: &[(String, String)],
    test_hints: &[TestCommandHint],
    readme: Option<&str>,
) -> RepoKnowledge {
    let langs = language_stats(files);
    let total_syms: usize = files.iter().map(|f| f.symbols.len()).sum();
    let mut overview = format!("{} files, {} symbols.", files.len(), total_syms);
    let lang_list: Vec<String> =
        langs.iter().filter(|(l, _)| *l != Language::Unknown).map(|(l, s)| format!("{} ({} files)", lang_label(*l), s.files)).collect();
    if !lang_list.is_empty() {
        let _ = write!(overview, " Languages: {}.", lang_list.join(", "));
    }
    let mods: Vec<String> = modules(files).into_keys().filter(|k| k != "(root)").take(20).collect();
    if !mods.is_empty() {
        let _ = write!(overview, " Modules: {}.", mods.join(", "));
    }
    let eps: Vec<String> = entry_points(files).into_iter().map(|(p, _)| p).take(10).collect();
    if !eps.is_empty() {
        let _ = write!(overview, " Entry points: {}.", eps.join(", "));
    }
    let top: Vec<String> = graph.top_by_fan_in(5).into_iter().map(|(s, n)| format!("{} ({n} callers)", s.qualified_name)).collect();
    if !top.is_empty() {
        let _ = write!(overview, " Most depended-on: {}.", top.join(", "));
    }
    let cycles = graph.import_cycles().len();
    if cycles > 0 {
        let _ = write!(overview, " Import cycles: {cycles}.");
    }
    if let Some(ex) = readme.and_then(readme_excerpt) {
        let _ = write!(overview, "\nREADME: {ex}");
    }
    RepoKnowledge {
        overview,
        instruction_files: instruction_files.to_vec(),
        conventions: conventions(files),
        languages: langs.iter().filter(|(l, _)| *l != Language::Unknown).map(|(l, s)| (*l, s.files as u32)).collect(),
        test_commands: test_hints.iter().map(|h| h.command.clone()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_file;

    #[test]
    fn module_keys() {
        assert_eq!(module_key("README.md"), "(root)");
        assert_eq!(module_key("crates/mantis-core/src/lib.rs"), "crates/mantis-core");
        assert_eq!(module_key("web/src/App.tsx"), "web");
        assert_eq!(module_key("src/main.rs"), "src");
        assert_eq!(module_key("src/db/pool.rs"), "src/db");
    }

    #[test]
    fn case_classification() {
        assert_eq!(classify_case("parse_file"), Case::Snake);
        assert_eq!(classify_case("parseFile"), Case::Camel);
        assert_eq!(classify_case("ParsedFile"), Case::Pascal);
        assert_eq!(classify_case("MAX_SIZE"), Case::Screaming);
        assert_eq!(classify_case("run"), Case::Lower);
        assert_eq!(classify_case("_private_thing"), Case::Snake);
    }

    #[test]
    fn docs_are_derived_from_data() {
        let files = vec![
            parse_file("src/db/pool.rs", "/// Pool of connections.\npub struct Pool;\npub fn get_conn() -> Result<u8, Error> { Ok(1) }\npub fn release_conn() {}\npub fn badName() {}\n"),
            parse_file("src/api/handlers.rs", "use crate::db::pool;\npub fn list() { get_conn().unwrap(); }\npub fn show() { get_conn().unwrap(); }\npub fn create() { get_conn().expect(\"x\"); }\n"),
            parse_file("src/main.rs", "fn main() { list(); }\n"),
        ];
        let g = CodeGraph::build(&files);
        let docs = generate_static(
            &g,
            &files,
            &[("AGENTS.md".into(), "Use snake_case.".into())],
            Some("# Title\n\n[![b](x)](y)\n\nFast pool.\nVery fast.\n\nMore."),
        );
        let slugs: Vec<&str> = docs.iter().map(|d| d.slug.as_str()).collect();
        assert_eq!(slugs, vec!["index", "module-src", "module-src-api", "module-src-db", "conventions", "instructions-agents-md"]);
        let index = &docs[0].content;
        assert!(index.contains("> Fast pool. Very fast."), "{index}");
        assert!(index.contains("| Rust | 3 |"), "{index}");
        assert!(index.contains("`src/main.rs` — conventional entry file `main.rs`, defines `main`"), "{index}");
        assert!(index.contains("| `get_conn` | function | 3 |"), "{index}");
        let db = &docs[3].content;
        assert!(db.contains("`Pool` (struct) — Pool of connections."), "{db}");
        assert!(db.contains("`get_conn` — 3 callers, from 1 other module(s)"), "{db}");
        assert!(db.contains("Used by: `src/api` (0 imports, 3 calls)"), "{db}");
        let conv = &docs[4].content;
        assert!(conv.contains("Rust functions/methods: 6 of 7 names (86%) are snake_case; exceptions include `badName`"), "{conv}");
        assert!(conv.contains("1 of 7 functions return `Result`"), "{conv}");
        assert!(conv.contains("`unwrap()` called 2 times"), "{conv}");
        assert_eq!(docs[5].kind, KnowledgeDocKind::Instructions);
        assert!(docs[5].content.contains("Use snake_case."));

        let k = build_repo_knowledge(&g, &files, &[], &[], None);
        assert!(k.overview.starts_with("3 files, 8 symbols. Languages: Rust (3 files)."), "{}", k.overview);
        assert_eq!(k.languages, vec![(Language::Rust, 3)]);
        assert!(!k.conventions.is_empty());
    }
}
