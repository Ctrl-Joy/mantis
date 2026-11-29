//! `RepoCodeContext`: the indexed base graph overlaid with re-parsed PR-head
//! files, exposed to agents through `mantis_core::CodeContext`.

use super::{fuse_rankings, related::related_tests, search_chunks, SearchBackend};
use crate::code_graph::CodeGraph;
use crate::indexer::{chunk_file, resolve_imports, skip_reason, Chunk, IndexLimits};
use crate::parser::parse_file;
use async_trait::async_trait;
use mantis_core::{
    ChangeSet, CodeContext, DiffLineKind, FileChangeKind, FileDiff, ImpactedSymbol, LineRange, MantisError, ParsedFile, RepoId,
    RepoKnowledge, Result, SearchHit, Symbol, SymbolKind,
};
use mantis_git::GitRepo;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Rank-fusion weight of hits from PR-head content (fresh) relative to backend
/// hits (indexed at base, weight 1). Both lists are fused by rank, so their raw
/// score scales never have to agree.
const OVERLAY_BOOST: f32 = 1.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolChangeKind {
    Added,
    Removed,
    /// Body changed, signature identical.
    Modified,
    /// Signature (or kind) changed: callers may break.
    SignatureChanged,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SymbolChange {
    pub before: Option<Symbol>,
    pub after: Option<Symbol>,
    pub kind: SymbolChangeKind,
}

impl SymbolChange {
    /// Head symbol if present, else the removed base symbol.
    pub fn symbol(&self) -> Option<&Symbol> {
        self.after.as_ref().or(self.before.as_ref())
    }
}

pub struct RepoCodeContext {
    repo_id: RepoId,
    git: Arc<GitRepo>,
    base_sha: String,
    head_sha: String,
    graph: CodeGraph,
    /// Base-side parse of every changed file (keyed by base path).
    base_changed: HashMap<String, ParsedFile>,
    /// Head-side parse of every changed, parseable file.
    head_changed: HashMap<String, ParsedFile>,
    head_sources: HashMap<String, String>,
    overlay_chunks: Vec<Chunk>,
    /// Paths whose backend (base) chunks are stale at head.
    stale: HashSet<String>,
    head_paths: HashSet<String>,
    changes: ChangeSet,
    search: Arc<dyn SearchBackend>,
    knowledge: RepoKnowledge,
}

fn lossy(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

fn symbol_key(s: &Symbol) -> &str {
    s.id.strip_prefix(&s.location.path).and_then(|r| r.strip_prefix("::")).unwrap_or(&s.qualified_name)
}

impl RepoCodeContext {
    /// Build the PR-head view. CPU-bound (re-parses changed files and builds
    /// the graph): call from `spawn_blocking`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        repo_id: RepoId,
        git: Arc<GitRepo>,
        base_sha: String,
        head_sha: String,
        base_files: Vec<ParsedFile>,
        changes: &ChangeSet,
        search: Arc<dyn SearchBackend>,
        knowledge: RepoKnowledge,
    ) -> Result<Self> {
        let limits = IndexLimits::default();
        let head_paths: HashSet<String> = git.list_files(&head_sha)?.into_iter().map(|e| e.path).collect();
        let base_by_path: HashMap<&str, &ParsedFile> = base_files.iter().map(|f| (f.path.as_str(), f)).collect();

        let mut removed: Vec<String> = Vec::new();
        let mut stale: HashSet<String> = HashSet::new();
        let mut head_list: Vec<ParsedFile> = Vec::new();
        let mut head_sources = HashMap::new();
        let mut base_changed = HashMap::new();

        for fd in &changes.files {
            stale.insert(fd.path.clone());
            let base_path = match fd.change {
                FileChangeKind::Added => None,
                FileChangeKind::Renamed => fd.old_path.clone(),
                _ => Some(fd.path.clone()),
            };
            if let Some(bp) = &base_path {
                stale.insert(bp.clone());
                if bp != &fd.path || fd.change == FileChangeKind::Deleted {
                    removed.push(bp.clone());
                }
                // Base parse: from the index when available, else parse now.
                let base_parse = match base_by_path.get(bp.as_str()) {
                    Some(f) => Some((*f).clone()),
                    None if !fd.is_binary && skip_reason(bp).is_none() => git.read_file(&base_sha, bp)?.map(|b| parse_file(bp, &lossy(b))),
                    None => None,
                };
                if let Some(p) = base_parse {
                    base_changed.insert(bp.clone(), p);
                }
            }
            if fd.change == FileChangeKind::Deleted {
                continue;
            }
            if fd.is_binary || skip_reason(&fd.path).is_some() {
                removed.push(fd.path.clone());
                continue;
            }
            let Some(bytes) = git.read_file(&head_sha, &fd.path)? else { continue };
            if bytes.len() as u64 > limits.max_file_bytes {
                removed.push(fd.path.clone());
                continue;
            }
            let source = lossy(bytes);
            head_list.push(parse_file(&fd.path, &source));
            head_sources.insert(fd.path.clone(), source);
        }
        resolve_imports(&mut head_list, &head_paths);
        let graph = CodeGraph::build_overlay(&base_files, &head_list, &removed);
        let overlay_chunks =
            head_list.iter().flat_map(|f| head_sources.get(&f.path).map(|s| chunk_file(f, s)).unwrap_or_default()).collect();
        let head_changed = head_list.into_iter().map(|f| (f.path.clone(), f)).collect();
        Ok(Self {
            repo_id,
            git,
            base_sha,
            head_sha,
            graph,
            base_changed,
            head_changed,
            head_sources,
            overlay_chunks,
            stale,
            head_paths,
            changes: changes.clone(),
            search,
            knowledge,
        })
    }

    /// The PR-head code graph.
    pub fn graph(&self) -> &CodeGraph {
        &self.graph
    }

    pub fn base_revision(&self) -> &str {
        &self.base_sha
    }

    pub fn changes(&self) -> &ChangeSet {
        &self.changes
    }

    /// Re-parsed head version of a changed file.
    pub fn head_parsed(&self, path: &str) -> Option<&ParsedFile> {
        self.head_changed.get(path)
    }

    /// Symbols added / removed / modified / re-signed by the change set:
    /// base vs head symbols of every changed file, intersected with the diff
    /// hunks (a symbol is Modified only if a changed line falls inside it).
    pub fn changed_symbols(&self) -> Vec<SymbolChange> {
        let mut out = Vec::new();
        for fd in &self.changes.files {
            let before_path = match fd.change {
                FileChangeKind::Added => None,
                FileChangeKind::Renamed => fd.old_path.as_deref(),
                _ => Some(fd.path.as_str()),
            };
            let before: Vec<&Symbol> =
                before_path.and_then(|p| self.base_changed.get(p)).map(|f| f.symbols.iter().collect()).unwrap_or_default();
            let after: Vec<&Symbol> = if fd.change == FileChangeKind::Deleted {
                Vec::new()
            } else {
                self.head_changed.get(&fd.path).map(|f| f.symbols.iter().collect()).unwrap_or_default()
            };
            out.extend(diff_symbols(fd, &before, &after));
        }
        out
    }
}

fn changed_lines(fd: &FileDiff) -> (Vec<u32>, Vec<u32>) {
    let mut added = Vec::new();
    let mut removed = Vec::new();
    for l in fd.hunks.iter().flat_map(|h| h.lines.iter()) {
        match l.kind {
            DiffLineKind::Added => added.extend(l.new_line),
            DiffLineKind::Removed => removed.extend(l.old_line),
            DiffLineKind::Context => {}
        }
    }
    (added, removed)
}

fn diff_symbols(fd: &FileDiff, before: &[&Symbol], after: &[&Symbol]) -> Vec<SymbolChange> {
    let (added_lines, removed_lines) = changed_lines(fd);
    let before_map: HashMap<&str, &Symbol> = before.iter().map(|s| (symbol_key(s), *s)).collect();
    let after_keys: HashSet<&str> = after.iter().map(|s| symbol_key(s)).collect();
    let touches = |r: LineRange, lines: &[u32]| lines.iter().any(|l| r.contains(*l));
    let mut out = Vec::new();
    for a in after {
        match before_map.get(symbol_key(a)) {
            None => out.push(SymbolChange { before: None, after: Some((*a).clone()), kind: SymbolChangeKind::Added }),
            Some(b) => {
                let kind = if b.signature != a.signature || b.kind != a.kind {
                    Some(SymbolChangeKind::SignatureChanged)
                } else if !matches!(a.kind, SymbolKind::Impl | SymbolKind::Module)
                    && (touches(a.location.lines, &added_lines) || touches(b.location.lines, &removed_lines))
                {
                    Some(SymbolChangeKind::Modified)
                } else {
                    None
                };
                if let Some(kind) = kind {
                    out.push(SymbolChange { before: Some((*b).clone()), after: Some((*a).clone()), kind });
                }
            }
        }
    }
    for b in before {
        if !after_keys.contains(symbol_key(b)) {
            out.push(SymbolChange { before: Some((*b).clone()), after: None, kind: SymbolChangeKind::Removed });
        }
    }
    out
}

#[async_trait]
impl CodeContext for RepoCodeContext {
    fn repo_id(&self) -> RepoId {
        self.repo_id
    }

    fn revision(&self) -> &str {
        &self.head_sha
    }

    async fn read_file(&self, path: &str) -> Result<Option<String>> {
        if let Some(s) = self.head_sources.get(path) {
            return Ok(Some(s.clone()));
        }
        Ok(self.git.read_file(&self.head_sha, path)?.map(lossy))
    }

    async fn read_lines(&self, path: &str, lines: LineRange) -> Result<Option<String>> {
        let Some(content) = self.read_file(path).await? else { return Ok(None) };
        let start = lines.start.max(1) as usize;
        let end = lines.end as usize;
        Ok(Some(content.lines().skip(start - 1).take(end.saturating_sub(start) + 1).collect::<Vec<_>>().join("\n")))
    }

    async fn read_base_file(&self, path: &str) -> Result<Option<String>> {
        Ok(self.git.read_file(&self.base_sha, path)?.map(lossy))
    }

    async fn symbols_in_file(&self, path: &str) -> Result<Vec<Symbol>> {
        Ok(self.graph.symbols_in_file(path).into_iter().cloned().collect())
    }

    async fn find_symbols(&self, name: &str, limit: usize) -> Result<Vec<Symbol>> {
        let mut out: Vec<Symbol> = self.graph.find_by_name(name).into_iter().cloned().collect();
        out.sort_by(|a, b| b.exported.cmp(&a.exported).then_with(|| a.id.cmp(&b.id)));
        if out.len() < limit {
            // Qualified (`Pool::get`) or case-insensitive substring matches.
            let lower = name.to_lowercase();
            let mut extra: Vec<Symbol> = self
                .graph
                .symbols()
                .filter(|s| s.name != name)
                .filter(|s| {
                    s.qualified_name == name || s.qualified_name.ends_with(&format!("::{name}")) || s.name.to_lowercase().contains(&lower)
                })
                .cloned()
                .collect();
            extra.sort_by(|a, b| {
                let exact = |s: &Symbol| s.qualified_name == name || s.qualified_name.ends_with(&format!("::{name}"));
                exact(b).cmp(&exact(a)).then(a.name.len().cmp(&b.name.len())).then_with(|| a.id.cmp(&b.id))
            });
            out.extend(extra);
        }
        out.truncate(limit);
        Ok(out)
    }

    async fn dependents(&self, symbol_id: &str, depth: u32) -> Result<ImpactedSymbol> {
        self.graph.dependents(symbol_id, depth).ok_or_else(|| MantisError::NotFound(format!("symbol {symbol_id}")))
    }

    async fn callees(&self, symbol_id: &str) -> Result<Vec<Symbol>> {
        if self.graph.symbol(symbol_id).is_none() {
            return Err(MantisError::NotFound(format!("symbol {symbol_id}")));
        }
        Ok(self.graph.callees(symbol_id).into_iter().cloned().collect())
    }

    async fn importers(&self, path: &str) -> Result<Vec<String>> {
        Ok(self.graph.importers(path))
    }

    async fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let mut backend: Vec<SearchHit> = self
            .search
            .search(self.repo_id, query, limit.saturating_mul(2).max(limit))
            .await?
            .into_iter()
            .filter(|h| !self.stale.contains(&h.location.path))
            .collect();
        backend.sort_by(|a, b| b.score.total_cmp(&a.score));
        let overlay = search_chunks(&self.overlay_chunks, query, limit);
        Ok(fuse_rankings(vec![(1.0, backend), (OVERLAY_BOOST, overlay)], limit))
    }

    async fn related_tests(&self, path: &str) -> Result<Vec<String>> {
        Ok(related_tests(path, &self.head_paths, &self.graph))
    }

    fn knowledge(&self) -> &RepoKnowledge {
        &self.knowledge
    }
}
