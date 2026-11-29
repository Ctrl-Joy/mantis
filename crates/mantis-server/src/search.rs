//! Hybrid code search: four retrievers fused with weighted reciprocal-rank
//! fusion ([`mantis_intel::fuse_rankings`]).
//!
//! | retriever | store | strength |
//! |---|---|---|
//! | Tantivy BM25 (code tokenizer) | `<data>/search/<repo>` (derived) | identifier-aware lexical ranking |
//! | Postgres FTS + symbol trigram | `code_chunks.tsv`, `symbols` | exact identifiers, definitions |
//! | pgvector cosine kNN | `code_chunks.embedding` | related code that uses other words |
//!
//! Postgres is the source of truth. The Tantivy index is rebuilt from
//! `code_chunks` whenever it is missing (e.g. a fresh API node) and kept in
//! step by the indexer; embeddings are filled in by the indexer and tagged with
//! the embedding model, so switching models never mixes vector spaces.

use crate::cache::Cache;
use async_trait::async_trait;
use mantis_ai::{EmbedKind, Embedder};
use mantis_core::{RepoId, Result, SearchHit};
use mantis_db::{Db, NewChunk, PgSearch};
use mantis_intel::{IndexDoc, RepoSearchIndex};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;

/// Fusion weights: exact lexical evidence first, semantic as a complement.
const W_PG: f32 = 1.0;
const W_TANTIVY: f32 = 1.0;
const W_SEMANTIC: f32 = 0.7;
/// Each retriever contributes up to `limit * OVERFETCH` candidates.
const OVERFETCH: usize = 2;
/// Chunks embedded per batch while indexing.
const EMBED_BATCH: i64 = 256;
/// Query embeddings are cached in Redis (identical queries are common: agents
/// and the UI re-ask the same questions).
const QUERY_EMBED_TTL: Duration = Duration::from_secs(24 * 3600);

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct EmbedStats {
    pub model: Option<String>,
    pub embedded_now: usize,
    pub embedded: i64,
    pub total: i64,
    pub error: Option<String>,
}

pub struct HybridSearch {
    db: Db,
    pg: PgSearch,
    embedder: Option<Arc<dyn Embedder>>,
    cache: Cache,
    root: PathBuf,
    open: Mutex<HashMap<Uuid, Arc<RepoSearchIndex>>>,
    rebuilding: Arc<Mutex<HashSet<Uuid>>>,
}

fn docs(chunks: &[NewChunk]) -> Vec<IndexDoc> {
    chunks
        .iter()
        .map(|c| IndexDoc {
            path: c.path.clone(),
            start_line: c.start_line,
            end_line: c.end_line,
            symbol_key: c.symbol_key.clone(),
            content: c.content.clone(),
        })
        .collect()
}

fn join_err(e: tokio::task::JoinError) -> mantis_core::MantisError {
    mantis_core::MantisError::Internal(format!("search index task: {e}"))
}

impl HybridSearch {
    pub fn new(db: Db, embedder: Option<Arc<dyn Embedder>>, cache: Cache, root: PathBuf) -> Self {
        Self {
            pg: PgSearch::new(db.clone()),
            db,
            embedder,
            cache,
            root,
            open: Mutex::new(HashMap::new()),
            rebuilding: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    pub fn embedding_model(&self) -> Option<String> {
        self.embedder.as_ref().map(|e| e.model_id())
    }

    fn dir(&self, repo: Uuid) -> PathBuf {
        self.root.join(repo.to_string())
    }

    fn index(&self, repo: Uuid) -> Result<Arc<RepoSearchIndex>> {
        let mut open = self.open.lock().map_err(|_| mantis_core::MantisError::Internal("search index registry poisoned".into()))?;
        if let Some(i) = open.get(&repo) {
            return Ok(i.clone());
        }
        let idx = Arc::new(RepoSearchIndex::open_or_create(&self.dir(repo))?);
        open.insert(repo, idx.clone());
        Ok(idx)
    }

    /// Rebuild a repository's Tantivy index from Postgres.
    pub async fn rebuild(&self, repo: Uuid) -> Result<usize> {
        let chunks = self.db.all_chunks(repo).await?;
        let n = chunks.len();
        let idx = self.index(repo)?;
        tokio::task::spawn_blocking(move || idx.rebuild(&docs(&chunks))).await.map_err(join_err)??;
        Ok(n)
    }

    /// Keep the Tantivy index in step after the indexer replaced the chunks of
    /// `paths` (`full`: the chunk set is the whole repository).
    pub async fn sync_paths(&self, repo: Uuid, paths: &[String], chunks: &[NewChunk], full: bool) -> Result<()> {
        if !full && !RepoSearchIndex::exists(&self.dir(repo)) {
            // No index yet on this node: build it from the source of truth.
            self.rebuild(repo).await?;
            return Ok(());
        }
        let idx = self.index(repo)?;
        let (paths, docs) = (paths.to_vec(), docs(chunks));
        tokio::task::spawn_blocking(move || if full { idx.rebuild(&docs) } else { idx.replace_paths(&paths, &docs) })
            .await
            .map_err(join_err)??;
        Ok(())
    }

    /// Drop a repository's derived index (repository deleted).
    pub fn remove(&self, repo: Uuid) {
        if let Ok(mut open) = self.open.lock() {
            open.remove(&repo);
        }
        let _ = std::fs::remove_dir_all(self.dir(repo));
    }

    /// Embed every chunk that has no embedding from the current model.
    /// Never fails the caller: provider errors are reported in the stats.
    pub async fn embed_pending(&self, repo: Uuid) -> EmbedStats {
        let Some(embedder) = &self.embedder else { return EmbedStats::default() };
        let model = embedder.model_id();
        let mut stats = EmbedStats { model: Some(model.clone()), ..Default::default() };
        loop {
            let batch = match self.db.chunks_to_embed(repo, &model, EMBED_BATCH).await {
                Ok(b) => b,
                Err(e) => {
                    stats.error = Some(e.to_string());
                    break;
                }
            };
            if batch.is_empty() {
                break;
            }
            let (ids, texts): (Vec<i64>, Vec<String>) = batch.into_iter().unzip();
            let mut vectors = Vec::with_capacity(texts.len());
            let mut failed = None;
            for part in texts.chunks(embedder.max_batch().max(1)) {
                match embedder.embed(part, EmbedKind::Document).await {
                    Ok(v) => vectors.extend(v),
                    Err(e) => {
                        failed = Some(e.to_string());
                        break;
                    }
                }
            }
            if let Some(e) = failed {
                tracing::warn!(%repo, model = %model, error = %e, "embedding failed; semantic search stays partial until the next index run");
                stats.error = Some(e);
                break;
            }
            if let Err(e) = self.db.set_chunk_embeddings(&model, &ids, vectors).await {
                stats.error = Some(e.to_string());
                break;
            }
            stats.embedded_now += ids.len();
        }
        if let Ok((embedded, total)) = self.db.embedding_coverage(repo, &model).await {
            stats.embedded = embedded;
            stats.total = total;
        }
        stats
    }

    async fn query_embedding(&self, embedder: &Arc<dyn Embedder>, query: &str) -> Option<Vec<f32>> {
        let key = format!("qembed:{}:{}", embedder.model_id(), crate::cache::digest(query));
        if let Some(v) = self.cache.get_json::<Vec<f32>>(&key).await {
            return Some(v);
        }
        match embedder.embed(&[query.to_string()], EmbedKind::Query).await {
            Ok(mut v) if !v.is_empty() => {
                let v = v.swap_remove(0);
                self.cache.set_json(&key, &v, QUERY_EMBED_TTL).await;
                Some(v)
            }
            Ok(_) => None,
            Err(e) => {
                tracing::warn!(error = %e, "query embedding failed; using lexical retrievers only");
                None
            }
        }
    }

    fn tantivy_hits(&self, repo: Uuid, query: &str, limit: usize) -> Option<tokio::task::JoinHandle<Result<Vec<SearchHit>>>> {
        if !RepoSearchIndex::exists(&self.dir(repo)) {
            self.spawn_rebuild(repo);
            return None;
        }
        let idx = self.index(repo).ok()?;
        let q = query.to_string();
        Some(tokio::task::spawn_blocking(move || idx.search(&q, limit)))
    }

    /// Build a missing index in the background (once per repo at a time).
    fn spawn_rebuild(&self, repo: Uuid) {
        {
            let Ok(mut r) = self.rebuilding.lock() else { return };
            if !r.insert(repo) {
                return;
            }
        }
        let (db, rebuilding) = (self.db.clone(), self.rebuilding.clone());
        let dir = self.dir(repo);
        tokio::spawn(async move {
            let res = async {
                let chunks = db.all_chunks(repo).await?;
                if chunks.is_empty() {
                    return Ok(0);
                }
                let n = chunks.len();
                tokio::task::spawn_blocking(move || RepoSearchIndex::open_or_create(&dir)?.rebuild(&docs(&chunks)))
                    .await
                    .map_err(join_err)??;
                Ok::<_, mantis_core::MantisError>(n)
            }
            .await;
            match res {
                Ok(n) => tracing::info!(%repo, chunks = n, "rebuilt search index from Postgres"),
                Err(e) => tracing::warn!(%repo, error = %e, "search index rebuild failed"),
            }
            if let Ok(mut r) = rebuilding.lock() {
                r.remove(&repo);
            }
        });
    }

    /// Fused results from every available retriever.
    pub async fn search(&self, repo: RepoId, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let limit = limit.clamp(1, 200);
        let k = (limit * OVERFETCH).min(200);
        let tantivy = self.tantivy_hits(repo.0, query, k);
        let semantic = async {
            let Some(e) = &self.embedder else { return Vec::new() };
            let Some(q) = self.query_embedding(e, query).await else { return Vec::new() };
            match self.pg.semantic_chunks(repo, &q, &e.model_id(), e.min_similarity(), k).await {
                Ok(h) => h,
                Err(err) => {
                    tracing::warn!(error = %err, "semantic search failed");
                    Vec::new()
                }
            }
        };
        let (lexical, semantic) = tokio::join!(self.pg.search_chunks(repo, query, k), semantic);
        let lexical = lexical?;
        let bm25 = match tantivy {
            Some(h) => match h.await {
                Ok(Ok(hits)) => hits,
                Ok(Err(e)) => {
                    tracing::warn!(error = %e, "tantivy search failed");
                    Vec::new()
                }
                Err(e) => {
                    tracing::warn!(error = %e, "tantivy search task failed");
                    Vec::new()
                }
            },
            None => Vec::new(),
        };
        // Semantic hits alone are suggestive, not evidence: when no lexical
        // retriever found anything, only confident vector matches are returned.
        let lexical_empty = lexical.is_empty() && bm25.is_empty();
        let semantic: Vec<SearchHit> = if lexical_empty { semantic.into_iter().filter(|h| h.score >= 0.75).collect() } else { semantic };
        Ok(mantis_intel::fuse_rankings(vec![(W_PG, lexical), (W_TANTIVY, bm25), (W_SEMANTIC, semantic)], limit))
    }
}

/// Adapter for agents' scoped retrieval.
pub struct HybridSearchBackend(pub Arc<HybridSearch>);

#[async_trait]
impl mantis_intel::SearchBackend for HybridSearchBackend {
    async fn search(&self, repo: RepoId, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        self.0.search(repo, query, limit).await
    }
}

/// Build the configured embedder (`MANTIS_EMBEDDINGS`).
pub fn embedder(cfg: &crate::config::AppConfig) -> Option<Arc<dyn Embedder>> {
    match cfg.embeddings.provider.as_str() {
        "off" | "none" | "disabled" => None,
        "gemini" => {
            let key = cfg.gemini_api_key.expose().to_string();
            if key.is_empty() {
                tracing::warn!("MANTIS_EMBEDDINGS=gemini but GEMINI_API_KEY is not set; falling back to the local hashing embedder");
                return Some(Arc::new(mantis_ai::HashingEmbedder));
            }
            Some(Arc::new(mantis_ai::GeminiEmbedder::new(
                key,
                cfg.embeddings.base_url.clone(),
                cfg.embeddings.model.clone(),
                Duration::from_secs(60),
            )))
        }
        _ => Some(Arc::new(mantis_ai::HashingEmbedder)),
    }
}
