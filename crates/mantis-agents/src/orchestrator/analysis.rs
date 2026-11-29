//! Change analysis: which files and symbols a change set touches, how
//! signatures moved, and who depends on them.
//!
//! `CodeContext` exposes symbols at head plus base file text, so changed
//! symbols are computed here: a head symbol is *touched* when its range
//! contains an added line or a deletion point; it is *Added* when no
//! definition with that name exists in the base text, else *Modified* (old
//! signature/arity recovered heuristically from base text). *Removed*
//! symbols are definitions found on removed diff lines (or in deleted files)
//! that no longer exist in the head file.

use crate::util::{glob_match, is_test_path, signature_arity, Arity};
use mantis_core::{
    CodeContext, CodeLocation, DiffLineKind, Edge, FileChangeKind, FileDiff, Language, LineRange, Result, ReviewRequest, Symbol, SymbolKind,
};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolChange {
    Added,
    Modified,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangedSymbol {
    /// For removed symbols: a synthesized symbol whose location is in the *base* file.
    pub symbol: Symbol,
    pub change: SymbolChange,
    pub old_signature: Option<String>,
    pub new_signature: Option<String>,
    pub old_arity: Option<Arity>,
    pub new_arity: Option<Arity>,
    /// Head line nearest to the change (commentable anchor).
    pub anchor_line: u32,
    pub dependents: Vec<Symbol>,
    pub dependent_edges: Vec<Edge>,
}

impl ChangedSymbol {
    pub fn arity_changed(&self) -> bool {
        matches!((self.old_arity, self.new_arity), (Some(a), Some(b)) if a != b)
    }
    pub fn is_callable(&self) -> bool {
        matches!(self.symbol.kind, SymbolKind::Function | SymbolKind::Method)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    pub language: Language,
    pub diff: FileDiff,
    pub head: Option<String>,
    pub base: Option<String>,
    pub symbols: Vec<Symbol>,
    pub added_lines: BTreeSet<u32>,
    /// Head lines adjacent to removed lines (deletion points).
    pub deletion_points: BTreeSet<u32>,
    pub is_test: bool,
}

impl FileChange {
    pub fn head_lines(&self) -> Vec<&str> {
        self.head.as_deref().map(|h| h.lines().collect()).unwrap_or_default()
    }
    pub fn is_manifest(&self) -> bool {
        let name = self.path.rsplit('/').next().unwrap_or(&self.path);
        matches!(
            name,
            "package.json" | "requirements.txt" | "Cargo.toml" | "go.mod" | "pyproject.toml" | "Pipfile" | "pom.xml" | "build.gradle"
        )
    }
    pub fn is_code(&self) -> bool {
        self.language != Language::Unknown && self.diff.change != FileChangeKind::Deleted && !self.diff.is_binary
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChangeAnalysis {
    pub files: Vec<FileChange>,
    pub changed_symbols: Vec<ChangedSymbol>,
    /// path → related test files (from `CodeContext::related_tests`).
    pub related_tests: HashMap<String, Vec<String>>,
    pub ignored_files: Vec<String>,
}

impl ChangeAnalysis {
    pub fn file(&self, path: &str) -> Option<&FileChange> {
        self.files.iter().find(|f| f.path == path)
    }
    pub fn diff_for(&self, path: &str) -> Option<&FileDiff> {
        self.file(path).map(|f| &f.diff)
    }
}

static RUST_DEF: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"^\s*(?P<pub>pub(\([^)]*\))?\s+)?(default\s+)?(const\s+)?(async\s+)?(unsafe\s+)?(extern\s+"[^"]*"\s+)?fn\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)"#).unwrap()
});
static PY_DEF: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*(async\s+)?def\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)\s*\(").unwrap());
static JS_FN: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*(?P<export>export\s+(default\s+)?)?(async\s+)?function\s*\*?\s*(?P<name>[A-Za-z_$][\w$]*)\s*[<(]").unwrap()
});
static JS_ARROW: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*(?P<export>export\s+)?(const|let|var)\s+(?P<name>[A-Za-z_$][\w$]*)\s*(:[^=]+)?=\s*(async\s+)?(function\b|\([^)]*\)\s*(:[^=]+)?=>|[A-Za-z_$][\w$]*\s*=>)").unwrap()
});
static GO_DEF: Lazy<Regex> = Lazy::new(|| Regex::new(r"^func\s+(\([^)]*\)\s*)?(?P<name>[A-Za-z_][A-Za-z0-9_]*)\s*[\[(]").unwrap());
static JAVA_DEF: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*(?P<mods>((public|private|protected|static|final|abstract|synchronized|native)\s+)+)[\w<>\[\],.? ]+\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)\s*\(").unwrap()
});

/// A definition on a single line: (name, exported).
pub fn definition_on_line(line: &str, lang: Language) -> Option<(String, bool)> {
    match lang {
        Language::Rust => RUST_DEF.captures(line).map(|c| (c["name"].to_string(), c.name("pub").is_some())),
        Language::Python => PY_DEF.captures(line).map(|c| {
            let n = c["name"].to_string();
            let exported = !n.starts_with('_');
            (n, exported)
        }),
        Language::JavaScript | Language::TypeScript | Language::Tsx => {
            JS_FN.captures(line).or_else(|| JS_ARROW.captures(line)).map(|c| (c["name"].to_string(), c.name("export").is_some()))
        }
        Language::Go => GO_DEF.captures(line).map(|c| {
            let n = c["name"].to_string();
            let exported = n.chars().next().is_some_and(|ch| ch.is_uppercase());
            (n, exported)
        }),
        Language::Java => JAVA_DEF.captures(line).and_then(|c| {
            let n = c["name"].to_string();
            if matches!(n.as_str(), "if" | "for" | "while" | "switch" | "catch" | "return" | "new") {
                return None;
            }
            Some((n, c["mods"].contains("public")))
        }),
        Language::Unknown => None,
    }
}

/// Signature text starting at `line_idx` (0-based) until parentheses balance (≤ 12 lines).
pub fn signature_from(lines: &[&str], line_idx: usize) -> String {
    let mut sig = String::new();
    let mut depth = 0i32;
    let mut seen_open = false;
    for l in lines.iter().skip(line_idx).take(12) {
        sig.push_str(l.trim());
        sig.push(' ');
        for c in l.chars() {
            match c {
                '(' => {
                    depth += 1;
                    seen_open = true;
                }
                ')' => depth -= 1,
                _ => {}
            }
        }
        if seen_open && depth <= 0 {
            break;
        }
    }
    sig.trim().to_string()
}

/// Find the definition of `name` in `text`: (1-based line, signature).
pub fn find_definition(text: &str, name: &str, lang: Language) -> Option<(u32, String)> {
    let lines: Vec<&str> = text.lines().collect();
    for (i, l) in lines.iter().enumerate() {
        if let Some((n, _)) = definition_on_line(l, lang) {
            if n == name {
                return Some((i as u32 + 1, signature_from(&lines, i)));
            }
        }
    }
    None
}

fn deletion_points(diff: &FileDiff) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    for h in &diff.hunks {
        let mut last_new: Option<u32> = None;
        let mut pending = false;
        for l in &h.lines {
            match l.kind {
                DiffLineKind::Removed => pending = true,
                _ => {
                    if let Some(n) = l.new_line {
                        if pending {
                            out.insert(n);
                            if let Some(p) = last_new {
                                out.insert(p);
                            }
                            pending = false;
                        }
                        last_new = Some(n);
                    }
                }
            }
        }
        if pending {
            if let Some(p) = last_new {
                out.insert(p);
            } else {
                out.insert(h.new_start.max(1));
            }
        }
    }
    out
}

/// Nearest head line to a base line inside the diff (for removed-symbol anchors).
fn anchor_for_old_line(diff: &FileDiff, old: u32) -> u32 {
    let mut best: Option<u32> = None;
    for h in &diff.hunks {
        let mut last_new = None;
        for l in &h.lines {
            if let Some(n) = l.new_line {
                last_new = Some(n);
            }
            if l.old_line == Some(old) {
                best = last_new.or(Some(h.new_start.max(1)));
            }
        }
        if best.is_some() {
            break;
        }
    }
    best.unwrap_or(1).max(1)
}

/// Compute the change analysis for a request. `ignore_patterns` are applied here.
pub async fn analyze(ctx: &dyn CodeContext, req: &ReviewRequest, dependents_depth: u32) -> Result<ChangeAnalysis> {
    let mut out = ChangeAnalysis::default();
    for diff in &req.changes.files {
        let path = diff.path.trim_start_matches("./").to_string();
        if req.config.ignore_patterns.iter().any(|p| glob_match(p, &path)) {
            out.ignored_files.push(path);
            continue;
        }
        let language = Language::from_path(&path);
        let head = if diff.change == FileChangeKind::Deleted { None } else { ctx.read_file(&path).await? };
        let base_path = diff.old_path.clone().unwrap_or_else(|| path.clone());
        let base = if diff.change == FileChangeKind::Added { None } else { ctx.read_base_file(&base_path).await? };
        let symbols = if head.is_some() { ctx.symbols_in_file(&path).await? } else { vec![] };
        let fc = FileChange {
            added_lines: diff.added_lines().into_iter().collect(),
            deletion_points: deletion_points(diff),
            is_test: is_test_path(&path),
            path: path.clone(),
            language,
            diff: diff.clone(),
            head,
            base,
            symbols,
        };
        if !fc.is_test && fc.is_code() {
            let tests = ctx.related_tests(&path).await.unwrap_or_default();
            out.related_tests.insert(path.clone(), tests);
        }
        out.files.push(fc);
    }

    for fc in &out.files {
        // Touched head symbols.
        if fc.head.is_some() {
            for s in &fc.symbols {
                if matches!(s.kind, SymbolKind::Module | SymbolKind::Impl) {
                    continue;
                }
                let r = s.location.lines;
                let touched =
                    fc.added_lines.iter().any(|l| r.contains(*l)) || fc.deletion_points.iter().any(|l| r.contains(*l) && *l > r.start);
                if !touched {
                    continue;
                }
                // Containers (class/struct...) count only when wholly new; their members are tracked individually.
                let base_def = fc.base.as_deref().and_then(|b| find_definition(b, &s.name, fc.language));
                let is_container =
                    matches!(s.kind, SymbolKind::Class | SymbolKind::Struct | SymbolKind::Enum | SymbolKind::Interface | SymbolKind::Trait);
                if is_container && base_def.is_some() {
                    continue;
                }
                let new_signature = s.signature.clone().or_else(|| {
                    fc.head.as_deref().map(|h| {
                        let lines: Vec<&str> = h.lines().collect();
                        signature_from(&lines, s.location.lines.start.saturating_sub(1) as usize)
                    })
                });
                let (change, old_signature) = match base_def {
                    Some((_, sig)) => (SymbolChange::Modified, Some(sig)),
                    None => (SymbolChange::Added, None),
                };
                let new_arity = new_signature.as_deref().and_then(|sig| signature_arity(sig, &s.name));
                let old_arity = old_signature.as_deref().and_then(|sig| signature_arity(sig, &s.name));
                out.changed_symbols.push(ChangedSymbol {
                    symbol: s.clone(),
                    change,
                    old_signature,
                    new_signature,
                    old_arity,
                    new_arity,
                    anchor_line: s.location.lines.start,
                    dependents: vec![],
                    dependent_edges: vec![],
                });
            }
        }
        // Removed definitions.
        let head_names: BTreeSet<&str> = fc.symbols.iter().map(|s| s.name.as_str()).collect();
        let base_lines: Vec<&str> = fc.base.as_deref().map(|b| b.lines().collect()).unwrap_or_default();
        let removed_old_lines: Vec<u32> = if fc.diff.change == FileChangeKind::Deleted {
            (1..=base_lines.len() as u32).collect()
        } else {
            fc.diff
                .hunks
                .iter()
                .flat_map(|h| h.lines.iter())
                .filter(|l| l.kind == DiffLineKind::Removed)
                .filter_map(|l| l.old_line)
                .collect()
        };
        for old in removed_old_lines {
            let Some(line) = base_lines.get(old as usize - 1) else { continue };
            let Some((name, exported)) = definition_on_line(line, fc.language) else { continue };
            if head_names.contains(name.as_str()) {
                continue;
            }
            if let Some(h) = fc.head.as_deref() {
                if find_definition(h, &name, fc.language).is_some() {
                    continue;
                }
            }
            let sig = signature_from(&base_lines, old as usize - 1);
            let old_arity = signature_arity(&sig, &name);
            out.changed_symbols.push(ChangedSymbol {
                symbol: Symbol {
                    id: format!("{}::{}", fc.path, name),
                    name: name.clone(),
                    qualified_name: name.clone(),
                    kind: SymbolKind::Function,
                    language: fc.language,
                    location: CodeLocation { path: fc.path.clone(), lines: LineRange::single(old) },
                    signature: Some(sig.clone()),
                    doc: None,
                    parent: None,
                    exported,
                },
                change: SymbolChange::Removed,
                old_signature: Some(sig),
                new_signature: None,
                old_arity,
                new_arity: None,
                anchor_line: if fc.diff.change == FileChangeKind::Deleted { 1 } else { anchor_for_old_line(&fc.diff, old) },
                dependents: vec![],
                dependent_edges: vec![],
            });
        }
    }

    for cs in out.changed_symbols.iter_mut() {
        if cs.change == SymbolChange::Modified && cs.is_callable() {
            if let Ok(imp) = ctx.dependents(&cs.symbol.id, dependents_depth).await {
                cs.dependents = imp.dependents;
                cs.dependent_edges = imp.paths;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn definitions_by_language() {
        assert_eq!(definition_on_line("pub async fn get(&self) -> u8 {", Language::Rust), Some(("get".into(), true)));
        assert_eq!(definition_on_line("fn helper() {}", Language::Rust), Some(("helper".into(), false)));
        assert_eq!(definition_on_line("    def _priv(self):", Language::Python), Some(("_priv".into(), false)));
        assert_eq!(definition_on_line("export async function load(id) {", Language::TypeScript), Some(("load".into(), true)));
        assert_eq!(definition_on_line("export const save = async (a, b) => {", Language::TypeScript), Some(("save".into(), true)));
        assert_eq!(definition_on_line("func (s *Server) Handle(w http.ResponseWriter) {", Language::Go), Some(("Handle".into(), true)));
        assert_eq!(definition_on_line("  public static int add(int a, int b) {", Language::Java), Some(("add".into(), true)));
        assert_eq!(definition_on_line("const x = 5;", Language::JavaScript), None);
    }
}
