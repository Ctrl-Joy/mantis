//! Benchmark cases: one small pull request each, with ground truth.
//! Format: see `bench/cases/README.md`.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseFile {
    pub path: String,
    #[serde(default)]
    pub base: Option<String>,
    pub head: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlantedBug {
    pub path: String,
    pub line_contains: String,
    pub categories: Vec<String>,
    pub severity: String,
    pub summary: String,
    /// Resolved 1-based head line (filled by [`load_dir`]).
    #[serde(default)]
    pub line: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Case {
    pub id: String,
    pub language: String,
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub files: Vec<CaseFile>,
    #[serde(default)]
    pub bugs: Vec<PlantedBug>,
}

impl Case {
    pub fn is_clean(&self) -> bool {
        self.kind == "clean"
    }
}

/// Load and validate every `*.toml` case in `dir`, sorted by id.
pub fn load_dir(dir: &Path) -> Result<Vec<Case>> {
    let mut cases = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    entries.sort();
    for p in entries {
        let text = std::fs::read_to_string(&p)?;
        let mut c: Case = toml::from_str(&text).with_context(|| format!("parsing {}", p.display()))?;
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        if c.id != stem {
            bail!("{}: id {:?} does not match file name", p.display(), c.id);
        }
        match (c.kind.as_str(), c.bugs.len()) {
            ("bug", 1) | ("clean", 0) => {}
            (k, n) => bail!("{}: kind {k:?} with {n} bugs", c.id),
        }
        for b in &mut c.bugs {
            let f = c.files.iter().find(|f| f.path == b.path).with_context(|| format!("{}: bug path {} not in files", c.id, b.path))?;
            let hits: Vec<usize> = f.head.lines().enumerate().filter(|(_, l)| l.contains(&b.line_contains)).map(|(i, _)| i).collect();
            if hits.len() != 1 {
                bail!("{}: line_contains {:?} matches {} lines", c.id, b.line_contains, hits.len());
            }
            b.line = hits[0] as u32 + 1;
        }
        cases.push(c);
    }
    Ok(cases)
}

/// Content hash of the case set (reported with every result, so runs are comparable).
pub fn cases_digest(cases: &[Case]) -> String {
    let mut h = Sha256::new();
    for c in cases {
        h.update(serde_json::to_vec(c).unwrap_or_default());
    }
    hex::encode(&h.finalize()[..12])
}
