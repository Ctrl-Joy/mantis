//! Performance analyzers: database queries inside loops (N+1), blocking
//! calls inside async functions, unbounded channels.

use super::{Candidate, FileView};
use crate::util::mask_strings;
use mantis_core::{FindingCategory as C, Language, LineRange, Severity as S};
use once_cell::sync::Lazy;
use regex::Regex;

static LOOP_HEAD: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(^\s*for\b|^\s*while\b|\.forEach\(|\.map\(\s*(async\s*)?\(?[\w, ]*\)?\s*=>|^\s*loop\s*\{)").unwrap());
static DB_CALL: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(\.(execute|query|query_one|query_row|fetch_one|fetch_all|fetch_optional|findOne|findById|findUnique|findFirst|find_one|get_or_none)\(|\bobjects\.(get|filter)\(|\bcursor\.execute\(|\bdb\.(Query|QueryRow|Exec|get)\(|\bsession\.(get|query)\()").unwrap()
});
static RUST_BLOCKING: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(std::thread::sleep|\bthread::sleep\(|std::fs::|reqwest::blocking|std::net::TcpStream|std::process::Command)").unwrap()
});
static PY_BLOCKING: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(\btime\.sleep\(|\brequests\.(get|post|put|delete|patch|head|request)\(|urllib\.request\.urlopen\(|\bsubprocess\.(run|call|check_call|check_output)\()").unwrap()
});
static JS_BLOCKING: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b(readFileSync|writeFileSync|appendFileSync|execSync|spawnSync|readdirSync|statSync|existsSync|mkdirSync)\(").unwrap()
});
static UNBOUNDED: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(unbounded_channel\s*(::<[^>]*>)?\(\)|mpsc::unbounded\b|crossbeam(_channel)?::unbounded\b|channel::unbounded\b)").unwrap()
});

/// Query calls in the body of a loop (classic N+1).
pub fn query_in_loop(v: &FileView) -> Vec<Candidate> {
    let mut out = vec![];
    let mut reported = std::collections::BTreeSet::new();
    for head in 1..=v.len() {
        let h = mask_strings(v.line(head));
        if !LOOP_HEAD.is_match(&h) || crate::util::is_comment_line(v.line(head), v.lang) {
            continue;
        }
        let end = v.block_end(head);
        if end <= head {
            continue;
        }
        for k in head + 1..=end {
            if !v.is_added(k) || reported.contains(&k) {
                continue;
            }
            let l = mask_strings(v.line(k));
            let sql_literal = v.line(k).to_ascii_uppercase().contains("SELECT ") && (l.contains("execute(") || l.contains("query("));
            if DB_CALL.is_match(&l) || sql_literal {
                reported.insert(k);
                out.push(v.candidate("query_in_loop", "perf/n-plus-one", C::Performance, S::Medium, 0.65, LineRange::new(k, k),
                    "Database query inside a loop (N+1)",
                    format!("This query runs once per iteration of the loop starting on line {head}; with N items that is N round-trips. Batch it (IN (...)/join/prefetch) before the loop.")));
            }
        }
    }
    out
}

/// Blocking calls inside async functions stall the executor thread.
pub fn blocking_in_async(v: &FileView) -> Vec<Candidate> {
    let re: &Regex = match v.lang {
        Language::Rust => &RUST_BLOCKING,
        Language::Python => &PY_BLOCKING,
        Language::JavaScript | Language::TypeScript | Language::Tsx => &JS_BLOCKING,
        _ => return vec![],
    };
    let mut out = vec![];
    for (n, line) in v.added_code() {
        let m = mask_strings(line);
        if let Some(mat) = re.find(&m) {
            if !v.in_async_fn(n) {
                continue;
            }
            let call = mat.as_str().trim_end_matches('(').to_string();
            let alt = match v.lang {
                Language::Rust => "tokio::time::sleep / tokio::fs / spawn_blocking",
                Language::Python => "asyncio.sleep / an async HTTP client / asyncio.create_subprocess_exec",
                _ => "the promise-based fs/child_process APIs",
            };
            out.push(v.candidate("blocking_in_async", "perf/blocking-in-async", C::Performance, S::Medium, 0.7, LineRange::single(n),
                format!("Blocking call `{call}` inside an async function"),
                format!("`{call}` blocks the thread that drives the event loop / async executor, stalling every other task scheduled on it. Use {alt}.")));
        }
    }
    out
}

pub fn unbounded_channels(v: &FileView) -> Vec<Candidate> {
    if v.lang != Language::Rust || v.is_test {
        return vec![];
    }
    v.added_code()
        .into_iter()
        .filter(|(_, l)| UNBOUNDED.is_match(&mask_strings(l)))
        .map(|(n, _)| {
            v.candidate("unbounded_channel", "perf/unbounded-channel", C::Performance, S::Low, 0.5, LineRange::single(n),
                "Unbounded channel has no backpressure",
                "If producers outpace the consumer the queue grows without limit (memory growth, latency). Prefer a bounded channel sized for the workload.")
        })
        .collect()
}

pub fn analyzers() -> Vec<(&'static str, super::Analyzer)> {
    vec![
        ("query_in_loop", query_in_loop as super::Analyzer),
        ("blocking_in_async", blocking_in_async),
        ("unbounded_channels", unbounded_channels),
    ]
}
