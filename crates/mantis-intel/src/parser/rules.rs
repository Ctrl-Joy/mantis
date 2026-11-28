//! Per-language node classification rules.

use super::{start_line, Def, Extractor};
use mantis_core::{ImportRef, Language, SymbolKind};
use tree_sitter::Node;

const MAX_USE_EXPANSION: usize = 64;

fn strip_generics(s: &str) -> &str {
    s.split('<').next().unwrap_or(s).trim()
}

pub(crate) fn unquote(s: &str) -> String {
    s.trim().trim_matches(|c| c == '"' || c == '\'' || c == '`').to_string()
}

fn has_child_kind(n: Node<'_>, kind: &str) -> bool {
    let mut c = n.walk();
    let found = n.children(&mut c).any(|ch| ch.kind() == kind);
    found
}

fn def<'t>(kind: SymbolKind, name: &str, node: Node<'t>, exported: bool) -> Def<'t> {
    Def {
        kind,
        name: name.to_string(),
        outer: node,
        decl: node,
        body: node.child_by_field_name("body"),
        exported,
        child_qual: None,
        qual_prefix: None,
        scoped: true,
    }
}

/// Recognise symbol definitions at `node`.
pub(crate) fn classify<'t>(ex: &Extractor<'_>, node: Node<'t>) -> Vec<Def<'t>> {
    match ex.lang {
        Language::Rust => rust(ex, node).into_iter().collect(),
        Language::Python => python(ex, node).into_iter().collect(),
        Language::JavaScript | Language::TypeScript | Language::Tsx => js(ex, node).into_iter().collect(),
        Language::Go => go(ex, node),
        Language::Java => java(ex, node),
        Language::Unknown => Vec::new(),
    }
}

// ---------------------------------------------------------------- Rust

fn rust<'t>(ex: &Extractor<'_>, node: Node<'t>) -> Option<Def<'t>> {
    let pub_ = has_child_kind(node, "visibility_modifier");
    let name = || ex.field_text(node, "name");
    let d = match node.kind() {
        "function_item" | "function_signature_item" => {
            let parent = ex.in_container();
            let kind = if parent.is_some() { SymbolKind::Method } else { SymbolKind::Function };
            let exported = pub_
                || parent.is_some_and(|p| (p.kind == SymbolKind::Trait && p.exported) || (p.kind == SymbolKind::Impl && p.is_trait_impl));
            def(kind, name()?, node, exported)
        }
        "struct_item" | "union_item" => def(SymbolKind::Struct, name()?, node, pub_),
        "enum_item" => def(SymbolKind::Enum, name()?, node, pub_),
        "trait_item" => def(SymbolKind::Trait, name()?, node, pub_),
        "const_item" | "static_item" => {
            let mut d = def(SymbolKind::Constant, name()?, node, pub_);
            d.body = node.child_by_field_name("value");
            d.scoped = false;
            d
        }
        "type_item" => {
            let mut d = def(SymbolKind::TypeAlias, name()?, node, pub_);
            d.scoped = false;
            d
        }
        "mod_item" => {
            // `mod foo;` is an import, handled in collect_import.
            node.child_by_field_name("body")?;
            def(SymbolKind::Module, name()?, node, pub_)
        }
        "impl_item" => {
            let ty = strip_generics(ex.field_text(node, "type")?).to_string();
            let label = match ex.field_text(node, "trait") {
                Some(t) => format!("impl {} for {ty}", strip_generics(t)),
                None => format!("impl {ty}"),
            };
            let mut d = def(SymbolKind::Impl, &label, node, false);
            d.child_qual = Some(ty);
            d
        }
        _ => return None,
    };
    Some(d)
}

// ---------------------------------------------------------------- Python

fn is_upper_const(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn py_public(name: &str) -> bool {
    !name.starts_with('_') || (name.starts_with("__") && name.ends_with("__") && name.len() > 4)
}

fn python<'t>(ex: &Extractor<'_>, node: Node<'t>) -> Option<Def<'t>> {
    let outer = |n: Node<'t>| match n.parent() {
        Some(p) if p.kind() == "decorated_definition" => p,
        _ => n,
    };
    let parent_public = ex.scopes.iter().all(|s| s.exported && s.kind != SymbolKind::Function && s.kind != SymbolKind::Method);
    match node.kind() {
        "function_definition" => {
            let name = ex.field_text(node, "name")?;
            let kind = if ex.in_container().is_some() { SymbolKind::Method } else { SymbolKind::Function };
            let mut d = def(kind, name, node, parent_public && py_public(name));
            d.outer = outer(node);
            Some(d)
        }
        "class_definition" => {
            let name = ex.field_text(node, "name")?;
            let mut d = def(SymbolKind::Class, name, node, parent_public && py_public(name));
            d.outer = outer(node);
            Some(d)
        }
        "assignment" if ex.scopes.is_empty() || ex.in_container().is_some() => {
            // Module- or class-level UPPER_CASE assignment.
            let stmt = node.parent().filter(|p| p.kind() == "expression_statement")?;
            let left = node.child_by_field_name("left").filter(|l| l.kind() == "identifier")?;
            let name = ex.text(left);
            if !is_upper_const(name) {
                return None;
            }
            let mut d = def(SymbolKind::Constant, name, node, parent_public);
            d.outer = stmt;
            d.body = node.child_by_field_name("right");
            d.scoped = false;
            Some(d)
        }
        _ => None,
    }
}

// ---------------------------------------------------------------- JS / TS

fn js_exported(node: Node<'_>) -> bool {
    let mut cur = node.parent();
    for _ in 0..2 {
        match cur {
            Some(p) if p.kind() == "export_statement" => return true,
            Some(p) if matches!(p.kind(), "lexical_declaration" | "variable_declaration") => cur = p.parent(),
            _ => return false,
        }
    }
    false
}

fn js_outer(node: Node<'_>) -> Node<'_> {
    match node.parent() {
        Some(p) if p.kind() == "export_statement" => p,
        _ => node,
    }
}

fn js<'t>(ex: &Extractor<'_>, node: Node<'t>) -> Option<Def<'t>> {
    let name = || ex.field_text(node, "name");
    let top = ex.at_top_level();
    let mut d = match node.kind() {
        "function_declaration" | "generator_function_declaration" | "function_signature" => {
            let n = name().unwrap_or("default");
            def(SymbolKind::Function, n, node, js_exported(node))
        }
        "class_declaration" | "abstract_class_declaration" => {
            def(SymbolKind::Class, name()?, node, js_exported(node))
        }
        "interface_declaration" => def(SymbolKind::Interface, name()?, node, js_exported(node)),
        "enum_declaration" => def(SymbolKind::Enum, name()?, node, js_exported(node)),
        "type_alias_declaration" => {
            let mut d = def(SymbolKind::TypeAlias, name()?, node, js_exported(node));
            d.body = node.child_by_field_name("value");
            d.scoped = false;
            d
        }
        "internal_module" | "module" => def(SymbolKind::Module, name()?, node, js_exported(node)),
        "method_definition" | "method_signature" | "abstract_method_signature" => {
            let n = name()?;
            let parent = ex.in_container();
            let private = n.starts_with('#')
                || ex.text(node).starts_with("private")
                || {
                    let mut c = node.walk();
                    let p = node.children(&mut c).any(|ch| ch.kind() == "accessibility_modifier" && ex.text(ch) != "public");
                    p
                };
            let exported = parent.is_some_and(|p| p.exported) && !private;
            def(SymbolKind::Method, n, node, exported)
        }
        "variable_declarator" => {
            let decl = node.parent()?;
            if !matches!(decl.kind(), "lexical_declaration" | "variable_declaration") {
                return None;
            }
            let name_node = node.child_by_field_name("name").filter(|n| n.kind() == "identifier")?;
            let n = ex.text(name_node);
            let value = node.child_by_field_name("value");
            let exported = js_exported(node);
            let single = decl.named_child_count() == 1;
            match value.map(|v| v.kind()) {
                Some("arrow_function" | "function_expression" | "function" | "generator_function") => {
                    let v = value?;
                    let mut d = def(SymbolKind::Function, n, node, exported);
                    d.body = v.child_by_field_name("body");
                    if single {
                        d.decl = decl;
                        d.outer = js_outer(decl);
                    }
                    d
                }
                Some("class") => {
                    let v = value?;
                    let mut d = def(SymbolKind::Class, n, node, exported);
                    d.body = v.child_by_field_name("body");
                    d
                }
                Some("call_expression") if value.and_then(|v| v.child_by_field_name("function")).is_some_and(|f| ex.text(f) == "require") => {
                    return None
                }
                _ if top && ex.text(decl).starts_with("const") => {
                    let mut d = def(SymbolKind::Constant, n, node, exported);
                    d.body = value;
                    d.scoped = false;
                    if single {
                        d.decl = decl;
                        d.outer = js_outer(decl);
                    }
                    d
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    if d.outer == node {
        d.outer = js_outer(node);
    }
    Some(d)
}

// ---------------------------------------------------------------- Go

fn go_exported(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_uppercase())
}

fn go<'t>(ex: &Extractor<'_>, node: Node<'t>) -> Vec<Def<'t>> {
    match node.kind() {
        "function_declaration" => ex
            .field_text(node, "name")
            .map(|n| vec![def(SymbolKind::Function, n, node, go_exported(n))])
            .unwrap_or_default(),
        "method_declaration" => {
            let Some(n) = ex.field_text(node, "name") else { return vec![] };
            let mut d = def(SymbolKind::Method, n, node, go_exported(n));
            if let Some(recv) = node.child_by_field_name("receiver").and_then(|r| go_receiver_type(ex, r)) {
                d.qual_prefix = Some(recv);
            }
            vec![d]
        }
        "type_spec" | "type_alias" => {
            let Some(n) = ex.field_text(node, "name") else { return vec![] };
            let kind = match node.child_by_field_name("type").map(|t| t.kind()) {
                Some("struct_type") => SymbolKind::Struct,
                Some("interface_type") => SymbolKind::Interface,
                _ => SymbolKind::TypeAlias,
            };
            let mut d = def(kind, n, node, go_exported(n));
            d.body = node.child_by_field_name("type").filter(|t| matches!(t.kind(), "struct_type" | "interface_type"));
            if let Some(parent) = node.parent().filter(|p| p.kind() == "type_declaration" && p.named_child_count() == 1) {
                d.outer = parent;
                d.decl = parent;
            }
            d.scoped = kind != SymbolKind::TypeAlias;
            vec![d]
        }
        "const_spec" => {
            let mut out = Vec::new();
            let mut c = node.walk();
            for name in node.children_by_field_name("name", &mut c) {
                let n = ex.text(name);
                let mut d = def(SymbolKind::Constant, n, node, go_exported(n));
                d.body = node.child_by_field_name("value");
                d.scoped = false;
                if let Some(parent) = node.parent().filter(|p| p.kind() == "const_declaration" && p.named_child_count() == 1) {
                    d.outer = parent;
                }
                out.push(d);
            }
            out
        }
        _ => Vec::new(),
    }
}

fn go_receiver_type(ex: &Extractor<'_>, recv: Node<'_>) -> Option<String> {
    let param = recv.named_child(0)?;
    let mut ty = param.child_by_field_name("type")?;
    loop {
        match ty.kind() {
            "pointer_type" => ty = ty.named_child(0)?,
            "generic_type" => ty = ty.child_by_field_name("type")?,
            _ => break,
        }
    }
    Some(strip_generics(ex.text(ty)).to_string())
}

// ---------------------------------------------------------------- Java

fn java_modifiers<'s>(ex: &Extractor<'s>, node: Node<'_>) -> &'s str {
    let mut c = node.walk();
    let m = node.children(&mut c).find(|ch| ch.kind() == "modifiers").map(|m| ex.text(m)).unwrap_or("");
    m
}

fn java<'t>(ex: &Extractor<'_>, node: Node<'t>) -> Vec<Def<'t>> {
    let in_interface = ex.scopes.last().is_some_and(|s| s.kind == SymbolKind::Interface);
    let public = |n: Node<'_>| {
        let m = java_modifiers(ex, n);
        m.split_whitespace().any(|w| w == "public") || (in_interface && !m.contains("private"))
    };
    let name = || ex.field_text(node, "name");
    let kind = match node.kind() {
        "class_declaration" | "record_declaration" => SymbolKind::Class,
        "interface_declaration" | "annotation_type_declaration" => SymbolKind::Interface,
        "enum_declaration" => SymbolKind::Enum,
        "method_declaration" | "constructor_declaration" | "compact_constructor_declaration" => SymbolKind::Method,
        "field_declaration" | "constant_declaration" => {
            let m = java_modifiers(ex, node);
            let is_const = node.kind() == "constant_declaration" || (m.contains("static") && m.contains("final"));
            if !is_const {
                return vec![];
            }
            let exported = public(node);
            let mut out = Vec::new();
            let mut c = node.walk();
            for decl in node.children_by_field_name("declarator", &mut c) {
                if let Some(n) = ex.field_text(decl, "name") {
                    let mut d = def(SymbolKind::Constant, n, node, exported);
                    d.body = decl.child_by_field_name("value");
                    d.scoped = false;
                    out.push(d);
                }
            }
            return out;
        }
        _ => return vec![],
    };
    let Some(n) = name() else { return vec![] };
    vec![def(kind, n, node, public(node))]
}

// ---------------------------------------------------------------- calls

fn last_ident<'s>(ex: &Extractor<'s>, n: Node<'_>) -> Option<&'s str> {
    match n.kind() {
        "identifier" | "type_identifier" | "field_identifier" | "property_identifier" | "private_property_identifier"
        | "package_identifier" => Some(ex.text(n)),
        "scoped_identifier" | "scoped_type_identifier" => n
            .child_by_field_name("name")
            .or_else(|| n.named_child(n.named_child_count().saturating_sub(1)))
            .and_then(|c| last_ident(ex, c)),
        "field_expression" => n.child_by_field_name("field").and_then(|c| last_ident(ex, c)),
        "member_expression" => n.child_by_field_name("property").and_then(|c| last_ident(ex, c)),
        "selector_expression" => n.child_by_field_name("field").and_then(|c| last_ident(ex, c)),
        "attribute" => n.child_by_field_name("attribute").and_then(|c| last_ident(ex, c)),
        "generic_function" => n.child_by_field_name("function").and_then(|c| last_ident(ex, c)),
        "generic_type" => n.named_child(0).and_then(|c| last_ident(ex, c)),
        "type_instantiation_expression" => n.named_child(0).and_then(|c| last_ident(ex, c)),
        "parenthesized_expression" | "await_expression" | "non_null_expression" => n.named_child(0).and_then(|c| last_ident(ex, c)),
        _ => None,
    }
}

/// Callee simple name if `node` is a call site.
pub(crate) fn callee(ex: &Extractor<'_>, node: Node<'_>) -> Option<String> {
    let target = match (ex.lang, node.kind()) {
        (Language::Rust | Language::Go, "call_expression") => node.child_by_field_name("function")?,
        (Language::Python, "call") => node.child_by_field_name("function")?,
        (Language::JavaScript | Language::TypeScript | Language::Tsx, "call_expression") => {
            let f = node.child_by_field_name("function")?;
            if f.kind() == "import" || ex.text(f) == "require" {
                return None;
            }
            f
        }
        (Language::JavaScript | Language::TypeScript | Language::Tsx, "new_expression") => node.child_by_field_name("constructor")?,
        (Language::Java, "method_invocation") => node.child_by_field_name("name")?,
        (Language::Java, "object_creation_expression") => node.child_by_field_name("type")?,
        _ => return None,
    };
    last_ident(ex, target).map(str::to_string)
}

// ---------------------------------------------------------------- imports

fn push_import(ex: &mut Extractor<'_>, raw: String, line: u32) {
    let raw = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if !raw.is_empty() {
        ex.imports.push(ImportRef { raw, line, resolved_path: None });
    }
}

fn expand_rust_use(ex: &Extractor<'_>, n: Node<'_>, prefix: &str, out: &mut Vec<String>) {
    if out.len() >= MAX_USE_EXPANSION {
        return;
    }
    let join = |p: &str, s: &str| if p.is_empty() { s.to_string() } else { format!("{p}::{s}") };
    match n.kind() {
        "scoped_use_list" => {
            let path = n.child_by_field_name("path").map(|p| ex.text(p)).unwrap_or("");
            let base = join(prefix, path);
            if let Some(list) = n.child_by_field_name("list") {
                expand_rust_use(ex, list, &base, out);
            }
        }
        "use_list" => {
            let mut c = n.walk();
            for child in n.named_children(&mut c) {
                expand_rust_use(ex, child, prefix, out);
            }
        }
        "use_as_clause" => {
            if let Some(p) = n.child_by_field_name("path") {
                out.push(join(prefix, ex.text(p)));
            }
        }
        "use_wildcard" => {
            let inner = n.named_child(0).map(|c| ex.text(c)).unwrap_or("");
            out.push(join(&join(prefix, inner), "*").replace("::::", "::"));
        }
        "self" => out.push(if prefix.is_empty() { "self".into() } else { prefix.to_string() }),
        "line_comment" | "block_comment" => {}
        _ => out.push(join(prefix, ex.text(n))),
    }
}

pub(crate) fn collect_import(ex: &mut Extractor<'_>, node: Node<'_>) {
    let line = start_line(node);
    match (ex.lang, node.kind()) {
        (Language::Rust, "use_declaration") => {
            if let Some(arg) = node.child_by_field_name("argument") {
                let mut out = Vec::new();
                expand_rust_use(ex, arg, "", &mut out);
                for raw in out {
                    push_import(ex, raw, line);
                }
            }
        }
        (Language::Rust, "mod_item") if node.child_by_field_name("body").is_none() => {
            if let Some(n) = ex.field_text(node, "name") {
                push_import(ex, format!("mod {n}"), line);
            }
        }
        (Language::Rust, "extern_crate_declaration") => {
            if let Some(n) = ex.field_text(node, "name") {
                push_import(ex, n.to_string(), line);
            }
        }
        (Language::Python, "import_statement") => {
            let mut c = node.walk();
            let names: Vec<String> = node
                .children_by_field_name("name", &mut c)
                .map(|n| match n.kind() {
                    "aliased_import" => ex.field_text(n, "name").unwrap_or("").to_string(),
                    _ => ex.text(n).to_string(),
                })
                .collect();
            for n in names {
                push_import(ex, n, line);
            }
        }
        (Language::Python, "import_from_statement") => {
            let Some(module) = ex.field_text(node, "module_name") else { return };
            let module = module.to_string();
            {
                let mut c = node.walk();
                let names: Vec<String> = node
                    .children_by_field_name("name", &mut c)
                    .map(|n| match n.kind() {
                        "aliased_import" => ex.field_text(n, "name").unwrap_or("").to_string(),
                        _ => ex.text(n).to_string(),
                    })
                    .collect();
                let names = if names.is_empty() { "*".to_string() } else { names.join(", ") };
                push_import(ex, format!("from {module} import {names}"), line);
            }
        }
        (Language::JavaScript | Language::TypeScript | Language::Tsx, "import_statement" | "export_statement") => {
            if let Some(src) = node.child_by_field_name("source") {
                push_import(ex, unquote(ex.text(src)), line);
            }
        }
        (Language::JavaScript | Language::TypeScript | Language::Tsx, "call_expression") => {
            let Some(f) = node.child_by_field_name("function") else { return };
            if f.kind() == "import" || ex.text(f) == "require" {
                let arg = node.child_by_field_name("arguments").and_then(|a| a.named_child(0));
                if let Some(a) = arg.filter(|a| a.kind() == "string") {
                    push_import(ex, unquote(ex.text(a)), line);
                }
            }
        }
        (Language::Go, "import_spec") => {
            if let Some(p) = node.child_by_field_name("path") {
                push_import(ex, unquote(ex.text(p)), start_line(p));
            }
        }
        (Language::Java, "import_declaration") => {
            let t = ex.text(node);
            let t = t.trim().trim_start_matches("import").trim().trim_end_matches(';').trim();
            let t = t.strip_prefix("static ").unwrap_or(t);
            push_import(ex, t.replace(' ', ""), line);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- docs

fn clean_comment(text: &str) -> String {
    let t = text.trim();
    let t = t.strip_prefix("/**").or_else(|| t.strip_prefix("/*")).map(|s| s.strip_suffix("*/").unwrap_or(s)).unwrap_or(t);
    t.lines()
        .map(|l| {
            let l = l.trim();
            let l = l.strip_prefix("///").or_else(|| l.strip_prefix("//")).unwrap_or(l);
            let l = l.strip_prefix('*').unwrap_or(l);
            l.strip_prefix(' ').unwrap_or(l).trim_end()
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn python_docstring(ex: &Extractor<'_>, body: Node<'_>) -> Option<String> {
    let first = body.named_child(0)?;
    if first.kind() != "expression_statement" {
        return None;
    }
    let s = first.named_child(0).filter(|s| s.kind() == "string")?;
    let mut c = s.walk();
    let content: String = s.named_children(&mut c).filter(|ch| ch.kind() == "string_content").map(|ch| ex.text(ch)).collect();
    let doc = content.lines().map(str::trim).collect::<Vec<_>>().join("\n").trim().to_string();
    (!doc.is_empty()).then_some(doc)
}

/// Doc comment for a definition: Python docstrings, `///` / `/** */`
/// (Rust/JS/TS/Java) and adjacent `//` comments (Go).
pub(crate) fn doc_for(ex: &Extractor<'_>, d: &Def<'_>) -> Option<String> {
    if ex.lang == Language::Python {
        return d.body.filter(|b| b.kind() == "block").and_then(|b| python_docstring(ex, b));
    }
    let mut parts: Vec<&str> = Vec::new();
    let mut expected_end = d.outer.start_position().row;
    let mut sib = d.outer.prev_sibling();
    while let Some(s) = sib {
        let kind = s.kind();
        if matches!(kind, "attribute_item" | "decorator" | "annotation" | "marker_annotation") {
            expected_end = s.start_position().row;
            sib = s.prev_sibling();
            continue;
        }
        if !matches!(kind, "line_comment" | "block_comment" | "comment") {
            break;
        }
        // Must be adjacent (allow the comment to end on the line before).
        let end_row = s.end_position().row;
        let end_row = if s.end_position().column == 0 { end_row.saturating_sub(1) } else { end_row };
        if end_row + 1 < expected_end {
            break;
        }
        let text = ex.text(s);
        let is_doc = match ex.lang {
            Language::Rust => (text.starts_with("///") && !text.starts_with("////")) || text.starts_with("/**"),
            Language::Go => text.starts_with("//"),
            _ => text.starts_with("/**"),
        };
        if !is_doc {
            break;
        }
        parts.push(text);
        expected_end = s.start_position().row;
        sib = s.prev_sibling();
    }
    if parts.is_empty() {
        return None;
    }
    parts.reverse();
    let doc = parts.iter().map(|p| clean_comment(p)).collect::<Vec<_>>().join("\n").trim().to_string();
    (!doc.is_empty()).then_some(doc)
}
