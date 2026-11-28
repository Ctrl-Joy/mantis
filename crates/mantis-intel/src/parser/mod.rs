//! Tree-sitter parsing: symbols, imports and call sites for Rust, Python,
//! JavaScript, TypeScript, TSX, Go and Java.
//!
//! Everything here is synchronous and CPU-bound (safe to run inside
//! `spawn_blocking` / rayon). Malformed input never panics: tree-sitter always
//! produces a tree, and `ERROR` / `MISSING` nodes are counted in
//! `ParsedFile::parse_errors`.

mod rules;

use mantis_core::{content_hash, CallSite, CodeLocation, ImportRef, Language, LineRange, ParsedFile, Symbol, SymbolKind};
use std::collections::HashMap;
use tree_sitter::{Node, Parser};

/// Recursion bound for the AST walk; deeper subtrees (pathological generated
/// code) are not inspected for symbols.
const MAX_DEPTH: usize = 384;
const MAX_SIGNATURE: usize = 400;
const MAX_DOC: usize = 2000;

pub(crate) fn ts_language(lang: Language) -> Option<tree_sitter::Language> {
    Some(match lang {
        Language::Rust => tree_sitter_rust::LANGUAGE.into(),
        Language::Python => tree_sitter_python::LANGUAGE.into(),
        Language::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        Language::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Language::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        Language::Go => tree_sitter_go::LANGUAGE.into(),
        Language::Java => tree_sitter_java::LANGUAGE.into(),
        Language::Unknown => return None,
    })
}

/// Parse one file. Unknown languages yield a `ParsedFile` with hash and line
/// count but no symbols.
pub fn parse_file(path: &str, source: &str) -> ParsedFile {
    let language = Language::from_path(path);
    let mut out = ParsedFile {
        path: path.to_string(),
        language,
        content_hash: content_hash(source.as_bytes()),
        line_count: line_count(source),
        symbols: Vec::new(),
        imports: Vec::new(),
        calls: Vec::new(),
        parse_errors: 0,
    };
    let Some(ts_lang) = ts_language(language) else { return out };
    let mut parser = Parser::new();
    if parser.set_language(&ts_lang).is_err() {
        out.parse_errors = 1;
        return out;
    }
    let Some(tree) = parser.parse(source, None) else {
        out.parse_errors = 1;
        return out;
    };
    let root = tree.root_node();
    out.parse_errors = count_errors(root);

    let mut ex = Extractor {
        path,
        src: source,
        lang: language,
        symbols: Vec::new(),
        imports: Vec::new(),
        calls: Vec::new(),
        scopes: Vec::new(),
        used_ids: HashMap::new(),
    };
    ex.walk(root, 0);
    ex.finish();
    out.symbols = ex.symbols;
    out.imports = ex.imports;
    out.calls = ex.calls;
    out
}

pub(crate) fn line_count(source: &str) -> u32 {
    source.lines().count() as u32
}

fn count_errors(root: Node<'_>) -> u32 {
    let mut count = 0u32;
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        if node.is_error() || node.is_missing() {
            count = count.saturating_add(1);
        }
        // Only descend into subtrees that contain errors.
        if node.has_error() && cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return count;
            }
        }
    }
}

/// A definition recognised by the language rules.
pub(crate) struct Def<'t> {
    pub kind: SymbolKind,
    pub name: String,
    /// Node whose range is the symbol's location (includes decorators / `export`).
    pub outer: Node<'t>,
    /// Node the definition is spelled by (used for signature start).
    pub decl: Node<'t>,
    pub body: Option<Node<'t>>,
    pub exported: bool,
    /// Qualified-name prefix used for children instead of `name` (Rust impls).
    pub child_qual: Option<String>,
    /// Qualified-name prefix override for this symbol (Go methods: receiver type).
    pub qual_prefix: Option<String>,
    /// Whether children are walked inside this symbol's scope.
    pub scoped: bool,
}

pub(crate) struct Scope {
    pub id: String,
    pub qual: String,
    pub kind: SymbolKind,
    pub exported: bool,
    pub is_trait_impl: bool,
}

pub(crate) struct Extractor<'s> {
    pub path: &'s str,
    pub src: &'s str,
    pub lang: Language,
    pub symbols: Vec<Symbol>,
    pub imports: Vec<ImportRef>,
    pub calls: Vec<CallSite>,
    pub scopes: Vec<Scope>,
    used_ids: HashMap<String, u32>,
}

pub(crate) fn start_line(n: Node<'_>) -> u32 {
    n.start_position().row as u32 + 1
}

pub(crate) fn end_line(n: Node<'_>) -> u32 {
    let end = n.end_position();
    let start = n.start_position();
    let row = if end.column == 0 && end.row > start.row { end.row - 1 } else { end.row };
    row as u32 + 1
}

impl<'s> Extractor<'s> {
    pub fn text(&self, n: Node<'_>) -> &'s str {
        self.src.get(n.byte_range()).unwrap_or("")
    }

    pub fn field_text(&self, n: Node<'_>, field: &str) -> Option<&'s str> {
        n.child_by_field_name(field).map(|c| self.text(c))
    }

    pub fn in_container(&self) -> Option<&Scope> {
        self.scopes.last().filter(|s| {
            matches!(
                s.kind,
                SymbolKind::Class | SymbolKind::Struct | SymbolKind::Enum | SymbolKind::Interface | SymbolKind::Trait | SymbolKind::Impl
            )
        })
    }

    pub fn at_top_level(&self) -> bool {
        self.scopes.iter().all(|s| s.kind == SymbolKind::Module)
    }

    fn walk(&mut self, node: Node<'_>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        rules::collect_import(self, node);
        if let Some(callee) = rules::callee(self, node) {
            if !callee.is_empty() {
                let caller = self.scopes.last().map(|s| s.id.clone());
                self.calls.push(CallSite { callee_name: callee, caller, line: start_line(node) });
            }
        }
        let defs = rules::classify(self, node);
        let mut pushed = false;
        for def in defs {
            let scoped = def.scoped;
            let scope = self.add_symbol(def);
            if scoped && !pushed {
                self.scopes.push(scope);
                pushed = true;
            }
        }
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.walk(child, depth + 1);
        }
        if pushed {
            self.scopes.pop();
        }
    }

    fn add_symbol(&mut self, def: Def<'_>) -> Scope {
        let parent = self.scopes.last();
        let prefix = match (&def.qual_prefix, parent) {
            (Some(p), _) => Some(p.clone()),
            (None, Some(s)) => Some(s.qual.clone()),
            (None, None) => None,
        };
        let qualified_name = match &prefix {
            Some(p) if !p.is_empty() => format!("{p}::{}", def.name),
            _ => def.name.clone(),
        };
        let base_id = format!("{}::{}", self.path, qualified_name);
        let n = self.used_ids.entry(base_id.clone()).or_insert(0);
        *n += 1;
        let id = if *n == 1 { base_id } else { format!("{base_id}#{n}") };
        let parent_id = if def.qual_prefix.is_some() { None } else { parent.map(|s| s.id.clone()) };
        let child_qual = match &def.child_qual {
            Some(c) => match &prefix {
                Some(p) if !p.is_empty() => format!("{p}::{c}"),
                _ => c.clone(),
            },
            None => qualified_name.clone(),
        };
        let is_trait_impl = def.kind == SymbolKind::Impl && def.decl.child_by_field_name("trait").is_some();
        let signature = self.signature(&def);
        let doc = rules::doc_for(self, &def);
        self.symbols.push(Symbol {
            id: id.clone(),
            name: def.name.clone(),
            qualified_name,
            kind: def.kind,
            language: self.lang,
            location: CodeLocation {
                path: self.path.to_string(),
                lines: LineRange::new(start_line(def.outer), end_line(def.outer)),
            },
            signature,
            doc,
            parent: parent_id,
            exported: def.exported,
        });
        Scope { id, qual: child_qual, kind: def.kind, exported: def.exported, is_trait_impl }
    }

    fn signature(&self, def: &Def<'_>) -> Option<String> {
        let start = def.decl.start_byte();
        let raw = match def.body {
            Some(b) if b.start_byte() > start => self.src.get(start..b.start_byte()).unwrap_or(""),
            _ => {
                let t = self.text(def.decl);
                t.lines().next().unwrap_or("")
            }
        };
        let mut sig = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        while sig.ends_with(['{', ':', ';', '=']) || sig.ends_with("=>") {
            if sig.ends_with("=>") {
                sig.truncate(sig.len() - 2);
            } else {
                sig.pop();
            }
            sig = sig.trim_end().to_string();
        }
        if sig.is_empty() {
            return None;
        }
        if sig.len() > MAX_SIGNATURE {
            let mut cut = MAX_SIGNATURE;
            while !sig.is_char_boundary(cut) {
                cut -= 1;
            }
            sig.truncate(cut);
            sig.push('…');
        }
        Some(sig)
    }

    fn finish(&mut self) {
        // Go methods are declared outside their receiver type: attach them to
        // the type symbol when it is defined in this file.
        if self.lang == Language::Go {
            let types: HashMap<String, String> = self
                .symbols
                .iter()
                .filter(|s| matches!(s.kind, SymbolKind::Struct | SymbolKind::Interface | SymbolKind::TypeAlias))
                .map(|s| (s.qualified_name.clone(), s.id.clone()))
                .collect();
            for s in &mut self.symbols {
                if s.kind == SymbolKind::Method && s.parent.is_none() {
                    if let Some((recv, _)) = s.qualified_name.rsplit_once("::") {
                        s.parent = types.get(recv).cloned();
                    }
                }
            }
        }
        for s in &mut self.symbols {
            if let Some(d) = &mut s.doc {
                if d.len() > MAX_DOC {
                    let mut cut = MAX_DOC;
                    while !d.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    d.truncate(cut);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
