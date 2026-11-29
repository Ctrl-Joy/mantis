//! Incremental indexing: decide what to (re)parse, parse in parallel, resolve
//! imports against the repository file list, and cut search chunks.

mod chunk;
mod imports;

pub use chunk::{chunk_file, Chunk, CHUNK_MAX_LINES};
pub use imports::resolve_imports;

use mantis_core::{content_hash, ParsedFile, Result};
use mantis_git::GitRepo;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::parser::parse_file;

/// What was indexed last time (persisted by the caller).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PreviousIndex {
    pub sha: String,
    /// path -> `ParsedFile::content_hash`
    pub file_hashes: HashMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexLimits {
    /// Files larger than this are skipped (default 1 MiB).
    pub max_file_bytes: u64,
    /// Hard cap on the number of files parsed in one run.
    pub max_files: usize,
}

impl Default for IndexLimits {
    fn default() -> Self {
        Self { max_file_bytes: 1024 * 1024, max_files: 50_000 }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IndexPlan {
    /// Files that are new or whose content changed since `prev`.
    pub to_parse: Vec<String>,
    /// Files present in `prev` that are gone (or are now skipped).
    pub removed: Vec<String>,
    /// Files whose content is identical to `prev`.
    pub unchanged: Vec<String>,
    /// `(path, reason)` for files that are never indexed.
    pub skipped: Vec<(String, String)>,
}

/// Directory names that hold vendored, generated or build output.
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "vendor",
    ".git",
    "__pycache__",
    ".venv",
    "venv",
    ".tox",
    ".next",
    "bower_components",
    ".mypy_cache",
    ".pytest_cache",
    ".gradle",
];

const BINARY_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "bmp", "ico", "webp", "tiff", "psd", "pdf", "zip", "gz", "tgz", "bz2", "xz", "7z", "rar", "jar", "war",
    "class", "so", "dylib", "dll", "exe", "bin", "o", "a", "lib", "wasm", "woff", "woff2", "ttf", "otf", "eot", "mp3", "mp4", "mov", "avi",
    "webm", "wav", "flac", "ogg", "sqlite", "db", "pyc", "pyo", "node", "dat", "pack", "idx",
];

const LOCKFILES: &[&str] = &[
    "Cargo.lock",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "poetry.lock",
    "Pipfile.lock",
    "go.sum",
    "composer.lock",
    "Gemfile.lock",
    "bun.lockb",
    "uv.lock",
];

/// Why a path is never indexed, judged from the path alone.
pub fn skip_reason(path: &str) -> Option<&'static str> {
    let mut parts = path.split('/');
    let file = parts.next_back().unwrap_or(path);
    if path.split('/').rev().skip(1).any(|d| SKIP_DIRS.contains(&d)) {
        return Some("vendored");
    }
    if LOCKFILES.contains(&file) {
        return Some("lockfile");
    }
    let lower = file.to_ascii_lowercase();
    if lower.ends_with(".min.js") || lower.ends_with(".min.css") || lower.ends_with("-min.js") || lower.ends_with(".bundle.js") {
        return Some("minified");
    }
    if lower.ends_with(".pb.go") || lower.ends_with("_pb2.py") || lower.contains(".generated.") || lower.ends_with(".snap") {
        return Some("generated");
    }
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    if BINARY_EXTS.contains(&ext) {
        return Some("binary");
    }
    None
}

/// Content-based checks: NUL bytes => binary; very long average lines in
/// JS/CSS => minified.
pub fn content_skip_reason(path: &str, bytes: &[u8]) -> Option<&'static str> {
    let head = &bytes[..bytes.len().min(8000)];
    if head.contains(&0) {
        return Some("binary");
    }
    let lower = path.to_ascii_lowercase();
    if [".js", ".mjs", ".cjs", ".css"].iter().any(|e| lower.ends_with(e)) && bytes.len() > 4096 {
        let lines = bytecount_lines(bytes).max(1);
        if bytes.len() / lines > 400 {
            return Some("minified");
        }
    }
    None
}

fn bytecount_lines(b: &[u8]) -> usize {
    b.iter().filter(|&&c| c == b'\n').count() + 1
}

/// Decide which files of `sha` need parsing, given the previous index.
pub fn plan(git: &GitRepo, sha: &str, prev: Option<&PreviousIndex>, limits: &IndexLimits) -> Result<IndexPlan> {
    let entries = git.list_files(sha)?;
    let mut plan = IndexPlan::default();
    let mut candidates: Vec<String> = Vec::new();
    for e in entries {
        if let Some(r) = skip_reason(&e.path) {
            plan.skipped.push((e.path, r.to_string()));
        } else if e.size > limits.max_file_bytes {
            plan.skipped.push((e.path, "too_large".to_string()));
        } else {
            candidates.push(e.path);
        }
    }

    // Paths changed since the previous index (cheap tree diff). If the old sha
    // is gone (force-push, gc) fall back to comparing content hashes.
    let changed: Option<HashSet<String>> = prev.and_then(|p| {
        git.changed_paths(&p.sha, sha).ok().map(|c| c.into_iter().flat_map(|c| std::iter::once(c.path).chain(c.old_path)).collect())
    });

    let mut need_read: Vec<String> = Vec::new();
    for path in candidates {
        match (prev, &changed) {
            (Some(p), Some(ch)) if p.file_hashes.contains_key(&path) && !ch.contains(&path) => plan.unchanged.push(path),
            _ => need_read.push(path),
        }
    }

    // Read candidates in batches for binary / minified detection and hash compare.
    for batch in need_read.chunks(256) {
        let contents = git.read_files(sha, batch)?;
        for (path, bytes) in batch.iter().zip(contents) {
            let Some(bytes) = bytes else { continue };
            if let Some(r) = content_skip_reason(path, &bytes) {
                plan.skipped.push((path.clone(), r.to_string()));
                continue;
            }
            let unchanged = prev.and_then(|p| p.file_hashes.get(path)).is_some_and(|h| *h == content_hash(&bytes));
            if unchanged {
                plan.unchanged.push(path.clone());
            } else if plan.to_parse.len() >= limits.max_files {
                plan.skipped.push((path.clone(), "max_files".to_string()));
            } else {
                plan.to_parse.push(path.clone());
            }
        }
    }

    if let Some(p) = prev {
        let live: HashSet<&str> = plan.to_parse.iter().chain(plan.unchanged.iter()).map(String::as_str).collect();
        plan.removed = p.file_hashes.keys().filter(|k| !live.contains(k.as_str())).cloned().collect();
        plan.removed.sort();
    }
    plan.to_parse.sort();
    plan.unchanged.sort();
    plan.skipped.sort();
    Ok(plan)
}

/// Read and parse `paths` at `sha` in parallel. Missing paths are dropped.
/// Synchronous and CPU-bound: call from `spawn_blocking`.
pub fn parse_files(
    git: &GitRepo,
    sha: &str,
    paths: &[String],
    on_progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<Vec<(ParsedFile, String)>> {
    let total = paths.len();
    let done = AtomicUsize::new(0);
    let mut out = Vec::with_capacity(total);
    for batch in paths.chunks(512) {
        let contents = git.read_files(sha, batch)?;
        let parsed: Vec<(ParsedFile, String)> = batch
            .par_iter()
            .zip(contents.into_par_iter())
            .filter_map(|(path, bytes)| {
                let result = bytes.map(|b| {
                    let source = match String::from_utf8(b) {
                        Ok(s) => s,
                        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
                    };
                    (parse_file(path, &source), source)
                });
                let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                on_progress(n, total);
                result
            })
            .collect();
        out.extend(parsed);
    }
    Ok(out)
}
