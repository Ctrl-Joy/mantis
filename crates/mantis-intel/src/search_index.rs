//! Tantivy full-text code search: one on-disk BM25 index per repository.
//!
//! The index is *derived* data: Postgres (`code_chunks`) is the source of
//! truth, and the index can be rebuilt from it at any time
//! ([`RepoSearchIndex::rebuild`]). The indexer keeps it in step by replacing
//! the documents of exactly the paths it re-chunked ([`RepoSearchIndex::replace_paths`]).
//!
//! Text is tokenized like the rest of MANTIS retrieval: identifiers plus
//! their camelCase / snake_case parts, lowercased ([`crate::retrieval::tokenize`]),
//! so `getUserById` matches `get_user_by_id`, `user` and `UserById` queries.
//!
//! All methods are blocking (disk I/O + CPU); call them from `spawn_blocking`.

use crate::retrieval::tokenize;
use mantis_core::{CodeLocation, LineRange, MantisError, Result, SearchHit};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tantivy::collector::TopDocs;
use tantivy::query::{BooleanQuery, BoostQuery, Occur, Query, TermQuery};
use tantivy::schema::{Field, IndexRecordOption, Schema, TextFieldIndexing, TextOptions, Value, STORED, STRING};
use tantivy::tokenizer::{TextAnalyzer, Token, TokenStream, Tokenizer};
use tantivy::{doc, Index, IndexReader, IndexWriter, ReloadPolicy, TantivyDocument, Term};

const TOKENIZER: &str = "mantis_code";
const WRITER_HEAP: usize = 32 * 1024 * 1024;
/// Tokens longer than this are not indexed (minified blobs, base64, ...).
const MAX_TOKEN: usize = 64;
/// Query terms beyond this are ignored.
const MAX_QUERY_TERMS: usize = 24;

/// A chunk to index (mirrors `code_chunks`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexDoc {
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub symbol_key: Option<String>,
    pub content: String,
}

fn err(e: impl std::fmt::Display) -> MantisError {
    MantisError::Internal(format!("search index: {e}"))
}

// ───── tokenizer ─────

#[derive(Clone, Default)]
struct CodeTokenizer {
    tokens: Vec<Token>,
}

struct CodeTokenStream<'a> {
    tokens: &'a mut Vec<Token>,
    cursor: Option<usize>,
}

impl TokenStream for CodeTokenStream<'_> {
    fn advance(&mut self) -> bool {
        let next = self.cursor.map_or(0, |c| c + 1);
        self.cursor = Some(next);
        next < self.tokens.len()
    }
    fn token(&self) -> &Token {
        &self.tokens[self.cursor.unwrap_or(0)]
    }
    fn token_mut(&mut self) -> &mut Token {
        &mut self.tokens[self.cursor.unwrap_or(0)]
    }
}

impl Tokenizer for CodeTokenizer {
    type TokenStream<'a> = CodeTokenStream<'a>;
    fn token_stream<'a>(&'a mut self, text: &'a str) -> CodeTokenStream<'a> {
        self.tokens.clear();
        for (position, t) in tokenize(text).into_iter().filter(|t| t.len() <= MAX_TOKEN).enumerate() {
            self.tokens.push(Token { offset_from: 0, offset_to: 0, position, text: t, position_length: 1 });
        }
        CodeTokenStream { tokens: &mut self.tokens, cursor: None }
    }
}

// ───── index ─────

#[derive(Clone, Copy)]
struct Fields {
    path: Field,
    start: Field,
    end: Field,
    symbol: Field,
    content: Field,
    ident: Field,
}

fn schema() -> (Schema, Fields) {
    let mut b = Schema::builder();
    let text = |stored: bool| {
        let o = TextOptions::default()
            .set_indexing_options(TextFieldIndexing::default().set_tokenizer(TOKENIZER).set_index_option(IndexRecordOption::WithFreqs));
        if stored {
            o.set_stored()
        } else {
            o
        }
    };
    let fields = Fields {
        path: b.add_text_field("path", STRING | STORED),
        start: b.add_u64_field("start_line", STORED),
        end: b.add_u64_field("end_line", STORED),
        symbol: b.add_text_field("symbol_key", STRING | STORED),
        content: b.add_text_field("content", text(true)),
        // Symbol name + path words: a match here means "this chunk *is* the thing".
        ident: b.add_text_field("ident", text(false)),
    };
    (b.build(), fields)
}

/// One repository's index. Writes are serialised by a mutex (and across
/// processes by Tantivy's own lock file); reads are lock-free.
pub struct RepoSearchIndex {
    dir: PathBuf,
    index: Index,
    reader: IndexReader,
    fields: Fields,
    write: Mutex<()>,
}

impl std::fmt::Debug for RepoSearchIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RepoSearchIndex").field("dir", &self.dir).finish()
    }
}

fn ident_text(d: &IndexDoc) -> String {
    let name = d.symbol_key.as_deref().and_then(|k| k.rsplit("::").next()).unwrap_or("");
    format!("{name} {}", d.path.replace(['/', '.', '-'], " "))
}

impl RepoSearchIndex {
    /// Whether an index exists in `dir`.
    pub fn exists(dir: &Path) -> bool {
        dir.join("meta.json").is_file()
    }

    /// Open the index in `dir`, creating an empty one if there is none.
    pub fn open_or_create(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir).map_err(err)?;
        let (schema, fields) = schema();
        let mmap = tantivy::directory::MmapDirectory::open(dir).map_err(err)?;
        let index = Index::open_or_create(mmap, schema).map_err(err)?;
        index.tokenizers().register(TOKENIZER, TextAnalyzer::from(CodeTokenizer::default()));
        let reader = index.reader_builder().reload_policy(ReloadPolicy::Manual).try_into().map_err(err)?;
        Ok(Self { dir: dir.to_path_buf(), index, reader, fields, write: Mutex::new(()) })
    }

    fn writer(&self) -> Result<IndexWriter<TantivyDocument>> {
        // Another process may hold the lock briefly (separate worker processes).
        let mut last = None;
        for attempt in 0..20u64 {
            match self.index.writer_with_num_threads(1, WRITER_HEAP) {
                Ok(w) => return Ok(w),
                Err(e @ tantivy::TantivyError::LockFailure(..)) => {
                    last = Some(e);
                    std::thread::sleep(std::time::Duration::from_millis(50 * (attempt + 1)));
                }
                Err(e) => return Err(err(e)),
            }
        }
        Err(err(last.map(|e| e.to_string()).unwrap_or_default()))
    }

    fn add(&self, w: &IndexWriter<TantivyDocument>, d: &IndexDoc) -> Result<()> {
        let f = self.fields;
        let mut document = doc!(
            f.path => d.path.as_str(),
            f.start => d.start_line as u64,
            f.end => d.end_line as u64,
            f.content => d.content.as_str(),
            f.ident => ident_text(d),
        );
        if let Some(k) = &d.symbol_key {
            document.add_text(f.symbol, k);
        }
        w.add_document(document).map_err(err)?;
        Ok(())
    }

    fn commit(&self, mut w: IndexWriter<TantivyDocument>) -> Result<()> {
        w.commit().map_err(err)?;
        w.wait_merging_threads().map_err(err)?;
        self.reader.reload().map_err(err)
    }

    /// Replace the documents of exactly `paths` with `docs` (docs for other
    /// paths are ignored).
    pub fn replace_paths(&self, paths: &[String], docs: &[IndexDoc]) -> Result<()> {
        let _guard = self.write.lock().map_err(|_| err("poisoned lock"))?;
        let w = self.writer()?;
        for p in paths {
            w.delete_term(Term::from_field_text(self.fields.path, p));
        }
        let wanted: std::collections::HashSet<&str> = paths.iter().map(String::as_str).collect();
        for d in docs.iter().filter(|d| wanted.contains(d.path.as_str())) {
            self.add(&w, d)?;
        }
        self.commit(w)
    }

    /// Replace the whole index with `docs`.
    pub fn rebuild(&self, docs: &[IndexDoc]) -> Result<()> {
        let _guard = self.write.lock().map_err(|_| err("poisoned lock"))?;
        let w = self.writer()?;
        w.delete_all_documents().map_err(err)?;
        for d in docs {
            self.add(&w, d)?;
        }
        self.commit(w)
    }

    pub fn num_docs(&self) -> u64 {
        self.reader.searcher().num_docs()
    }

    /// BM25-ranked chunks matching any query term (identifier matches boosted).
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let mut terms = tokenize(query);
        terms.retain(|t| t.len() <= MAX_TOKEN);
        terms.dedup();
        terms.truncate(MAX_QUERY_TERMS);
        if terms.is_empty() {
            return Ok(vec![]);
        }
        let f = self.fields;
        let mut clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        for t in &terms {
            let content = TermQuery::new(Term::from_field_text(f.content, t), IndexRecordOption::WithFreqs);
            let ident = TermQuery::new(Term::from_field_text(f.ident, t), IndexRecordOption::WithFreqs);
            clauses.push((Occur::Should, Box::new(content)));
            clauses.push((Occur::Should, Box::new(BoostQuery::new(Box::new(ident), 2.0))));
        }
        let q = BooleanQuery::new(clauses);
        let searcher = self.reader.searcher();
        let top = searcher.search(&q, &TopDocs::with_limit(limit.clamp(1, 200)).order_by_score()).map_err(err)?;
        let mut hits = Vec::with_capacity(top.len());
        for (score, addr) in top {
            let d: TantivyDocument = searcher.doc(addr).map_err(err)?;
            let text = |field: Field| d.get_first(field).and_then(|v| v.as_str()).map(str::to_string);
            let num = |field: Field| d.get_first(field).and_then(|v| v.as_u64()).unwrap_or(1) as u32;
            let content = text(f.content).unwrap_or_default();
            hits.push(SearchHit {
                location: CodeLocation {
                    path: text(f.path).unwrap_or_default(),
                    lines: LineRange::new(num(f.start).max(1), num(f.end).max(1)),
                },
                snippet: truncate(&content, 1200),
                score,
                symbol_id: text(f.symbol),
            });
        }
        Ok(hits)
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

    fn d(path: &str, start: u32, sym: Option<&str>, content: &str) -> IndexDoc {
        IndexDoc { path: path.into(), start_line: start, end_line: start + 3, symbol_key: sym.map(String::from), content: content.into() }
    }

    #[test]
    fn index_search_replace_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let idx = RepoSearchIndex::open_or_create(dir.path()).unwrap();
        assert!(RepoSearchIndex::exists(dir.path()));
        idx.rebuild(&[
            d("src/user.rs", 1, Some("src/user.rs::get_user_by_id"), "fn get_user_by_id(id: u64) -> User { db.users.find(id) }"),
            d("src/user.rs", 6, Some("src/user.rs::delete_account"), "fn delete_account() { let u = get_user_by_id(1); audit.log(u) }"),
            d("web/chart.ts", 1, None, "export function renderLegend(chart) { return chart.legend }"),
        ])
        .unwrap();
        assert_eq!(idx.num_docs(), 3);

        // camelCase query finds the snake_case definition, which ranks first (ident boost).
        let hits = idx.search("getUserById", 10).unwrap();
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert_eq!(hits[0].location.lines.start, 1);
        assert_eq!(hits[0].symbol_id.as_deref(), Some("src/user.rs::get_user_by_id"));
        assert_eq!(idx.search("legend", 10).unwrap()[0].location.path, "web/chart.ts");
        assert!(idx.search("nothingmatches", 10).unwrap().is_empty());
        assert!(idx.search("!!! ---", 10).unwrap().is_empty());

        // Replacing a path drops its old docs.
        idx.replace_paths(&["web/chart.ts".into()], &[d("web/chart.ts", 1, None, "export const palette = []")]).unwrap();
        assert!(idx.search("legend", 10).unwrap().is_empty());
        assert_eq!(idx.search("palette", 10).unwrap().len(), 1);
        idx.replace_paths(&["src/user.rs".into()], &[]).unwrap();
        assert_eq!(idx.num_docs(), 1);

        drop(idx);
        let again = RepoSearchIndex::open_or_create(dir.path()).unwrap();
        assert_eq!(again.search("palette", 10).unwrap().len(), 1, "persisted on disk");
    }
}
