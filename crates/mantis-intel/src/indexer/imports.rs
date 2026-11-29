//! Resolve raw import strings to repository paths (heuristic, per language).

use mantis_core::{Language, ParsedFile};
use std::collections::{HashMap, HashSet};

struct PathIndex<'a> {
    all: &'a HashSet<String>,
    by_basename: HashMap<&'a str, Vec<&'a str>>,
    /// dir -> non-test Go files in it (sorted)
    go_dirs: HashMap<&'a str, Vec<&'a str>>,
    /// crate name (underscored) -> crate `src` dir
    rust_crates: HashMap<String, String>,
}

fn dirname(path: &str) -> &str {
    path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

fn basename(path: &str) -> &str {
    path.rsplit_once('/').map(|(_, f)| f).unwrap_or(path)
}

fn join(dir: &str, rel: &str) -> String {
    if dir.is_empty() {
        rel.to_string()
    } else if rel.is_empty() {
        dir.to_string()
    } else {
        format!("{dir}/{rel}")
    }
}

/// Join and normalize `.` / `..`; `None` if it escapes the repository root.
fn normalize(dir: &str, rel: &str) -> Option<String> {
    let mut parts: Vec<&str> = if dir.is_empty() { Vec::new() } else { dir.split('/').collect() };
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

impl<'a> PathIndex<'a> {
    fn new(all: &'a HashSet<String>) -> Self {
        let mut by_basename: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut go_dirs: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut rust_crates = HashMap::new();
        for p in all {
            by_basename.entry(basename(p)).or_default().push(p.as_str());
            if p.ends_with(".go") && !p.ends_with("_test.go") {
                go_dirs.entry(dirname(p)).or_default().push(p.as_str());
            }
            if let Some(src_dir) = p.strip_suffix("/lib.rs").filter(|d| d.ends_with("src")) {
                let crate_dir = dirname(src_dir);
                let name = basename(crate_dir);
                if !name.is_empty() && crate_dir != src_dir {
                    rust_crates.insert(name.replace('-', "_"), src_dir.to_string());
                }
            }
        }
        for v in by_basename.values_mut().chain(go_dirs.values_mut()) {
            v.sort_unstable();
        }
        Self { all, by_basename, go_dirs, rust_crates }
    }

    fn has(&self, p: &str) -> bool {
        self.all.contains(p)
    }

    fn first_existing(&self, candidates: impl IntoIterator<Item = String>) -> Option<String> {
        candidates.into_iter().find(|c| self.has(c))
    }
}

/// Fill `ImportRef::resolved_path` for every import that points at a file in
/// `all_paths`. External / standard-library imports stay `None`.
pub fn resolve_imports(files: &mut [ParsedFile], all_paths: &HashSet<String>) {
    let idx = PathIndex::new(all_paths);
    for f in files.iter_mut() {
        let path = f.path.clone();
        let lang = f.language;
        for imp in &mut f.imports {
            let resolved = match lang {
                Language::Rust => rust(&idx, &path, &imp.raw),
                Language::Python => python(&idx, &path, &imp.raw),
                Language::JavaScript | Language::TypeScript | Language::Tsx => js(&idx, &path, &imp.raw),
                Language::Go => go(&idx, &imp.raw),
                Language::Java => java(&idx, &imp.raw),
                Language::Unknown => None,
            };
            imp.resolved_path = resolved.filter(|r| *r != path);
        }
    }
}

// ---------------------------------------------------------------- Rust

/// Directory that holds a Rust file's child modules.
fn rust_module_dir(path: &str) -> String {
    let file = basename(path);
    let dir = dirname(path);
    if matches!(file, "lib.rs" | "main.rs" | "mod.rs") {
        dir.to_string()
    } else {
        join(dir, file.trim_end_matches(".rs"))
    }
}

fn rust_crate_root(idx: &PathIndex<'_>, path: &str) -> String {
    let mut dir = dirname(path);
    loop {
        if idx.has(&join(dir, "lib.rs")) || idx.has(&join(dir, "main.rs")) {
            return dir.to_string();
        }
        if dir.is_empty() {
            break;
        }
        dir = dirname(dir);
    }
    dirname(path).to_string()
}

/// File for module `dir/segs...`, trying the longest prefix of `segs` first.
fn rust_module_file(idx: &PathIndex<'_>, base: &str, segs: &[&str]) -> Option<String> {
    for k in (1..=segs.len()).rev() {
        let m = join(base, &segs[..k].join("/"));
        if let Some(f) = idx.first_existing([format!("{m}.rs"), format!("{m}/mod.rs")]) {
            return Some(f);
        }
    }
    let root_files = [join(base, "lib.rs"), join(base, "main.rs"), join(base, "mod.rs")];
    idx.first_existing(root_files).or_else(|| {
        // `base` itself may be a module dir whose file is `base.rs`.
        idx.first_existing([format!("{base}.rs")])
    })
}

fn rust(idx: &PathIndex<'_>, path: &str, raw: &str) -> Option<String> {
    if let Some(m) = raw.strip_prefix("mod ") {
        let dir = rust_module_dir(path);
        return idx.first_existing([join(&dir, &format!("{m}.rs")), join(&dir, &format!("{m}/mod.rs"))]);
    }
    let segs: Vec<&str> = raw.split("::").filter(|s| !s.is_empty() && *s != "*").collect();
    let (first, rest) = segs.split_first()?;
    match *first {
        "std" | "core" | "alloc" => None,
        "crate" => rust_module_file(idx, &rust_crate_root(idx, path), rest),
        "self" => rust_module_file(idx, &rust_module_dir(path), rest),
        "super" => {
            let mut dir = rust_module_dir(path);
            let mut rest = rest;
            dir = dirname(&dir).to_string();
            while let Some(("super", r)) = rest.split_first().map(|(a, b)| (*a, b)) {
                dir = dirname(&dir).to_string();
                rest = r;
            }
            rust_module_file(idx, &dir, rest)
        }
        name => {
            if let Some(root) = idx.rust_crates.get(name) {
                return rust_module_file(idx, root, rest);
            }
            // 2018-edition path relative to the current module (e.g. `use helpers::x`).
            let dir = rust_module_dir(path);
            let m = join(&dir, name);
            let crate_root = rust_crate_root(idx, path);
            let m2 = join(&crate_root, name);
            if idx.first_existing([format!("{m}.rs"), format!("{m}/mod.rs"), format!("{m2}.rs"), format!("{m2}/mod.rs")]).is_some() {
                let base = if idx.has(&format!("{m}.rs")) || idx.has(&format!("{m}/mod.rs")) { dir } else { crate_root };
                return rust_module_file(idx, &base, &segs);
            }
            None
        }
    }
}

// ---------------------------------------------------------------- Python

fn python_module(idx: &PathIndex<'_>, base: &str, segs: &[&str]) -> Option<String> {
    for k in (1..=segs.len()).rev() {
        let m = join(base, &segs[..k].join("/"));
        if let Some(f) = idx.first_existing([format!("{m}.py"), format!("{m}/__init__.py"), format!("{m}.pyi")]) {
            return Some(f);
        }
    }
    None
}

fn python(idx: &PathIndex<'_>, path: &str, raw: &str) -> Option<String> {
    if let Some(stmt) = raw.strip_prefix("from ") {
        let (module, names) = stmt.split_once(" import ").unwrap_or((stmt, ""));
        let m = python_dotted(idx, path, module);
        if m.as_deref().is_some_and(|f| !f.ends_with("__init__.py")) {
            return m;
        }
        // `from pkg import submodule`: prefer the submodule file.
        let sep = if module.ends_with('.') { "" } else { "." };
        for name in names.split(',').map(str::trim).filter(|n| !n.is_empty() && *n != "*") {
            if let Some(f) = python_dotted(idx, path, &format!("{module}{sep}{name}")) {
                return Some(f);
            }
        }
        return m;
    }
    python_dotted(idx, path, raw)
}

fn python_dotted(idx: &PathIndex<'_>, path: &str, raw: &str) -> Option<String> {
    let dots = raw.chars().take_while(|c| *c == '.').count();
    let rest = &raw[dots..];
    let segs: Vec<&str> = rest.split('.').filter(|s| !s.is_empty()).collect();
    if dots > 0 {
        let mut dir = dirname(path).to_string();
        for _ in 1..dots {
            dir = dirname(&dir).to_string();
        }
        if segs.is_empty() {
            return idx.first_existing([join(&dir, "__init__.py")]);
        }
        return python_module(idx, &dir, &segs);
    }
    if segs.is_empty() {
        return None;
    }
    // Absolute import: try every ancestor of the importing file as a source
    // root (nearest first), then `src/`.
    let mut dir = dirname(path);
    loop {
        if let Some(f) = python_module(idx, dir, &segs) {
            return Some(f);
        }
        if dir.is_empty() {
            break;
        }
        dir = dirname(dir);
    }
    python_module(idx, "src", &segs)
}

// ---------------------------------------------------------------- JS / TS

const JS_EXTS: &[&str] = &[".ts", ".tsx", ".d.ts", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts"];

fn js_candidates(idx: &PathIndex<'_>, p: &str) -> Option<String> {
    let mut cands = vec![p.to_string()];
    for e in JS_EXTS {
        cands.push(format!("{p}{e}"));
    }
    for e in JS_EXTS {
        cands.push(format!("{p}/index{e}"));
    }
    // TS ESM style: `./x.js` refers to `./x.ts`.
    for js_ext in [".js", ".jsx", ".mjs", ".cjs"] {
        if let Some(stem) = p.strip_suffix(js_ext) {
            for e in [".ts", ".tsx", ".mts", ".cts"] {
                cands.push(format!("{stem}{e}"));
            }
        }
    }
    idx.first_existing(cands)
}

fn js(idx: &PathIndex<'_>, path: &str, raw: &str) -> Option<String> {
    let dir = dirname(path);
    if raw.starts_with("./") || raw.starts_with("../") || raw == "." || raw == ".." {
        return js_candidates(idx, &normalize(dir, raw)?);
    }
    // Common aliases: `@/x` and `~/x` map to the nearest enclosing `src/`.
    let alias = raw.strip_prefix("@/").or_else(|| raw.strip_prefix("~/"))?;
    let mut d = dir;
    loop {
        if basename(d) == "src" {
            return js_candidates(idx, &join(d, alias));
        }
        if d.is_empty() {
            return js_candidates(idx, &join("src", alias));
        }
        d = dirname(d);
    }
}

// ---------------------------------------------------------------- Go

fn go(idx: &PathIndex<'_>, raw: &str) -> Option<String> {
    let segs: Vec<&str> = raw.split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() < 2 {
        return None; // stdlib like "fmt", or a bare module root we cannot place
    }
    let has_domain = segs[0].contains('.');
    // Always drop at least the first segment (domain or module name); without
    // a domain, require at least two remaining segments to avoid matching
    // stdlib paths like "net/http".
    let min_len = if has_domain { 1 } else { 2 };
    for start in 1..segs.len() {
        let suffix = &segs[start..];
        if suffix.len() < min_len {
            break;
        }
        let dir = suffix.join("/");
        // Also accept the dir nested anywhere (monorepo sub-module).
        let hit = idx.go_dirs.get(dir.as_str()).map(|v| (dir.clone(), v)).or_else(|| {
            idx.go_dirs
                .iter()
                .filter(|(d, _)| d.ends_with(&format!("/{dir}")))
                .min_by_key(|(d, _)| d.len())
                .map(|(d, v)| (d.to_string(), v))
        });
        if let Some((d, files)) = hit {
            let pkg = basename(&d);
            let preferred = files.iter().find(|f| basename(f).trim_end_matches(".go") == pkg);
            return preferred.or_else(|| files.first()).map(|s| s.to_string());
        }
    }
    None
}

// ---------------------------------------------------------------- Java

fn java(idx: &PathIndex<'_>, raw: &str) -> Option<String> {
    let segs: Vec<&str> = raw.split('.').filter(|s| !s.is_empty() && *s != "*").collect();
    // Try the full name, then drop trailing members (static imports, nested classes).
    for k in (1..=segs.len()).rev() {
        let class = segs[k - 1];
        let file = format!("{class}.java");
        let suffix = format!("{}.java", segs[..k].join("/"));
        if let Some(cands) = idx.by_basename.get(file.as_str()) {
            if let Some(hit) = cands.iter().find(|c| **c == suffix || c.ends_with(&format!("/{suffix}"))) {
                return Some(hit.to_string());
            }
        }
        if k + 2 < segs.len() {
            break; // dropped more than member + nested class: stop guessing
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_file;

    fn set(paths: &[&str]) -> HashSet<String> {
        paths.iter().map(|s| s.to_string()).collect()
    }

    fn resolved(f: &ParsedFile) -> Vec<(String, Option<String>)> {
        f.imports.iter().map(|i| (i.raw.clone(), i.resolved_path.clone())).collect()
    }

    #[test]
    fn resolves_rust_modules_and_workspace_crates() {
        let all = set(&[
            "crates/app/src/lib.rs",
            "crates/app/src/db.rs",
            "crates/app/src/db/pool.rs",
            "crates/app/src/config/mod.rs",
            "crates/app-core/src/lib.rs",
            "crates/app-core/src/ids.rs",
        ]);
        let src = "use crate::config::Settings;\nuse crate::db::pool::Pool;\nuse app_core::ids::RepoId;\nuse app_core::Thing;\nuse std::fmt;\nuse serde::Serialize;\nmod db;\n";
        let mut files = vec![
            parse_file("crates/app/src/lib.rs", src),
            parse_file("crates/app/src/db.rs", "mod pool;\nuse super::config;\nuse self::pool::Pool;\n"),
        ];
        resolve_imports(&mut files, &all);
        let r = resolved(&files[0]);
        assert_eq!(r[0].1.as_deref(), Some("crates/app/src/config/mod.rs"));
        assert_eq!(r[1].1.as_deref(), Some("crates/app/src/db/pool.rs"));
        assert_eq!(r[2].1.as_deref(), Some("crates/app-core/src/ids.rs"));
        assert_eq!(r[3].1.as_deref(), Some("crates/app-core/src/lib.rs"));
        assert_eq!(r[4].1, None);
        assert_eq!(r[5].1, None);
        assert_eq!(r[6].1.as_deref(), Some("crates/app/src/db.rs"));
        let r = resolved(&files[1]);
        assert_eq!(r[0].1.as_deref(), Some("crates/app/src/db/pool.rs"));
        assert_eq!(r[1].1.as_deref(), Some("crates/app/src/config/mod.rs"));
        assert_eq!(r[2].1.as_deref(), Some("crates/app/src/db/pool.rs"));
    }

    #[test]
    fn resolves_python_js_go_java() {
        let all = set(&[
            "backend/app/__init__.py",
            "backend/app/models.py",
            "backend/app/core/db.py",
            "backend/app/api/routes.py",
            "web/src/api/client.ts",
            "web/src/components/Button/index.tsx",
            "web/src/App.tsx",
            "internal/store/store.go",
            "internal/store/helpers.go",
            "src/main/java/com/acme/db/Repository.java",
        ]);
        let mut files = vec![
            parse_file("backend/app/api/routes.py", "from ..models import User\nfrom ..core import db\nimport app.core.db\nimport os\n"),
            parse_file("web/src/App.tsx", "import { c } from './api/client.js';\nimport B from './components/Button';\nimport x from '@/api/client';\nimport React from 'react';\n"),
            parse_file("cmd/main.go", "package main\nimport (\n\"fmt\"\n\"github.com/acme/app/internal/store\"\n)\n"),
            parse_file("src/main/java/com/acme/App.java", "import com.acme.db.Repository;\nimport static com.acme.db.Repository.find;\nimport java.util.List;\nclass App {}\n"),
        ];
        resolve_imports(&mut files, &all);
        let r: Vec<Option<String>> = files.iter().flat_map(|f| f.imports.iter().map(|i| i.resolved_path.clone())).collect();
        let s = |x: &str| Some(x.to_string());
        assert_eq!(
            r,
            vec![
                s("backend/app/models.py"),
                s("backend/app/core/db.py"),
                s("backend/app/core/db.py"),
                None,
                s("web/src/api/client.ts"),
                s("web/src/components/Button/index.tsx"),
                s("web/src/api/client.ts"),
                None,
                None,
                s("internal/store/store.go"),
                s("src/main/java/com/acme/db/Repository.java"),
                s("src/main/java/com/acme/db/Repository.java"),
                None,
            ]
        );
    }
}
