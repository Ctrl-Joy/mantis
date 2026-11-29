//! Scoped retrieval for agents: lexical search backends and the
//! `RepoCodeContext` implementation of `mantis_core::CodeContext`.

mod context;
mod related;

pub use context::{RepoCodeContext, SymbolChange, SymbolChangeKind};
pub use related::{is_test_path, related_tests};

use crate::indexer::Chunk;
use async_trait::async_trait;
use mantis_core::{CodeLocation, LineRange, RepoId, Result, SearchHit};
use std::collections::{HashMap, HashSet};
use std::sync::RwLock;

/// Lexical code search over indexed chunks. Implemented by Postgres FTS in
/// `mantis-db` and by [`InMemorySearch`] for tests / dev.
#[async_trait]
pub trait SearchBackend: Send + Sync {
    async fn search(&self, repo: RepoId, query: &str, limit: usize) -> Result<Vec<SearchHit>>;
}

/// Split text into lowercase search tokens: identifiers plus their
/// camelCase / snake_case parts (`getUserById` -> getuserbyid, get, user, by, id).
pub fn tokenize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for word in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if word.is_empty() {
            continue;
        }
        let lower = word.to_lowercase();
        let mut parts: Vec<String> = Vec::new();
        let mut cur = String::new();
        let chars: Vec<char> = word.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            if c == '_' {
                if !cur.is_empty() {
                    parts.push(std::mem::take(&mut cur));
                }
                continue;
            }
            let boundary = c.is_uppercase()
                && i > 0
                && (chars[i - 1].is_lowercase() || (chars[i - 1].is_uppercase() && chars.get(i + 1).is_some_and(|n| n.is_lowercase())));
            if boundary && !cur.is_empty() {
                parts.push(std::mem::take(&mut cur));
            }
            cur.extend(c.to_lowercase());
        }
        if !cur.is_empty() {
            parts.push(cur);
        }
        let multi = parts.len() > 1;
        out.push(lower);
        if multi {
            out.extend(parts.into_iter().filter(|p| p.len() > 1));
        }
    }
    out
}

struct IndexedChunk {
    chunk: Chunk,
    tf: HashMap<String, u32>,
    lower: String,
}

impl IndexedChunk {
    fn new(chunk: Chunk) -> Self {
        let mut tf = HashMap::new();
        for t in tokenize(&chunk.content) {
            *tf.entry(t).or_insert(0) += 1;
        }
        let lower = chunk.content.to_lowercase();
        Self { chunk, tf, lower }
    }
}

fn snippet(content: &str, terms: &[String]) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let hit = lines.iter().position(|l| {
        let l = l.to_lowercase();
        terms.iter().any(|t| l.contains(t.as_str()))
    });
    let start = hit.unwrap_or(0).saturating_sub(1);
    lines.iter().skip(start).take(5).copied().collect::<Vec<_>>().join("\n")
}

/// TF-IDF-style scoring of `query` over `chunks` (BM25-lite: log tf, smoothed
/// idf, mild length normalisation, exact-phrase bonus).
fn score_chunks(chunks: &[IndexedChunk], query: &str, limit: usize) -> Vec<SearchHit> {
    let mut terms: Vec<String> = tokenize(query);
    let mut seen = HashSet::new();
    terms.retain(|t| seen.insert(t.clone()));
    if terms.is_empty() || chunks.is_empty() {
        return Vec::new();
    }
    let n = chunks.len() as f32;
    let idf: Vec<f32> = terms
        .iter()
        .map(|t| {
            let df = chunks.iter().filter(|c| c.tf.contains_key(t)).count() as f32;
            (1.0 + (n - df + 0.5) / (df + 0.5)).ln()
        })
        .collect();
    let phrase = query.trim().to_lowercase();
    let mut hits: Vec<SearchHit> = chunks
        .iter()
        .filter_map(|c| {
            let mut score = 0.0f32;
            for (t, w) in terms.iter().zip(&idf) {
                if let Some(tf) = c.tf.get(t) {
                    score += (1.0 + (*tf as f32).ln()) * w;
                }
            }
            if score <= 0.0 {
                return None;
            }
            if phrase.len() > 2 && c.lower.contains(&phrase) {
                score *= 1.5;
            }
            if let Some(key) = &c.chunk.symbol_key {
                let name = key.rsplit("::").next().unwrap_or("").to_lowercase();
                if terms.contains(&name) {
                    score *= 1.3;
                }
            }
            let len = (c.chunk.end_line - c.chunk.start_line + 1) as f32;
            score /= 1.0 + 0.1 * len.ln();
            Some(SearchHit {
                location: CodeLocation {
                    path: c.chunk.path.clone(),
                    lines: LineRange::new(c.chunk.start_line, c.chunk.end_line),
                },
                snippet: snippet(&c.chunk.content, &terms),
                score,
                symbol_id: c.chunk.symbol_key.clone(),
            })
        })
        .collect();
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.location.path.cmp(&b.location.path)));
    hits.truncate(limit);
    hits
}

/// In-process search index (tests, dev, `--all-in-one` without Postgres).
#[derive(Default)]
pub struct InMemorySearch {
    repos: RwLock<HashMap<RepoId, Vec<IndexedChunk>>>,
}

impl InMemorySearch {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace all chunks of `repo`.
    pub fn index(&self, repo: RepoId, chunks: Vec<Chunk>) {
        let indexed = chunks.into_iter().map(IndexedChunk::new).collect();
        if let Ok(mut g) = self.repos.write() {
            g.insert(repo, indexed);
        }
    }

    /// Replace the chunks of the given paths (incremental re-index).
    pub fn upsert_paths(&self, repo: RepoId, paths: &[String], chunks: Vec<Chunk>) {
        let drop: HashSet<&str> = paths.iter().map(String::as_str).collect();
        if let Ok(mut g) = self.repos.write() {
            let v = g.entry(repo).or_default();
            v.retain(|c| !drop.contains(c.chunk.path.as_str()));
            v.extend(chunks.into_iter().map(IndexedChunk::new));
        }
    }

    pub fn chunk_count(&self, repo: RepoId) -> usize {
        self.repos.read().map(|g| g.get(&repo).map_or(0, Vec::len)).unwrap_or(0)
    }

    /// Synchronous search (the async trait method delegates here).
    pub fn search_sync(&self, repo: RepoId, query: &str, limit: usize) -> Vec<SearchHit> {
        match self.repos.read() {
            Ok(g) => g.get(&repo).map(|c| score_chunks(c, query, limit)).unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    }
}

#[async_trait]
impl SearchBackend for InMemorySearch {
    async fn search(&self, repo: RepoId, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        Ok(self.search_sync(repo, query, limit))
    }
}

/// Score a set of chunks directly (used for the PR-head overlay).
pub(crate) fn search_chunks(chunks: &[Chunk], query: &str, limit: usize) -> Vec<SearchHit> {
    let indexed: Vec<IndexedChunk> = chunks.iter().cloned().map(IndexedChunk::new).collect();
    score_chunks(&indexed, query, limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_identifiers() {
        assert_eq!(tokenize("getUserById"), vec!["getuserbyid", "get", "user", "by", "id"]);
        assert_eq!(tokenize("parse_http_header()"), vec!["parse_http_header", "parse", "http", "header"]);
        assert_eq!(tokenize("HTTPServer x"), vec!["httpserver", "http", "server", "x"]);
    }

    #[test]
    fn in_memory_search_ranks_relevant_chunk_first() {
        let s = InMemorySearch::new();
        let repo = RepoId::new();
        let mk = |path: &str, content: &str, key: Option<&str>| Chunk {
            path: path.into(),
            start_line: 1,
            end_line: content.lines().count() as u32,
            symbol_key: key.map(str::to_string),
            content: content.into(),
        };
        s.index(
            repo,
            vec![
                mk("a.rs", "fn connect_pool() {\n  let pool = Pool::new();\n}", Some("a.rs::connect_pool")),
                mk("b.rs", "fn render() {\n  html();\n}", Some("b.rs::render")),
                mk("c.rs", "// the pool is shared\nfn other() {}", None),
            ],
        );
        let hits = s.search_sync(repo, "connect pool", 10);
        assert_eq!(hits[0].location.path, "a.rs");
        assert_eq!(hits[0].symbol_id.as_deref(), Some("a.rs::connect_pool"));
        assert_eq!(hits.len(), 2);
        assert!(s.search_sync(repo, "zzz", 10).is_empty());
        assert!(s.search_sync(RepoId::new(), "pool", 10).is_empty());
        s.upsert_paths(repo, &["a.rs".into()], vec![]);
        assert_eq!(s.chunk_count(repo), 2);
    }
}

/// Reciprocal-rank-fusion constant (Cormack et al.; 60 is the usual choice).
const RRF_K: f32 = 60.0;

/// Merge ranked hit lists from different retrievers (BM25, Postgres FTS,
/// symbol trigram, vector similarity...) with weighted reciprocal rank fusion:
/// `score = Σ weight / (RRF_K + rank)`. Rank-based, so the retrievers' raw
/// score scales never need to be comparable. Hits are keyed by
/// `(path, start_line)`; the first snippet / symbol seen for a key is kept.
pub fn fuse_rankings(lists: Vec<(f32, Vec<SearchHit>)>, limit: usize) -> Vec<SearchHit> {
    let mut merged: HashMap<(String, u32), SearchHit> = HashMap::new();
    for (weight, hits) in lists {
        for (rank, h) in hits.into_iter().enumerate() {
            let contribution = weight / (RRF_K + rank as f32 + 1.0);
            let key = (h.location.path.clone(), h.location.lines.start);
            let entry = merged.entry(key).or_insert_with(|| SearchHit { score: 0.0, ..h.clone() });
            entry.score += contribution;
            if entry.symbol_id.is_none() {
                entry.symbol_id = h.symbol_id;
            }
        }
    }
    let mut out: Vec<SearchHit> = merged.into_values().collect();
    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.location.path.cmp(&b.location.path))
            .then_with(|| a.location.lines.start.cmp(&b.location.lines.start))
    });
    out.truncate(limit);
    out
}

#[cfg(test)]
mod fusion_tests {
    use super::*;

    fn hit(path: &str, line: u32) -> SearchHit {
        SearchHit { location: CodeLocation { path: path.into(), lines: LineRange::new(line, line + 1) }, snippet: String::new(), score: 1.0, symbol_id: None }
    }

    #[test]
    fn agreement_across_retrievers_wins() {
        let lexical = vec![hit("a.rs", 1), hit("b.rs", 1), hit("c.rs", 1)];
        let semantic = vec![hit("b.rs", 1), hit("c.rs", 1)];
        let fused = fuse_rankings(vec![(1.0, lexical), (1.0, semantic)], 10);
        assert_eq!(fused.len(), 3);
        // b and c appear in both lists and beat a; b has the better combined rank.
        assert_eq!(fused[0].location.path, "b.rs");
        assert_eq!(fused[2].location.path, "a.rs");
        assert_eq!(fuse_rankings(vec![(1.0, vec![hit("x", 1), hit("y", 1)])], 1).len(), 1);
    }
}
