//! In-memory code graph (petgraph) over files and symbols.
//!
//! Nodes are files and symbols; edges follow `mantis_core::EdgeKind`:
//! `Contains` (file -> top-level symbol, parent -> child symbol),
//! `Imports` (file -> file), `Calls` (symbol -> symbol, name-resolved).
//! Call resolution is heuristic and scoped: same file, then files imported by
//! the caller's file, then a unique repository-wide name. An edge is marked
//! `resolved` only when exactly one candidate matched at that scope.

use mantis_core::{CodeLocation, Edge, EdgeKind, ImpactedSymbol, Language, LineRange, ParsedFile, Symbol, SymbolKind};
use petgraph::algo::tarjan_scc;
use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::visit::EdgeRef;
use petgraph::Direction;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// Ambiguous calls fan out to at most this many unresolved candidate edges.
const MAX_AMBIGUOUS_TARGETS: usize = 3;

/// Method names so common (std/collections/framework APIs) that a
/// repository-wide unique match is almost always a false positive.
const GENERIC_NAMES: &[&str] = &[
    "new",
    "default",
    "get",
    "set",
    "len",
    "is_empty",
    "push",
    "pop",
    "insert",
    "remove",
    "contains",
    "clone",
    "map",
    "from",
    "into",
    "to_string",
    "to_owned",
    "iter",
    "into_iter",
    "collect",
    "unwrap",
    "expect",
    "ok",
    "err",
    "fmt",
    "write",
    "read",
    "open",
    "close",
    "join",
    "split",
    "parse",
    "send",
    "recv",
    "run",
    "start",
    "stop",
    "init",
    "update",
    "delete",
    "add",
    "append",
    "extend",
    "keys",
    "values",
    "items",
    "format",
    "print",
    "println",
    "log",
    "toString",
    "then",
    "catch",
    "forEach",
    "filter",
    "reduce",
    "find",
    "some",
    "every",
    "slice",
    "concat",
    "apply",
    "call",
    "bind",
    "equals",
    "hashCode",
    "size",
    "put",
    "Println",
    "Printf",
    "Sprintf",
    "Errorf",
    "New",
    "Close",
    "Error",
    "String",
    "main",
    "test",
    "setUp",
    "tearDown",
    "__init__",
    "__str__",
    "__repr__",
    "super",
];

#[derive(Debug, Clone, PartialEq)]
pub enum GraphNode {
    File(String),
    Symbol(Symbol),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GraphStats {
    pub files: usize,
    pub symbols: usize,
    pub edges: usize,
    pub contains_edges: usize,
    pub import_edges: usize,
    pub call_edges: usize,
    pub resolved_calls: usize,
    pub unresolved_calls: usize,
    /// Call sites whose callee matched no repository symbol (external APIs).
    pub external_calls: usize,
    pub import_cycles: usize,
}

#[derive(Debug, Clone, Default)]
pub struct CodeGraph {
    graph: DiGraph<GraphNode, usize>,
    edges: Vec<Edge>,
    files: BTreeMap<String, ParsedFile>,
    file_nodes: HashMap<String, NodeIndex>,
    symbol_nodes: HashMap<String, NodeIndex>,
    by_name: HashMap<String, Vec<String>>,
    external_calls: usize,
}

fn lang_family(l: Language) -> u8 {
    match l {
        Language::JavaScript | Language::TypeScript | Language::Tsx => 1,
        Language::Rust => 2,
        Language::Python => 3,
        Language::Go => 4,
        Language::Java => 5,
        Language::Unknown => 0,
    }
}

fn callable(kind: SymbolKind) -> bool {
    matches!(kind, SymbolKind::Function | SymbolKind::Method | SymbolKind::Class | SymbolKind::Struct)
}

impl CodeGraph {
    pub fn build(files: &[ParsedFile]) -> CodeGraph {
        Self::from_map(files.iter().map(|f| (f.path.clone(), f.clone())).collect())
    }

    /// A new graph with `changed` files replacing (or adding to) this graph's
    /// files and `removed` paths dropped. Used to build the PR-head graph.
    pub fn overlay(&self, changed: &[ParsedFile], removed: &[String]) -> CodeGraph {
        let mut files = self.files.clone();
        for r in removed {
            files.remove(r);
        }
        for f in changed {
            files.insert(f.path.clone(), f.clone());
        }
        Self::from_map(files)
    }

    /// Equivalent to `CodeGraph::build(base).overlay(changed, removed)` but
    /// builds the graph once.
    pub fn build_overlay(base: &[ParsedFile], changed: &[ParsedFile], removed: &[String]) -> CodeGraph {
        let mut files: BTreeMap<String, ParsedFile> = base.iter().map(|f| (f.path.clone(), f.clone())).collect();
        for r in removed {
            files.remove(r);
        }
        for f in changed {
            files.insert(f.path.clone(), f.clone());
        }
        Self::from_map(files)
    }

    fn from_map(files: BTreeMap<String, ParsedFile>) -> CodeGraph {
        let mut g = CodeGraph { files, ..Default::default() };
        let files = std::mem::take(&mut g.files);

        for (path, f) in &files {
            let idx = g.graph.add_node(GraphNode::File(path.clone()));
            g.file_nodes.insert(path.clone(), idx);
            for s in &f.symbols {
                if g.symbol_nodes.contains_key(&s.id) {
                    continue;
                }
                let si = g.graph.add_node(GraphNode::Symbol(s.clone()));
                g.symbol_nodes.insert(s.id.clone(), si);
                g.by_name.entry(s.name.clone()).or_default().push(s.id.clone());
            }
        }

        // Contains
        for (path, f) in &files {
            for s in &f.symbols {
                let from = match &s.parent {
                    Some(p) if g.symbol_nodes.contains_key(p) => p.clone(),
                    _ => path.clone(),
                };
                let site = Some(s.location.clone());
                g.add_edge(Edge { from, to: s.id.clone(), kind: EdgeKind::Contains, site, resolved: true });
            }
        }

        // Imports
        for (path, f) in &files {
            let mut seen = HashSet::new();
            for imp in &f.imports {
                let Some(to) = imp.resolved_path.as_ref().filter(|t| g.file_nodes.contains_key(*t) && *t != path) else { continue };
                if !seen.insert(to.clone()) {
                    continue;
                }
                let site = Some(CodeLocation { path: path.clone(), lines: LineRange::single(imp.line) });
                g.add_edge(Edge { from: path.clone(), to: to.clone(), kind: EdgeKind::Imports, site, resolved: true });
            }
        }

        // Calls
        for (path, f) in &files {
            let imported: HashSet<&str> = f.imports.iter().filter_map(|i| i.resolved_path.as_deref()).collect();
            let mut seen: HashSet<(String, String)> = HashSet::new();
            for call in &f.calls {
                let Some(caller_id) = call.caller.as_ref().filter(|c| g.symbol_nodes.contains_key(*c)) else { continue };
                let caller = match g.symbol(caller_id) {
                    Some(s) => s.clone(),
                    None => continue,
                };
                let (targets, resolved) = g.resolve_call(&call.callee_name, &caller, path, &imported);
                if targets.is_empty() {
                    g.external_calls += 1;
                }
                for t in targets {
                    if !seen.insert((caller_id.clone(), t.clone())) {
                        continue;
                    }
                    let site = Some(CodeLocation { path: path.clone(), lines: LineRange::single(call.line) });
                    g.add_edge(Edge { from: caller_id.clone(), to: t, kind: EdgeKind::Calls, site, resolved });
                }
            }
        }

        g.files = files;
        g
    }

    fn resolve_call(&self, name: &str, caller: &Symbol, file: &str, imported: &HashSet<&str>) -> (Vec<String>, bool) {
        let fam = lang_family(caller.language);
        let cands: Vec<&Symbol> = self
            .by_name
            .get(name)
            .into_iter()
            .flatten()
            .filter_map(|id| self.symbol(id))
            .filter(|s| callable(s.kind) && lang_family(s.language) == fam)
            .collect();
        if cands.is_empty() {
            return (vec![], false);
        }
        let pick = |set: Vec<&Symbol>| -> Option<(Vec<String>, bool)> {
            match set.len() {
                0 => None,
                1 => Some((vec![set[0].id.clone()], true)),
                n if n <= MAX_AMBIGUOUS_TARGETS => Some((set.iter().map(|s| s.id.clone()).collect(), false)),
                _ => Some((vec![], false)),
            }
        };
        // 1. same file (prefer a sibling in the same container)
        let same: Vec<&Symbol> = cands.iter().copied().filter(|s| s.location.path == file).collect();
        if !same.is_empty() {
            if same.len() > 1 {
                let siblings: Vec<&Symbol> = same.iter().copied().filter(|s| s.parent.is_some() && s.parent == caller.parent).collect();
                if siblings.len() == 1 {
                    return (vec![siblings[0].id.clone()], true);
                }
            }
            if let Some(r) = pick(same) {
                return r;
            }
        }
        // 2. files imported by the caller's file
        let imp: Vec<&Symbol> = cands.iter().copied().filter(|s| imported.contains(s.location.path.as_str())).collect();
        if let Some(r) = pick(imp) {
            return r;
        }
        // 3. repository-wide
        if GENERIC_NAMES.contains(&name) {
            return (vec![], false);
        }
        if cands.len() == 1 {
            return (vec![cands[0].id.clone()], true);
        }
        pick(cands).map(|(t, _)| (t, false)).unwrap_or_default()
    }

    fn node_for(&self, key: &str) -> Option<NodeIndex> {
        self.symbol_nodes.get(key).or_else(|| self.file_nodes.get(key)).copied()
    }

    fn add_edge(&mut self, e: Edge) {
        let (Some(a), Some(b)) = (self.node_for(&e.from), self.node_for(&e.to)) else { return };
        let i = self.edges.len();
        self.edges.push(e);
        self.graph.add_edge(a, b, i);
    }

    fn node_symbol(&self, n: NodeIndex) -> Option<&Symbol> {
        match self.graph.node_weight(n) {
            Some(GraphNode::Symbol(s)) => Some(s),
            _ => None,
        }
    }

    fn node_file(&self, n: NodeIndex) -> Option<&str> {
        match self.graph.node_weight(n) {
            Some(GraphNode::File(p)) => Some(p),
            _ => None,
        }
    }

    // ------------------------------------------------------------ queries

    pub fn edges(&self) -> Vec<Edge> {
        self.edges.clone()
    }

    pub fn edges_ref(&self) -> &[Edge] {
        &self.edges
    }

    pub fn files(&self) -> impl Iterator<Item = &ParsedFile> {
        self.files.values()
    }

    pub fn file(&self, path: &str) -> Option<&ParsedFile> {
        self.files.get(path)
    }

    pub fn symbol(&self, id: &str) -> Option<&Symbol> {
        self.symbol_nodes.get(id).and_then(|n| self.node_symbol(*n))
    }

    pub fn symbols(&self) -> impl Iterator<Item = &Symbol> {
        self.files.values().flat_map(|f| f.symbols.iter())
    }

    pub fn symbols_in_file(&self, path: &str) -> Vec<&Symbol> {
        self.files.get(path).map(|f| f.symbols.iter().collect()).unwrap_or_default()
    }

    /// Symbols whose simple name equals `name`.
    pub fn find_by_name(&self, name: &str) -> Vec<&Symbol> {
        self.by_name.get(name).into_iter().flatten().filter_map(|id| self.symbol(id)).collect()
    }

    fn descendants(&self, n: NodeIndex) -> Vec<NodeIndex> {
        let mut out = vec![n];
        let mut i = 0;
        while i < out.len() {
            let cur = out[i];
            for e in self.graph.edges_directed(cur, Direction::Outgoing) {
                if self.edges[*e.weight()].kind == EdgeKind::Contains && !out.contains(&e.target()) {
                    out.push(e.target());
                }
            }
            i += 1;
        }
        out
    }

    /// Symbols that call / reference `symbol_id` (or, for containers, any of
    /// its members), walking incoming edges up to `depth` hops.
    pub fn dependents(&self, symbol_id: &str, depth: u32) -> Option<ImpactedSymbol> {
        let start = *self.symbol_nodes.get(symbol_id)?;
        let symbol = self.node_symbol(start)?.clone();
        let seeds = self.descendants(start);
        let mut visited: HashSet<NodeIndex> = seeds.iter().copied().collect();
        let mut frontier: VecDeque<(NodeIndex, u32)> = seeds.iter().map(|s| (*s, 0)).collect();
        let mut dependents = Vec::new();
        let mut paths = Vec::new();
        while let Some((n, d)) = frontier.pop_front() {
            if d >= depth {
                continue;
            }
            let mut incoming: Vec<_> = self.graph.edges_directed(n, Direction::Incoming).collect();
            incoming.sort_by(|a, b| self.edges[*a.weight()].from.cmp(&self.edges[*b.weight()].from));
            for e in incoming {
                let edge = &self.edges[*e.weight()];
                if !matches!(edge.kind, EdgeKind::Calls | EdgeKind::References | EdgeKind::Inherits) {
                    continue;
                }
                let src = e.source();
                if seeds.contains(&src) {
                    continue;
                }
                paths.push(edge.clone());
                if visited.insert(src) {
                    if let Some(s) = self.node_symbol(src) {
                        dependents.push(s.clone());
                    }
                    frontier.push_back((src, d + 1));
                }
            }
        }
        Some(ImpactedSymbol { symbol, dependents, paths })
    }

    fn neighbors_by(&self, symbol_id: &str, dir: Direction, kind: EdgeKind) -> Vec<&Symbol> {
        let Some(n) = self.symbol_nodes.get(symbol_id) else { return vec![] };
        let mut out: Vec<&Symbol> = Vec::new();
        for e in self.graph.edges_directed(*n, dir) {
            if self.edges[*e.weight()].kind != kind {
                continue;
            }
            let other = if dir == Direction::Outgoing { e.target() } else { e.source() };
            if let Some(s) = self.node_symbol(other) {
                if !out.iter().any(|o| o.id == s.id) {
                    out.push(s);
                }
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Symbols called by `symbol_id` (one hop).
    pub fn callees(&self, symbol_id: &str) -> Vec<&Symbol> {
        self.neighbors_by(symbol_id, Direction::Outgoing, EdgeKind::Calls)
    }

    /// Symbols calling `symbol_id` (one hop).
    pub fn callers(&self, symbol_id: &str) -> Vec<&Symbol> {
        self.neighbors_by(symbol_id, Direction::Incoming, EdgeKind::Calls)
    }

    fn file_neighbors(&self, path: &str, dir: Direction) -> Vec<String> {
        let Some(n) = self.file_nodes.get(path) else { return vec![] };
        let mut out: Vec<String> = self
            .graph
            .edges_directed(*n, dir)
            .filter(|e| self.edges[*e.weight()].kind == EdgeKind::Imports)
            .filter_map(|e| self.node_file(if dir == Direction::Outgoing { e.target() } else { e.source() }))
            .map(str::to_string)
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// Files that import `path`.
    pub fn importers(&self, path: &str) -> Vec<String> {
        self.file_neighbors(path, Direction::Incoming)
    }

    /// Files imported by `path`.
    pub fn imports_of(&self, path: &str) -> Vec<String> {
        self.file_neighbors(path, Direction::Outgoing)
    }

    /// Number of distinct callers of `symbol_id`.
    pub fn fan_in(&self, symbol_id: &str) -> usize {
        self.callers(symbol_id).len()
    }

    /// The `n` symbols with the highest fan-in (ties broken by id), fan-in > 0 only.
    pub fn top_by_fan_in(&self, n: usize) -> Vec<(&Symbol, usize)> {
        let mut v: Vec<(&Symbol, usize)> = self.symbols().map(|s| (s, self.fan_in(&s.id))).filter(|(_, f)| *f > 0).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.id.cmp(&b.0.id)));
        v.truncate(n);
        v
    }

    /// Strongly connected components (size > 1) of the file import graph,
    /// each sorted, list sorted.
    pub fn import_cycles(&self) -> Vec<Vec<String>> {
        let mut fg: DiGraph<&str, ()> = DiGraph::new();
        let mut idx: HashMap<&str, NodeIndex> = HashMap::new();
        for p in self.files.keys() {
            idx.insert(p.as_str(), fg.add_node(p.as_str()));
        }
        for e in self.edges.iter().filter(|e| e.kind == EdgeKind::Imports) {
            if let (Some(a), Some(b)) = (idx.get(e.from.as_str()), idx.get(e.to.as_str())) {
                fg.add_edge(*a, *b, ());
            }
        }
        let mut cycles: Vec<Vec<String>> = tarjan_scc(&fg)
            .into_iter()
            .filter(|c| c.len() > 1)
            .map(|c| {
                let mut v: Vec<String> = c.into_iter().map(|n| fg[n].to_string()).collect();
                v.sort();
                v
            })
            .collect();
        cycles.sort();
        cycles
    }

    pub fn stats(&self) -> GraphStats {
        let count = |k: EdgeKind| self.edges.iter().filter(|e| e.kind == k).count();
        let calls: Vec<&Edge> = self.edges.iter().filter(|e| e.kind == EdgeKind::Calls).collect();
        GraphStats {
            files: self.file_nodes.len(),
            symbols: self.symbol_nodes.len(),
            edges: self.edges.len(),
            contains_edges: count(EdgeKind::Contains),
            import_edges: count(EdgeKind::Imports),
            call_edges: calls.len(),
            resolved_calls: calls.iter().filter(|e| e.resolved).count(),
            unresolved_calls: calls.iter().filter(|e| !e.resolved).count(),
            external_calls: self.external_calls,
            import_cycles: self.import_cycles().len(),
        }
    }
}

#[cfg(test)]
mod tests;
