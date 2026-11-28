//! Symbol-aligned search chunks.

use mantis_core::{ParsedFile, Symbol};
use serde::{Deserialize, Serialize};

/// Upper bound on chunk length (lines).
pub const CHUNK_MAX_LINES: u32 = 80;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chunk {
    pub path: String,
    /// Inclusive, 1-based.
    pub start_line: u32,
    pub end_line: u32,
    /// Symbol this chunk belongs to; `None` for top-level gap chunks
    /// (imports, module docs, glue code).
    pub symbol_key: Option<String>,
    pub content: String,
}

struct Cutter<'a> {
    path: &'a str,
    lines: Vec<&'a str>,
    out: Vec<Chunk>,
}

impl Cutter<'_> {
    fn emit(&mut self, start: u32, end: u32, key: Option<&str>, skip_blank: bool) {
        let n = self.lines.len() as u32;
        let end = end.min(n);
        if start == 0 || start > end {
            return;
        }
        let mut s = start;
        while s <= end {
            let e = (s + CHUNK_MAX_LINES - 1).min(end);
            let slice = &self.lines[(s - 1) as usize..e as usize];
            if !(skip_blank && slice.iter().all(|l| l.trim().is_empty())) {
                // Trim blank lines at the edges of gap chunks.
                let (mut a, mut b) = (s, e);
                if skip_blank {
                    while a < b && self.lines[(a - 1) as usize].trim().is_empty() {
                        a += 1;
                    }
                    while b > a && self.lines[(b - 1) as usize].trim().is_empty() {
                        b -= 1;
                    }
                }
                self.out.push(Chunk {
                    path: self.path.to_string(),
                    start_line: a,
                    end_line: b,
                    symbol_key: key.map(str::to_string),
                    content: self.lines[(a - 1) as usize..b as usize].join("\n"),
                });
            }
            s = e + 1;
        }
    }

    /// Chunk lines `[start, end]` given candidate symbols inside that range.
    /// `owner` is the enclosing symbol (gap chunks inside it carry its key).
    fn range(&mut self, start: u32, end: u32, symbols: &[&Symbol], owner: Option<&str>) {
        // Top-level symbols in this range: not contained in another candidate.
        let mut tops: Vec<&Symbol> = Vec::new();
        for s in symbols {
            let r = s.location.lines;
            if r.start < start || r.end > end {
                continue;
            }
            if tops.last().is_some_and(|t| t.location.lines.end >= r.start) {
                continue; // nested in (or overlapping) the previous top-level symbol
            }
            tops.push(s);
        }
        let mut cursor = start;
        for t in tops {
            let r = t.location.lines;
            if r.start > cursor {
                self.emit(cursor, r.start - 1, owner, true);
            }
            if r.len() <= CHUNK_MAX_LINES {
                self.emit(r.start, r.end, Some(&t.id), false);
            } else {
                let inner: Vec<&Symbol> = symbols
                    .iter()
                    .copied()
                    .filter(|s| s.id != t.id && r.start <= s.location.lines.start && s.location.lines.end <= r.end)
                    .filter(|s| !(s.location.lines.start == r.start && s.location.lines.end == r.end))
                    .collect();
                if inner.is_empty() {
                    self.emit(r.start, r.end, Some(&t.id), false);
                } else {
                    self.range(r.start, r.end, &inner, Some(&t.id));
                }
            }
            cursor = r.end + 1;
        }
        if cursor <= end {
            self.emit(cursor, end, owner, true);
        }
    }
}

/// Split a file into chunks of at most [`CHUNK_MAX_LINES`] lines aligned to
/// symbols: each symbol that fits becomes one chunk; larger containers are
/// split into their members plus header/footer gap chunks; code between
/// symbols becomes gap chunks. Whitespace-only gaps are dropped.
pub fn chunk_file(parsed: &ParsedFile, source: &str) -> Vec<Chunk> {
    let lines: Vec<&str> = source.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }
    let mut symbols: Vec<&Symbol> = parsed.symbols.iter().collect();
    // Outer symbols first at equal start so containment works.
    symbols.sort_by(|a, b| {
        a.location.lines.start.cmp(&b.location.lines.start).then(b.location.lines.end.cmp(&a.location.lines.end))
    });
    let mut cutter = Cutter { path: &parsed.path, lines, out: Vec::new() };
    let n = cutter.lines.len() as u32;
    cutter.range(1, n, &symbols, None);
    cutter.out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_file;

    #[test]
    fn chunks_align_to_symbols_and_split_large_containers() {
        let mut src = String::from("use std::fmt;\n\n");
        src.push_str("fn small() {\n    1;\n}\n\n");
        src.push_str("impl Big {\n");
        for i in 0..3 {
            src.push_str(&format!("    fn m{i}() {{\n"));
            for _ in 0..30 {
                src.push_str("        work();\n");
            }
            src.push_str("    }\n");
        }
        src.push_str("}\n\nfn huge() {\n");
        for _ in 0..170 {
            src.push_str("    x();\n");
        }
        src.push_str("}\n");
        let parsed = parse_file("a.rs", &src);
        let chunks = chunk_file(&parsed, &src);
        assert!(chunks.iter().all(|c| c.end_line - c.start_line < CHUNK_MAX_LINES));
        assert_eq!(chunks[0].symbol_key, None);
        assert_eq!((chunks[0].start_line, chunks[0].end_line), (1, 1));
        assert_eq!(chunks[0].content, "use std::fmt;");
        assert_eq!(chunks[1].symbol_key.as_deref(), Some("a.rs::small"));
        assert_eq!((chunks[1].start_line, chunks[1].end_line), (3, 5));
        // impl Big (>80 lines) is split: header, 3 methods, closing brace.
        let impl_key = Some("a.rs::impl Big".to_string());
        let methods: Vec<_> = chunks.iter().filter(|c| c.symbol_key.as_deref().is_some_and(|k| k.starts_with("a.rs::Big::m"))).collect();
        assert_eq!(methods.len(), 3);
        assert_eq!(chunks.iter().filter(|c| c.symbol_key == impl_key).count(), 2);
        // huge (172 lines) => 3 windows, all keyed to it.
        let huge: Vec<_> = chunks.iter().filter(|c| c.symbol_key.as_deref() == Some("a.rs::huge")).collect();
        assert_eq!(huge.len(), 3);
        assert_eq!(huge[2].end_line, src.lines().count() as u32);
        // Coverage: every non-blank line is in exactly one chunk.
        for (i, line) in src.lines().enumerate() {
            let ln = i as u32 + 1;
            let n = chunks.iter().filter(|c| c.start_line <= ln && ln <= c.end_line).count();
            if !line.trim().is_empty() {
                assert_eq!(n, 1, "line {ln} {line:?}");
            }
        }
    }

    #[test]
    fn unknown_language_becomes_gap_chunks() {
        let src = (1..=100).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        let parsed = parse_file("notes.txt", &src);
        let chunks = chunk_file(&parsed, &src);
        assert_eq!(chunks.len(), 2);
        assert_eq!((chunks[1].start_line, chunks[1].end_line), (81, 100));
        assert!(chunk_file(&parse_file("e.txt", ""), "").is_empty());
    }
}
