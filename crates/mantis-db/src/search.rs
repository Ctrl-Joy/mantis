//! Postgres-backed code search:
//! * lexical — FTS over `code_chunks.tsv` ranked with `ts_rank`, blended with
//!   trigram similarity on symbol names ([`PgSearch::search_chunks`]);
//! * semantic — pgvector cosine nearest neighbours over `code_chunks.embedding`
//!   ([`PgSearch::semantic_chunks`]).
//!
//! `mantis-intel` defines the `SearchBackend` trait; the server adapts
//! `PgSearch::search_chunks` to it (kept inherent here to avoid a dependency
//! from mantis-db on mantis-intel).

use crate::{db_err, Db};
use mantis_core::{CodeLocation, LineRange, RepoId, Result, SearchHit};
use sqlx::FromRow;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct PgSearch {
    db: Db,
}

#[derive(FromRow)]
struct Hit {
    path: String,
    start_line: i32,
    end_line: i32,
    symbol_key: Option<String>,
    content: String,
    score: f32,
}

/// Identifier-ish tokens from a free-text query (`[A-Za-z0-9_]+`, ≤ 16 tokens).
pub fn query_tokens(q: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in q.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        if t.is_empty() || t.len() > 64 {
            continue;
        }
        let t = t.to_ascii_lowercase();
        if !out.contains(&t) {
            out.push(t);
        }
        if out.len() >= 16 {
            break;
        }
    }
    out
}

/// Build a `to_tsquery('simple', ..)` expression: OR across tokens; an
/// identifier containing `_` becomes a phrase of its parts (that is how the
/// tsvector tokenizes it), plus a prefix match on the last word.
pub fn build_tsquery(tokens: &[String]) -> Option<String> {
    let parts: Vec<String> = tokens
        .iter()
        .filter_map(|t| {
            let words: Vec<&str> = t.split('_').filter(|w| !w.is_empty()).collect();
            match words.len() {
                0 => None,
                1 => Some(format!("{}:*", words[0])),
                _ => Some(format!("({})", words.join(" <-> "))),
            }
        })
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" | "))
    }
}

impl PgSearch {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    /// Ranked search hits for `query` in `repo` (index state = default-branch head).
    pub async fn search_chunks(&self, repo: RepoId, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let tokens = query_tokens(query);
        let Some(tsq) = build_tsquery(&tokens) else { return Ok(vec![]) };
        let limit = limit.clamp(1, 200) as i64;
        let longest = tokens.iter().max_by_key(|t| t.len()).cloned().unwrap_or_default();

        let fts = sqlx::query_as::<_, Hit>(
            "SELECT path, start_line, end_line, symbol_key, content,
                    ts_rank(tsv, to_tsquery('simple', $2))::real AS score
             FROM code_chunks
             WHERE repo_id = $1 AND tsv @@ to_tsquery('simple', $2)
             ORDER BY score DESC, path, start_line
             LIMIT $3",
        )
        .bind(repo.0)
        .bind(&tsq)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await
        .map_err(db_err)?;

        // Symbol names by trigram similarity / substring; attach the chunk for that symbol if any.
        let sym = sqlx::query_as::<_, Hit>(
            "SELECT s.path, s.start_line, s.end_line, s.symbol_key,
                    COALESCE(c.content, COALESCE(s.signature, s.qualified_name)) AS content,
                    GREATEST(similarity(s.name, $2), CASE WHEN s.name ILIKE '%' || $2 || '%' THEN 0.5 ELSE 0 END)::real AS score
             FROM symbols s
             LEFT JOIN LATERAL (
                SELECT content FROM code_chunks c
                WHERE c.repo_id = s.repo_id AND c.symbol_key = s.symbol_key
                ORDER BY start_line LIMIT 1) c ON true
             WHERE s.repo_id = $1 AND (s.name % $2 OR s.name ILIKE '%' || $2 || '%')
             ORDER BY score DESC
             LIMIT $3",
        )
        .bind(repo.0)
        .bind(&longest)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await
        .map_err(db_err)?;

        // Blend: ts_rank is ~0..1 (usually small); boost symbol-name matches so an exact
        // identifier hit ranks above incidental mentions. Merge by (path, start_line).
        let mut merged: HashMap<(String, i32), SearchHit> = HashMap::new();
        for (h, weight) in fts.into_iter().map(|h| (h, 1.0f32)).chain(sym.into_iter().map(|h| (h, 1.5f32))) {
            let key = (h.path.clone(), h.start_line);
            let score = h.score * weight;
            let entry = merged.entry(key).or_insert_with(|| SearchHit {
                location: CodeLocation {
                    path: h.path.clone(),
                    lines: LineRange::new(h.start_line.max(1) as u32, h.end_line.max(1) as u32),
                },
                snippet: truncate(&h.content, 1200),
                score: 0.0,
                symbol_id: h.symbol_key.clone(),
            });
            entry.score += score;
            if entry.symbol_id.is_none() {
                entry.symbol_id = h.symbol_key;
            }
        }
        let mut hits: Vec<SearchHit> = merged.into_values().collect();
        hits.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.location.path.cmp(&b.location.path))
                .then_with(|| a.location.lines.start.cmp(&b.location.lines.start))
        });
        hits.truncate(limit as usize);
        Ok(hits)
    }
}

impl PgSearch {
    /// Nearest chunks to `query` (an embedding from `model`) by cosine
    /// similarity, keeping only hits with similarity ≥ `min_similarity`.
    pub async fn semantic_chunks(
        &self,
        repo: RepoId,
        query: &[f32],
        model: &str,
        min_similarity: f32,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let limit = limit.clamp(1, 200) as i64;
        let mut tx = self.db.pool.begin().await.map_err(db_err)?;
        // Keep scanning the HNSW graph until enough rows pass the repo filter (pgvector ≥ 0.8).
        sqlx::query("SET LOCAL hnsw.iterative_scan = strict_order").execute(&mut *tx).await.map_err(db_err)?;
        let rows = sqlx::query_as::<_, Hit>(
            "SELECT path, start_line, end_line, symbol_key, content,
                    (1 - (embedding <=> $2))::real AS score
             FROM code_chunks
             WHERE repo_id = $1 AND embedding_model = $3 AND embedding IS NOT NULL
             ORDER BY embedding <=> $2
             LIMIT $4",
        )
        .bind(repo.0)
        .bind(pgvector::Vector::from(query.to_vec()))
        .bind(model)
        .bind(limit)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .filter(|h| h.score >= min_similarity)
            .map(|h| SearchHit {
                location: CodeLocation { path: h.path, lines: LineRange::new(h.start_line.max(1) as u32, h.end_line.max(1) as u32) },
                snippet: truncate(&h.content, 1200),
                score: h.score,
                symbol_id: h.symbol_key,
            })
            .collect())
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_and_tsquery() {
        let t = query_tokens("get_user_by_id( pool ) Pool");
        assert_eq!(t, vec!["get_user_by_id", "pool"]);
        assert_eq!(build_tsquery(&t).unwrap(), "(get <-> user <-> by <-> id) | pool:*");
        assert!(build_tsquery(&query_tokens("!!! ---")).is_none());
        // injection-ish input is reduced to safe tokens
        assert_eq!(build_tsquery(&query_tokens("a'&|b")).unwrap(), "a:* | b:*");
    }
}
