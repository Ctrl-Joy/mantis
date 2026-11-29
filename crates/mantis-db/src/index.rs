//! Persisted index state: files (with `parsed` = `ParsedFile` JSON), symbols,
//! edges and code chunks.

use crate::{db_err, enum_str, from_json, models::*, Db};
use mantis_core::{Edge, MantisError, ParsedFile, Result, Symbol};
use std::collections::HashMap;
use uuid::Uuid;

const BATCH: usize = 2000;

/// One file to upsert: the parser output plus its byte size.
#[derive(Debug, Clone)]
pub struct FileInput {
    pub parsed: ParsedFile,
    pub size_bytes: u64,
    pub summary: Option<String>,
}

impl Db {
    // ───── files ─────
    /// Batch upsert files (by `(repo_id, path)`), in one transaction.
    pub async fn upsert_files(&self, repo_id: Uuid, files: &[FileInput]) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for chunk in files.chunks(BATCH) {
            let mut paths = Vec::with_capacity(chunk.len());
            let mut langs = Vec::with_capacity(chunk.len());
            let mut hashes = Vec::with_capacity(chunk.len());
            let mut lines = Vec::with_capacity(chunk.len());
            let mut sizes = Vec::with_capacity(chunk.len());
            let mut errs = Vec::with_capacity(chunk.len());
            let mut summaries: Vec<Option<String>> = Vec::with_capacity(chunk.len());
            let mut parsed = Vec::with_capacity(chunk.len());
            for f in chunk {
                paths.push(f.parsed.path.clone());
                langs.push(f.parsed.language.as_str().to_string());
                hashes.push(f.parsed.content_hash.clone());
                lines.push(f.parsed.line_count.min(i32::MAX as u32) as i32);
                sizes.push(f.size_bytes.min(i32::MAX as u64) as i32);
                errs.push(f.parsed.parse_errors.min(i32::MAX as u32) as i32);
                summaries.push(f.summary.clone());
                parsed.push(
                    serde_json::to_string(&f.parsed)
                        .map_err(|e| MantisError::Internal(format!("serialize parsed file: {e}")))?,
                );
            }
            sqlx::query(
                "INSERT INTO files (repo_id, path, language, content_hash, line_count, size_bytes,
                    parse_errors, summary, parsed)
                 SELECT $1, t.path, t.lang, t.hash, t.lines, t.size, t.errs, t.summary, t.parsed::jsonb
                 FROM UNNEST($2::text[], $3::text[], $4::text[], $5::int[], $6::int[], $7::int[],
                             $8::text[], $9::text[])
                   AS t(path, lang, hash, lines, size, errs, summary, parsed)
                 ON CONFLICT (repo_id, path) DO UPDATE SET
                   language=EXCLUDED.language, content_hash=EXCLUDED.content_hash,
                   line_count=EXCLUDED.line_count, size_bytes=EXCLUDED.size_bytes,
                   parse_errors=EXCLUDED.parse_errors,
                   summary=COALESCE(EXCLUDED.summary, files.summary), parsed=EXCLUDED.parsed",
            )
            .bind(repo_id)
            .bind(&paths)
            .bind(&langs)
            .bind(&hashes)
            .bind(&lines)
            .bind(&sizes)
            .bind(&errs)
            .bind(&summaries)
            .bind(&parsed)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)
    }

    /// Delete files (and their chunks) no longer present at the indexed commit.
    pub async fn delete_files(&self, repo_id: Uuid, paths: &[String]) -> Result<u64> {
        if paths.is_empty() {
            return Ok(0);
        }
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("DELETE FROM code_chunks WHERE repo_id=$1 AND path = ANY($2)")
            .bind(repo_id)
            .bind(paths)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let n = sqlx::query("DELETE FROM files WHERE repo_id=$1 AND path = ANY($2)")
            .bind(repo_id)
            .bind(paths)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?
            .rows_affected();
        tx.commit().await.map_err(db_err)?;
        Ok(n)
    }

    /// All parsed files for a repo (graph is rebuilt from these).
    pub async fn load_parsed_files(&self, repo_id: Uuid) -> Result<Vec<ParsedFile>> {
        let rows: Vec<serde_json::Value> =
            sqlx::query_scalar("SELECT parsed FROM files WHERE repo_id=$1 ORDER BY path")
                .bind(repo_id)
                .fetch_all(&self.pool)
                .await
                .map_err(db_err)?;
        rows.into_iter().map(from_json).collect()
    }

    pub async fn load_parsed_file(&self, repo_id: Uuid, path: &str) -> Result<Option<ParsedFile>> {
        let row: Option<serde_json::Value> =
            sqlx::query_scalar("SELECT parsed FROM files WHERE repo_id=$1 AND path=$2")
                .bind(repo_id)
                .bind(path)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
        row.map(from_json).transpose()
    }

    /// path → content_hash, for incremental planning.
    pub async fn file_hashes(&self, repo_id: Uuid) -> Result<HashMap<String, String>> {
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT path, content_hash FROM files WHERE repo_id=$1")
                .bind(repo_id)
                .fetch_all(&self.pool)
                .await
                .map_err(db_err)?;
        Ok(rows.into_iter().collect())
    }

    pub async fn list_files(&self, repo_id: Uuid) -> Result<Vec<FileMetaRow>> {
        sqlx::query_as::<_, FileMetaRow>(
            "SELECT path, language, content_hash, line_count, size_bytes, parse_errors, summary
             FROM files WHERE repo_id=$1 ORDER BY path",
        )
        .bind(repo_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Language histogram: (language, file count).
    pub async fn language_counts(&self, repo_id: Uuid) -> Result<Vec<(String, i64)>> {
        sqlx::query_as(
            "SELECT language, count(*) FROM files WHERE repo_id=$1 GROUP BY language ORDER BY 2 DESC",
        )
        .bind(repo_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    // ───── symbols & edges ─────
    /// Replace the full symbol + edge set of a repo atomically.
    pub async fn replace_graph(&self, repo_id: Uuid, symbols: &[Symbol], edges: &[Edge]) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("DELETE FROM edges WHERE repo_id=$1")
            .bind(repo_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        sqlx::query("DELETE FROM symbols WHERE repo_id=$1")
            .bind(repo_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;

        // Symbol ids must be unique per repo; keep the first occurrence.
        let mut seen = std::collections::HashSet::new();
        let unique: Vec<&Symbol> = symbols.iter().filter(|s| seen.insert(s.id.as_str())).collect();
        for chunk in unique.chunks(BATCH) {
            let n = chunk.len();
            let (mut keys, mut names, mut qn, mut kinds, mut langs, mut paths) =
                (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
            let (mut starts, mut ends, mut sigs, mut docs, mut parents, mut exported) =
                (Vec::with_capacity(n), Vec::with_capacity(n), Vec::<Option<String>>::with_capacity(n), Vec::<Option<String>>::with_capacity(n), Vec::<Option<String>>::with_capacity(n), Vec::with_capacity(n));
            for s in chunk {
                keys.push(s.id.clone());
                names.push(s.name.clone());
                qn.push(s.qualified_name.clone());
                kinds.push(enum_str(&s.kind));
                langs.push(s.language.as_str().to_string());
                paths.push(s.location.path.clone());
                starts.push(s.location.lines.start as i32);
                ends.push(s.location.lines.end as i32);
                sigs.push(s.signature.clone());
                docs.push(s.doc.clone());
                parents.push(s.parent.clone());
                exported.push(s.exported);
            }
            sqlx::query(
                "INSERT INTO symbols (repo_id, symbol_key, name, qualified_name, kind, language, path,
                    start_line, end_line, signature, doc, parent_key, exported)
                 SELECT $1, * FROM UNNEST($2::text[], $3::text[], $4::text[], $5::text[], $6::text[],
                    $7::text[], $8::int[], $9::int[], $10::text[], $11::text[], $12::text[], $13::bool[])",
            )
            .bind(repo_id)
            .bind(&keys)
            .bind(&names)
            .bind(&qn)
            .bind(&kinds)
            .bind(&langs)
            .bind(&paths)
            .bind(&starts)
            .bind(&ends)
            .bind(&sigs)
            .bind(&docs)
            .bind(&parents)
            .bind(&exported)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }

        for chunk in edges.chunks(BATCH) {
            let n = chunk.len();
            let mut from = Vec::with_capacity(n);
            let mut to = Vec::with_capacity(n);
            let mut kinds = Vec::with_capacity(n);
            let mut site_paths: Vec<Option<String>> = Vec::with_capacity(n);
            let mut site_lines: Vec<Option<i32>> = Vec::with_capacity(n);
            let mut resolved = Vec::with_capacity(n);
            for e in chunk {
                from.push(e.from.clone());
                to.push(e.to.clone());
                kinds.push(enum_str(&e.kind));
                site_paths.push(e.site.as_ref().map(|s| s.path.clone()));
                site_lines.push(e.site.as_ref().map(|s| s.lines.start as i32));
                resolved.push(e.resolved);
            }
            sqlx::query(
                "INSERT INTO edges (repo_id, from_key, to_key, kind, site_path, site_line, resolved)
                 SELECT $1, * FROM UNNEST($2::text[], $3::text[], $4::text[], $5::text[], $6::int[], $7::bool[])",
            )
            .bind(repo_id)
            .bind(&from)
            .bind(&to)
            .bind(&kinds)
            .bind(&site_paths)
            .bind(&site_lines)
            .bind(&resolved)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)
    }

    /// Symbol listing for the API: optional name query (substring/trigram) and path filter.
    pub async fn list_symbols(
        &self,
        repo_id: Uuid,
        q: Option<&str>,
        path: Option<&str>,
        limit: i64,
    ) -> Result<Vec<SymbolRow>> {
        let q = q.map(str::trim).filter(|s| !s.is_empty());
        sqlx::query_as::<_, SymbolRow>(
            "SELECT symbol_key, name, qualified_name, kind, language, path, start_line, end_line,
                    signature, doc, parent_key, exported
             FROM symbols
             WHERE repo_id=$1
               AND ($2::text IS NULL OR name ILIKE '%' || $2 || '%' OR qualified_name ILIKE '%' || $2 || '%'
                    OR similarity(name, $2) > 0.3)
               AND ($3::text IS NULL OR path = $3)
             ORDER BY CASE WHEN $2::text IS NULL THEN 0 ELSE 1 - similarity(name, $2) END, path, start_line
             LIMIT $4",
        )
        .bind(repo_id)
        .bind(q)
        .bind(path)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn get_symbols(&self, repo_id: Uuid, keys: &[String]) -> Result<Vec<SymbolRow>> {
        sqlx::query_as::<_, SymbolRow>(
            "SELECT symbol_key, name, qualified_name, kind, language, path, start_line, end_line,
                    signature, doc, parent_key, exported
             FROM symbols WHERE repo_id=$1 AND symbol_key = ANY($2)",
        )
        .bind(repo_id)
        .bind(keys)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Edges touching any of `keys` (either direction).
    pub async fn edges_touching(&self, repo_id: Uuid, keys: &[String], limit: i64) -> Result<Vec<EdgeRow>> {
        sqlx::query_as::<_, EdgeRow>(
            "SELECT from_key, to_key, kind, site_path, site_line, resolved FROM edges
             WHERE repo_id=$1 AND (from_key = ANY($2) OR to_key = ANY($2)) LIMIT $3",
        )
        .bind(repo_id)
        .bind(keys)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn count_graph(&self, repo_id: Uuid) -> Result<(i64, i64)> {
        let s: i64 = sqlx::query_scalar("SELECT count(*) FROM symbols WHERE repo_id=$1")
            .bind(repo_id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        let e: i64 = sqlx::query_scalar("SELECT count(*) FROM edges WHERE repo_id=$1")
            .bind(repo_id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        Ok((s, e))
    }

    // ───── chunks ─────
    /// Replace chunks for exactly the paths present in `paths` (chunks may be empty for a path).
    ///
    /// Embeddings are carried over from replaced rows whose content is
    /// unchanged, so re-indexing a modified file only re-embeds the chunks
    /// that actually changed.
    pub async fn replace_chunks(&self, repo_id: Uuid, paths: &[String], chunks: &[NewChunk]) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let old_ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM code_chunks WHERE repo_id=$1 AND path = ANY($2)")
            .bind(repo_id)
            .bind(paths)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;
        for chunk in chunks.chunks(BATCH) {
            let n = chunk.len();
            let mut p = Vec::with_capacity(n);
            let mut s = Vec::with_capacity(n);
            let mut e = Vec::with_capacity(n);
            let mut k: Vec<Option<String>> = Vec::with_capacity(n);
            let mut c = Vec::with_capacity(n);
            for ch in chunk {
                p.push(ch.path.clone());
                s.push(ch.start_line as i32);
                e.push(ch.end_line as i32);
                k.push(ch.symbol_key.clone());
                // Postgres text cannot hold NUL bytes.
                c.push(ch.content.replace('\0', ""));
            }
            sqlx::query(
                "INSERT INTO code_chunks (repo_id, path, start_line, end_line, symbol_key, content)
                 SELECT $1, * FROM UNNEST($2::text[], $3::int[], $4::int[], $5::text[], $6::text[])",
            )
            .bind(repo_id)
            .bind(&p)
            .bind(&s)
            .bind(&e)
            .bind(&k)
            .bind(&c)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        if !old_ids.is_empty() {
            sqlx::query(
                "UPDATE code_chunks n SET embedding = o.embedding, embedding_model = o.embedding_model
                 FROM code_chunks o
                 WHERE n.repo_id = $1 AND n.path = ANY($2) AND n.embedding IS NULL AND NOT (n.id = ANY($3))
                   AND o.id = ANY($3) AND o.embedding IS NOT NULL AND o.content = n.content",
            )
            .bind(repo_id)
            .bind(paths)
            .bind(&old_ids)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
            sqlx::query("DELETE FROM code_chunks WHERE id = ANY($1)")
                .bind(&old_ids)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)
    }

    // ───── embeddings (pgvector) ─────
    /// Chunks of `repo_id` with no embedding from `model` yet (oldest first).
    pub async fn chunks_to_embed(&self, repo_id: Uuid, model: &str, limit: i64) -> Result<Vec<(i64, String)>> {
        sqlx::query_as::<_, (i64, String)>(
            "SELECT id, content FROM code_chunks
             WHERE repo_id = $1 AND (embedding IS NULL OR embedding_model IS DISTINCT FROM $2)
             ORDER BY id LIMIT $3",
        )
        .bind(repo_id)
        .bind(model)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Store embeddings (same order as `ids`) tagged with `model`.
    pub async fn set_chunk_embeddings(&self, model: &str, ids: &[i64], vectors: Vec<Vec<f32>>) -> Result<()> {
        if ids.len() != vectors.len() {
            return Err(mantis_core::MantisError::Invalid(format!("{} ids but {} vectors", ids.len(), vectors.len())));
        }
        let vectors: Vec<pgvector::Vector> = vectors.into_iter().map(pgvector::Vector::from).collect();
        sqlx::query(
            "UPDATE code_chunks c SET embedding = u.e, embedding_model = $1
             FROM UNNEST($2::bigint[], $3::vector[]) AS u(id, e) WHERE c.id = u.id",
        )
        .bind(model)
        .bind(ids)
        .bind(&vectors)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    /// `(chunks embedded with model, all chunks)` for a repository.
    pub async fn embedding_coverage(&self, repo_id: Uuid, model: &str) -> Result<(i64, i64)> {
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT count(*) FILTER (WHERE embedding IS NOT NULL AND embedding_model = $2), count(*)
             FROM code_chunks WHERE repo_id = $1",
        )
        .bind(repo_id)
        .bind(model)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Every chunk of a repository (rebuilding derived search indexes).
    pub async fn all_chunks(&self, repo_id: Uuid) -> Result<Vec<NewChunk>> {
        let rows = sqlx::query_as::<_, (String, i32, i32, Option<String>, String)>(
            "SELECT path, start_line, end_line, symbol_key, content FROM code_chunks WHERE repo_id = $1 ORDER BY path, start_line",
        )
        .bind(repo_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|(path, s, e, symbol_key, content)| NewChunk { path, start_line: s.max(0) as u32, end_line: e.max(0) as u32, symbol_key, content })
            .collect())
    }

    pub async fn count_chunks(&self, repo_id: Uuid) -> Result<i64> {
        sqlx::query_scalar("SELECT count(*) FROM code_chunks WHERE repo_id=$1")
            .bind(repo_id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)
    }

    /// Wipe all index state for a repo (forced full re-index).
    pub async fn clear_index(&self, repo_id: Uuid) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for t in ["code_chunks", "edges", "symbols", "files"] {
            sqlx::query(&format!("DELETE FROM {t} WHERE repo_id=$1"))
                .bind(repo_id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)
    }
}
