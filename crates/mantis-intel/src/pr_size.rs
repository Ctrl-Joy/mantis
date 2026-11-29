//! PR size analysis and split suggestions (Graphite-style small-PR nudges).
//!
//! * Size = additions + deletions over reviewed files (ignored and
//!   `linguist-generated` files are excluded before this runs).
//! * A split groups changed files by module (two leading directories), keeps
//!   test files with the module they test, merges tiny groups, and orders the
//!   groups by the import graph so every part only depends on earlier parts —
//!   i.e. a stack. Each part comes with `gt split --by-file` pathspecs.

use crate::retrieval::is_test_path;
use mantis_core::{ChangeSet, ParsedFile, PrSizeReport, SizeBucket, SplitPart};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Parts smaller than this many lines are merged into a related part.
const MIN_PART_LINES: u32 = 40;
/// Never suggest more than this many parts.
const MAX_PARTS: usize = 6;

/// `linguist-generated` rules of a `.gitattributes` file, evaluated like git:
/// for each path the last line that mentions the attribute decides. Lines that
/// unset it (`-linguist-generated`, `!linguist-generated`,
/// `linguist-generated=false`) override earlier lines that set it.
pub struct LinguistGenerated {
    rules: Vec<(crate::PathMatcher, bool)>,
}

impl LinguistGenerated {
    pub fn parse(gitattributes: &str) -> Self {
        let mut rules = Vec::new();
        for line in gitattributes.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.split_whitespace();
            let Some(pattern) = parts.next() else { continue };
            // Negative patterns are not allowed in .gitattributes.
            if pattern.starts_with('!') {
                continue;
            }
            let state = parts.fold(None, |state, a| match a {
                "linguist-generated" | "linguist-generated=true" => Some(true),
                "-linguist-generated" | "!linguist-generated" | "linguist-generated=false" => Some(false),
                _ => state,
            });
            let Some(state) = state else { continue };
            let Some(glob) = glob_of(pattern) else { continue };
            rules.push((crate::PathMatcher::new(&[glob]), state));
        }
        Self { rules }
    }

    /// Whether `path` is marked generated after all rules are applied.
    pub fn is_generated(&self, path: &str) -> bool {
        self.rules.iter().rev().find(|(m, _)| m.is_match(path)).is_some_and(|(_, state)| *state)
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }
}

/// gitattributes pattern → glob, with git's rules: a pattern with no slash
/// matches the file name at any depth; one with a slash (leading or inside) is
/// relative to the repository root, so `/schema.rs` matches only the root file.
/// A pattern ending in `/` names a directory, and git does not apply
/// attributes recursively from one (`dir/**` does that), so it marks no file:
/// `None`.
fn glob_of(pattern: &str) -> Option<String> {
    (!pattern.ends_with('/')).then(|| pattern.to_string())
}

fn module_of(path: &str) -> String {
    let dirs: Vec<&str> = path.split('/').collect();
    match dirs.len() {
        0 | 1 => ".".into(),
        2 => dirs[0].to_string(),
        _ => format!("{}/{}", dirs[0], dirs[1]),
    }
}

fn stem(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let base = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    base.trim_start_matches("test_").trim_end_matches("_test").trim_end_matches("_spec").to_string()
}

/// Size report for a change set. `excluded_files` = changed files filtered out
/// before review; `parsed` = indexed files (for import edges).
pub fn analyze(changes: &ChangeSet, excluded_files: u32, parsed: &[ParsedFile], large_lines: u32, large_files: u32) -> PrSizeReport {
    let additions: u32 = changes.files.iter().map(|f| f.additions).sum();
    let deletions: u32 = changes.files.iter().map(|f| f.deletions).sum();
    let lines = additions + deletions;
    let files = changes.files.len() as u32;
    let large = (large_lines > 0 && lines > large_lines) || (large_files > 0 && files > large_files);
    let split = if large { suggest_split(changes, parsed) } else { vec![] };
    PrSizeReport { lines, additions, deletions, files, excluded_files, bucket: SizeBucket::for_lines(lines), large, split }
}

fn suggest_split(changes: &ChangeSet, parsed: &[ParsedFile]) -> Vec<SplitPart> {
    let size: HashMap<&str, u32> = changes.files.iter().map(|f| (f.path.as_str(), f.additions + f.deletions)).collect();
    let changed: HashSet<&str> = size.keys().copied().collect();
    let imports: HashMap<&str, Vec<&str>> = parsed
        .iter()
        .filter(|p| changed.contains(p.path.as_str()))
        .map(|p| (p.path.as_str(), p.imports.iter().filter_map(|i| i.resolved_path.as_deref()).filter(|r| changed.contains(r)).collect()))
        .collect();

    // 1. Group non-test files by module.
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut tests = Vec::new();
    for f in &changes.files {
        if is_test_path(&f.path) {
            tests.push(f.path.clone());
        } else {
            groups.entry(module_of(&f.path)).or_default().push(f.path.clone());
        }
    }
    // 2. Tests go with the module they import, else the module whose file matches their name.
    for t in tests {
        let by_import = imports.get(t.as_str()).and_then(|deps| deps.iter().find(|d| !is_test_path(d)).map(|d| module_of(d)));
        let by_name = || {
            let s = stem(&t);
            groups.iter().find(|(_, fs)| fs.iter().any(|f| stem(f) == s)).map(|(m, _)| m.clone())
        };
        let target = by_import.filter(|m| groups.contains_key(m)).or_else(by_name).unwrap_or_else(|| module_of(&t));
        groups.entry(target).or_default().push(t);
    }

    let lines_of = |fs: &[String]| fs.iter().map(|f| size.get(f.as_str()).copied().unwrap_or(0)).sum::<u32>();
    let group_of = |groups: &BTreeMap<String, Vec<String>>, path: &str| {
        groups.iter().find(|(_, fs)| fs.iter().any(|f| f == path)).map(|(m, _)| m.clone())
    };
    let deps_of = |groups: &BTreeMap<String, Vec<String>>, m: &str| -> HashSet<String> {
        groups[m]
            .iter()
            .flat_map(|f| imports.get(f.as_str()).cloned().unwrap_or_default())
            .filter_map(|d| group_of(groups, d))
            .filter(|g| g != m)
            .collect()
    };

    // 3. Merge tiny groups (and cap the count) into the group they depend on, else the smallest.
    loop {
        let small = groups.iter().filter(|(_, fs)| lines_of(fs) < MIN_PART_LINES).map(|(m, _)| m.clone()).next();
        let victim = match small {
            Some(m) if groups.len() > 1 => m,
            _ if groups.len() > MAX_PARTS => groups.iter().min_by_key(|(_, fs)| lines_of(fs)).map(|(m, _)| m.clone()).unwrap(),
            _ => break,
        };
        let deps = deps_of(&groups, &victim);
        let into = deps
            .into_iter()
            .next()
            .or_else(|| groups.iter().filter(|(m, _)| **m != victim).min_by_key(|(_, fs)| lines_of(fs)).map(|(m, _)| m.clone()));
        let Some(into) = into else { break };
        let moved = groups.remove(&victim).unwrap_or_default();
        groups.entry(into).or_default().extend(moved);
    }
    if groups.len() < 2 {
        return vec![];
    }

    // 4. Order: dependencies first (Kahn), ties by name; cycles fall back to name order.
    let names: Vec<String> = groups.keys().cloned().collect();
    let deps: HashMap<String, HashSet<String>> = names.iter().map(|m| (m.clone(), deps_of(&groups, m))).collect();
    let mut order: Vec<String> = Vec::new();
    let mut remaining: Vec<String> = names.clone();
    while !remaining.is_empty() {
        let next = remaining.iter().position(|m| deps[m].iter().all(|d| order.contains(d) || !remaining.contains(d))).unwrap_or(0);
        order.push(remaining.remove(next));
    }

    order
        .iter()
        .map(|m| {
            let mut files = groups[m].clone();
            files.sort();
            // `<module>/**` when every changed file under the module is in this part, plus the extras.
            let prefix = format!("{m}/");
            let under: Vec<&str> = changes.files.iter().map(|f| f.path.as_str()).filter(|p| m != "." && p.starts_with(&prefix)).collect();
            let pathspecs = if !under.is_empty() && under.iter().all(|p| files.iter().any(|f| f == p)) {
                let mut v = vec![format!("{m}/**")];
                v.extend(files.iter().filter(|f| !f.starts_with(&prefix)).cloned());
                v
            } else {
                files.clone()
            };
            let depends_on = deps[m].iter().filter_map(|d| order.iter().position(|o| o == d)).collect::<Vec<_>>();
            let mut depends_on = depends_on;
            depends_on.sort_unstable();
            let has_tests = files.iter().any(|f| is_test_path(f));
            let title = format!(
                "{}{}",
                if m == "." { "repository root".to_string() } else { format!("`{m}`") },
                if has_tests { " (with its tests)" } else { "" }
            );
            SplitPart { title, lines: lines_of(&files), files, depends_on, pathspecs }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mantis_core::{FileChangeKind, FileDiff, ImportRef, Language};

    fn fd(path: &str, add: u32) -> FileDiff {
        FileDiff {
            path: path.into(),
            old_path: None,
            change: FileChangeKind::Modified,
            is_binary: false,
            additions: add,
            deletions: 0,
            hunks: vec![],
        }
    }

    fn pf(path: &str, imports: &[&str]) -> ParsedFile {
        ParsedFile {
            path: path.into(),
            language: Language::JavaScript,
            content_hash: String::new(),
            line_count: 10,
            symbols: vec![],
            imports: imports.iter().map(|i| ImportRef { raw: i.to_string(), line: 1, resolved_path: Some(i.to_string()) }).collect(),
            calls: vec![],
            parse_errors: 0,
        }
    }

    #[test]
    fn buckets_and_thresholds() {
        let cs = ChangeSet { base_sha: "b".into(), head_sha: "h".into(), files: vec![fd("a.rs", 30)] };
        let r = analyze(&cs, 2, &[], 500, 10);
        assert_eq!((r.lines, r.bucket, r.large, r.excluded_files), (30, SizeBucket::XS, false, 2));
        assert!(r.split.is_empty());
        assert_eq!(SizeBucket::for_lines(200), SizeBucket::S);
        assert_eq!(SizeBucket::for_lines(501), SizeBucket::L);
        assert_eq!(SizeBucket::for_lines(5000), SizeBucket::XL);
    }

    #[test]
    fn split_follows_modules_tests_and_dependencies() {
        let cs = ChangeSet {
            base_sha: "b".into(),
            head_sha: "h".into(),
            files: vec![
                fd("src/api/routes.js", 300),
                fd("src/api/handlers.js", 150),
                fd("src/billing/discount.js", 250),
                fd("src/billing/tax.js", 100),
                fd("test/discount.test.js", 120),
                fd("docs/billing.md", 5),
            ],
        };
        let parsed =
            vec![pf("src/api/handlers.js", &["src/billing/discount.js"]), pf("test/discount.test.js", &["src/billing/discount.js"])];
        let r = analyze(&cs, 0, &parsed, 500, 10);
        assert!(r.large);
        assert_eq!(r.split.len(), 2, "{:#?}", r.split);
        // billing first: api depends on it.
        assert_eq!(r.split[0].pathspecs[0], "src/billing/**");
        assert!(r.split[0].pathspecs.contains(&"test/discount.test.js".to_string()));
        assert!(r.split[0].files.contains(&"test/discount.test.js".to_string()), "test travels with billing");
        assert!(r.split[0].title.contains("with its tests"));
        assert_eq!(r.split[1].depends_on, vec![0]);
        assert!(PrSizeReport::gt_command(&r.split[1]).starts_with("gt split --by-file 'src/api/**'"));
        let total: u32 = r.split.iter().map(|p| p.lines).sum();
        assert_eq!(total, r.lines);
    }

    #[test]
    fn gitattributes_generated_patterns() {
        let ga = "# comment\n*.pb.go linguist-generated=true\napi/gen/ linguist-generated\nproto/** linguist-generated\n\
                  /docs/** linguist-documentation\nweb/schema.ts linguist-generated -diff\n/schema.rs linguist-generated\n";
        let g = LinguistGenerated::parse(ga);
        for p in ["x/y.pb.go", "proto/a/b.rs", "web/schema.ts", "schema.rs"] {
            assert!(g.is_generated(p), "{p}");
        }
        // `api/gen/` is directory-only: git does not apply it to files below it.
        // `/schema.rs` is anchored to the root.
        for p in ["docs/a.md", "web/other.ts", "src/main.rs", "api/gen/a.rs", "src/schema.rs"] {
            assert!(!g.is_generated(p), "{p}");
        }
    }

    #[test]
    fn later_gitattributes_lines_unset_generated() {
        let g = LinguistGenerated::parse(
            "vendor/** linguist-generated=true\nvendor/critical.rs -linguist-generated\nvendor/b.rs linguist-generated=false\nvendor/c.rs !linguist-generated\n",
        );
        assert!(g.is_generated("vendor/lib.rs"));
        for p in ["vendor/critical.rs", "vendor/b.rs", "vendor/c.rs"] {
            assert!(!g.is_generated(p), "{p}");
        }
        // And a later line can set it again.
        assert!(LinguistGenerated::parse("a.rs -linguist-generated\na.rs linguist-generated\n").is_generated("a.rs"));
    }
}
