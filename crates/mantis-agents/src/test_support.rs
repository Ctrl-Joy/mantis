//! In-memory fakes for tests and local tooling: [`FakeCodeContext`] (files
//! at base/head, crude regex symbol extraction, explicit call edges),
//! [`RecordingSink`], [`FakeExecutor`] and a line diff builder.

use crate::orchestrator::analysis::{definition_on_line, signature_from};
use async_trait::async_trait;
use mantis_core::*;
use std::collections::HashMap;
use std::sync::Mutex;

/// Line-level diff (LCS) of `base` → `head` as a `FileDiff` with 3 lines of context.
pub fn make_file_diff(path: &str, base: Option<&str>, head: Option<&str>) -> FileDiff {
    let a: Vec<&str> = base.map(|b| b.lines().collect()).unwrap_or_default();
    let b: Vec<&str> = head.map(|h| h.lines().collect()).unwrap_or_default();
    let (n, m) = (a.len(), b.len());
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] { dp[i + 1][j + 1] + 1 } else { dp[i + 1][j].max(dp[i][j + 1]) };
        }
    }
    let mut ops: Vec<DiffLine> = vec![];
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            ops.push(DiffLine {
                kind: DiffLineKind::Context,
                old_line: Some(i as u32 + 1),
                new_line: Some(j as u32 + 1),
                content: a[i].into(),
            });
            i += 1;
            j += 1;
        } else if j < m && (i >= n || dp[i][j + 1] >= dp[i + 1][j]) {
            ops.push(DiffLine { kind: DiffLineKind::Added, old_line: None, new_line: Some(j as u32 + 1), content: b[j].into() });
            j += 1;
        } else {
            ops.push(DiffLine { kind: DiffLineKind::Removed, old_line: Some(i as u32 + 1), new_line: None, content: a[i].into() });
            i += 1;
        }
    }
    // Group into hunks with 3 lines of context.
    let changed: Vec<usize> = ops.iter().enumerate().filter(|(_, l)| l.kind != DiffLineKind::Context).map(|(k, _)| k).collect();
    let mut hunks = vec![];
    let mut k = 0;
    while k < changed.len() {
        let start = changed[k].saturating_sub(3);
        let mut end = (changed[k] + 3).min(ops.len() - 1);
        while k + 1 < changed.len() && changed[k + 1] <= end + 3 {
            k += 1;
            end = (changed[k] + 3).min(ops.len() - 1);
        }
        let lines: Vec<DiffLine> = ops[start..=end].to_vec();
        let old_start = lines.iter().find_map(|l| l.old_line).unwrap_or(0);
        let new_start = lines.iter().find_map(|l| l.new_line).unwrap_or(0);
        let old_lines = lines.iter().filter(|l| l.kind != DiffLineKind::Added).count() as u32;
        let new_lines = lines.iter().filter(|l| l.kind != DiffLineKind::Removed).count() as u32;
        hunks.push(Hunk {
            old_start,
            old_lines,
            new_start,
            new_lines,
            header: format!("-{old_start},{old_lines} +{new_start},{new_lines}"),
            lines,
        });
        k += 1;
    }
    let additions = ops.iter().filter(|l| l.kind == DiffLineKind::Added).count() as u32;
    let deletions = ops.iter().filter(|l| l.kind == DiffLineKind::Removed).count() as u32;
    FileDiff {
        path: path.into(),
        old_path: None,
        change: match (base, head) {
            (None, _) => FileChangeKind::Added,
            (_, None) => FileChangeKind::Deleted,
            _ => FileChangeKind::Modified,
        },
        is_binary: false,
        additions,
        deletions,
        hunks,
    }
}

/// Crude symbol extraction (functions/methods via `definition_on_line`, end by braces/indentation).
pub fn extract_symbols(path: &str, content: &str) -> Vec<Symbol> {
    let lang = Language::from_path(path);
    let lines: Vec<&str> = content.lines().collect();
    let mut out = vec![];
    for (i, l) in lines.iter().enumerate() {
        let Some((name, exported)) = definition_on_line(l, lang) else { continue };
        let end = if lang == Language::Python {
            let ind = l.len() - l.trim_start().len();
            let mut e = i;
            for (k, x) in lines.iter().enumerate().skip(i + 1) {
                if x.trim().is_empty() {
                    continue;
                }
                if x.len() - x.trim_start().len() <= ind {
                    break;
                }
                e = k;
            }
            e
        } else {
            let mut depth = 0i32;
            let mut opened = false;
            let mut e = i;
            for (k, x) in lines.iter().enumerate().skip(i) {
                for c in x.chars() {
                    match c {
                        '{' => {
                            depth += 1;
                            opened = true;
                        }
                        '}' => depth -= 1,
                        _ => {}
                    }
                }
                e = k;
                if opened && depth <= 0 {
                    break;
                }
            }
            e
        };
        let indented = l.starts_with(' ') || l.starts_with('\t');
        out.push(Symbol {
            id: format!("{path}::{name}"),
            name: name.clone(),
            qualified_name: name,
            kind: if indented { SymbolKind::Method } else { SymbolKind::Function },
            language: lang,
            location: CodeLocation { path: path.into(), lines: LineRange::new(i as u32 + 1, end as u32 + 1) },
            signature: Some(signature_from(&lines, i)),
            doc: None,
            parent: None,
            exported,
        });
    }
    out
}

#[derive(Default)]
pub struct FakeCodeContext {
    pub head: HashMap<String, String>,
    pub base: HashMap<String, String>,
    pub symbols: HashMap<String, Vec<Symbol>>,
    pub edges: Vec<Edge>,
    pub importers: HashMap<String, Vec<String>>,
    pub related_tests: HashMap<String, Vec<String>>,
    pub knowledge: RepoKnowledge,
}

impl FakeCodeContext {
    pub fn new() -> Self {
        Self::default()
    }
    /// Add a file at base and/or head; symbols at head are auto-extracted.
    pub fn file(mut self, path: &str, base: Option<&str>, head: Option<&str>) -> Self {
        if let Some(b) = base {
            self.base.insert(path.into(), b.into());
        }
        if let Some(h) = head {
            self.head.insert(path.into(), h.into());
            self.symbols.insert(path.into(), extract_symbols(path, h));
        }
        self
    }
    pub fn edge(mut self, e: Edge) -> Self {
        self.edges.push(e);
        self
    }
    /// ChangeSet over every file whose base and head differ.
    pub fn change_set(&self) -> ChangeSet {
        let mut paths: Vec<&String> = self.head.keys().chain(self.base.keys()).collect();
        paths.sort();
        paths.dedup();
        let files = paths
            .into_iter()
            .filter(|p| self.head.get(*p) != self.base.get(*p))
            .map(|p| make_file_diff(p, self.base.get(p).map(|s| s.as_str()), self.head.get(p).map(|s| s.as_str())))
            .collect();
        ChangeSet { base_sha: "base".into(), head_sha: "head".into(), files }
    }
}

#[async_trait]
impl CodeContext for FakeCodeContext {
    fn repo_id(&self) -> RepoId {
        RepoId(uuid::Uuid::nil())
    }
    fn revision(&self) -> &str {
        "head"
    }
    async fn read_file(&self, path: &str) -> Result<Option<String>> {
        Ok(self.head.get(path).cloned())
    }
    async fn read_lines(&self, path: &str, lines: LineRange) -> Result<Option<String>> {
        Ok(self.head.get(path).map(|c| {
            let v: Vec<&str> = c.lines().collect();
            let s = (lines.start.max(1) as usize - 1).min(v.len());
            let e = (lines.end as usize).min(v.len());
            v[s..e.max(s)].join("\n")
        }))
    }
    async fn read_base_file(&self, path: &str) -> Result<Option<String>> {
        Ok(self.base.get(path).cloned())
    }
    async fn symbols_in_file(&self, path: &str) -> Result<Vec<Symbol>> {
        Ok(self.symbols.get(path).cloned().unwrap_or_default())
    }
    async fn find_symbols(&self, name: &str, limit: usize) -> Result<Vec<Symbol>> {
        Ok(self.symbols.values().flatten().filter(|s| s.name == name).take(limit).cloned().collect())
    }
    async fn dependents(&self, symbol_id: &str, depth: u32) -> Result<ImpactedSymbol> {
        let all: Vec<&Symbol> = self.symbols.values().flatten().collect();
        let symbol = all.iter().find(|s| s.id == symbol_id).map(|s| (*s).clone()).ok_or_else(|| MantisError::NotFound(symbol_id.into()))?;
        let mut frontier = vec![symbol_id.to_string()];
        let mut seen = std::collections::BTreeSet::new();
        let (mut deps, mut paths) = (vec![], vec![]);
        for _ in 0..depth.max(1) {
            let mut next = vec![];
            for id in &frontier {
                for e in self.edges.iter().filter(|e| &e.to == id && matches!(e.kind, EdgeKind::Calls | EdgeKind::References)) {
                    paths.push(e.clone());
                    if seen.insert(e.from.clone()) {
                        if let Some(s) = all.iter().find(|s| s.id == e.from) {
                            deps.push((*s).clone());
                        }
                        next.push(e.from.clone());
                    }
                }
            }
            frontier = next;
        }
        Ok(ImpactedSymbol { symbol, dependents: deps, paths })
    }
    async fn callees(&self, symbol_id: &str) -> Result<Vec<Symbol>> {
        let all: Vec<&Symbol> = self.symbols.values().flatten().collect();
        Ok(self
            .edges
            .iter()
            .filter(|e| e.from == symbol_id && e.kind == EdgeKind::Calls)
            .filter_map(|e| all.iter().find(|s| s.id == e.to).map(|s| (*s).clone()))
            .collect())
    }
    async fn importers(&self, path: &str) -> Result<Vec<String>> {
        Ok(self.importers.get(path).cloned().unwrap_or_default())
    }
    async fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let mut hits = vec![];
        let mut paths: Vec<&String> = self.head.keys().collect();
        paths.sort();
        for p in paths {
            for (i, l) in self.head[p].lines().enumerate() {
                if l.contains(query) {
                    hits.push(SearchHit {
                        location: CodeLocation { path: p.clone(), lines: LineRange::single(i as u32 + 1) },
                        snippet: l.to_string(),
                        score: 1.0,
                        symbol_id: None,
                    });
                }
            }
        }
        hits.truncate(limit);
        Ok(hits)
    }
    async fn related_tests(&self, path: &str) -> Result<Vec<String>> {
        Ok(self.related_tests.get(path).cloned().unwrap_or_default())
    }
    fn knowledge(&self) -> &RepoKnowledge {
        &self.knowledge
    }
}

/// Collects every sink callback.
#[derive(Default)]
pub struct RecordingSink {
    pub planned: Mutex<Vec<AgentTask>>,
    pub started: Mutex<Vec<AgentTask>>,
    pub events: Mutex<Vec<AgentEvent>>,
    pub finished: Mutex<Vec<AgentResult>>,
    pub stages: Mutex<Vec<(String, String)>>,
}

#[async_trait]
impl ReviewSink for RecordingSink {
    async fn task_planned(&self, t: &AgentTask) {
        self.planned.lock().unwrap().push(t.clone());
    }
    async fn task_started(&self, t: &AgentTask) {
        self.started.lock().unwrap().push(t.clone());
    }
    async fn task_event(&self, e: &AgentEvent) {
        self.events.lock().unwrap().push(e.clone());
    }
    async fn task_finished(&self, r: &AgentResult) {
        self.finished.lock().unwrap().push(r.clone());
    }
    async fn stage(&self, s: &str, m: &str) {
        self.stages.lock().unwrap().push((s.into(), m.into()));
    }
}

/// Executor returning a fixed outcome per run kind; records specs.
pub struct FakeExecutor {
    pub available: bool,
    pub outcomes: HashMap<String, TestOutcome>,
    pub default_outcome: TestOutcome,
    pub runs: Mutex<Vec<TestSpec>>,
}

impl FakeExecutor {
    pub fn new(default_outcome: TestOutcome) -> Self {
        Self { available: true, outcomes: HashMap::new(), default_outcome, runs: Mutex::new(vec![]) }
    }
    pub fn with(mut self, kind: TestRunKind, outcome: TestOutcome) -> Self {
        self.outcomes.insert(format!("{kind:?}"), outcome);
        self
    }
}

#[async_trait]
impl TestExecutor for FakeExecutor {
    async fn available(&self) -> bool {
        self.available
    }
    async fn run(&self, spec: TestSpec) -> Result<TestExecution> {
        let outcome = self.outcomes.get(&format!("{:?}", spec.kind)).copied().unwrap_or(self.default_outcome);
        self.runs.lock().unwrap().push(spec.clone());
        Ok(TestExecution {
            outcome,
            exit_code: match outcome {
                TestOutcome::Passed => Some(0),
                TestOutcome::Failed => Some(1),
                _ => None,
            },
            stdout: format!("fake run: {outcome:?}"),
            stderr: String::new(),
            duration_ms: 5,
            blocker: (outcome == TestOutcome::Blocked).then(|| "docker daemon not reachable".to_string()),
            image: spec.image,
            command: spec.command,
        })
    }
}
