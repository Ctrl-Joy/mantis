//! Concurrency and resource analyzers: lock guards held across `.await`,
//! resources opened without close / context manager, goroutines spawned in
//! loops without a cancellation path. (Blocking calls in async functions and
//! unbounded channels are performance analyzers.)

use super::{Candidate, FileView};
use crate::util::mask_strings;
use mantis_core::{FindingCategory as C, Language, LineRange, Severity as S};
use once_cell::sync::Lazy;
use regex::Regex;

static RUST_GUARD: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*let\s+(mut\s+)?([A-Za-z_]\w*)\s*=\s*[^;]*\.(lock|read|write)\(\)(?P<aw>\.await)?(?P<unw>\.unwrap\(\)|\.expect\([^)]*\))?\??\s*;").unwrap()
});
static PY_OPEN_ASSIGN: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*([A-Za-z_]\w*)\s*=\s*open\(").unwrap());
static GO_OPEN: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*([A-Za-z_]\w*)\s*,\s*(err|_)\s*:?=\s*(os\.(Open|Create|OpenFile)|sql\.Open|net\.Dial|http\.Get|http\.Post)\(").unwrap()
});
static JAVA_OPEN: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b([A-Za-z_]\w*)\s*=\s*new\s+(FileInputStream|FileOutputStream|FileReader|FileWriter|BufferedReader|BufferedWriter|Socket|RandomAccessFile)\(").unwrap()
});
static GO_FUNC: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*go\s+func\s*\(").unwrap());
static GO_FOR: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*for\b.*\{\s*$").unwrap());

/// Rust: a `Mutex`/`RwLock` guard bound with `let` is still alive at a later `.await`.
pub fn lock_across_await(v: &FileView) -> Vec<Candidate> {
    if v.lang != Language::Rust {
        return vec![];
    }
    let mut out = vec![];
    for n in 1..=v.len() {
        let Some(c) = RUST_GUARD.captures(v.line(n)) else { continue };
        if !v.in_async_fn(n) {
            continue;
        }
        let guard = c[2].to_string();
        let is_async_lock = c.name("aw").is_some();
        let mut depth = 0i32;
        for k in n + 1..=v.len().min(n + 80) {
            let l = mask_strings(v.line(k));
            if l.contains(&format!("drop({guard})")) {
                break;
            }
            if l.contains(".await") && depth >= 0 && (v.is_added(n) || v.is_added(k)) {
                let (sev, conf, title, body) = if is_async_lock {
                    (S::Medium, 0.55, format!("Async lock guard `{guard}` held across `.await`"),
                        format!("`{guard}` stays locked while awaiting on line {k}; other tasks contending for the lock stall for the whole await (and can deadlock if the awaited work needs the same lock). Narrow the guard's scope or drop it before awaiting."))
                } else {
                    (S::High, 0.75, format!("`std` lock guard `{guard}` held across `.await`"),
                        format!("A synchronous `MutexGuard`/`RwLock` guard is alive at the `.await` on line {k}. The future becomes `!Send`, and if it is polled on a runtime thread while another task blocks on the same lock the executor thread deadlocks. Drop the guard (or use `tokio::sync::Mutex`) before awaiting."))
                };
                out.push(v.candidate(
                    "lock_across_await",
                    "concurrency/lock-across-await",
                    C::Concurrency,
                    sev,
                    conf,
                    LineRange::new(n, k),
                    title,
                    body,
                ));
                break;
            }
            for ch in l.chars() {
                match ch {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
            }
            if depth < 0 {
                break; // guard's scope ended
            }
        }
    }
    out
}

/// Files/connections opened without a guaranteed close.
pub fn resource_leaks(v: &FileView) -> Vec<Candidate> {
    if v.is_test {
        return vec![];
    }
    let mut out = vec![];
    for (n, line) in v.added_code() {
        match v.lang {
            Language::Python => {
                if let Some(c) = PY_OPEN_ASSIGN.captures(line) {
                    let var = &c[1];
                    let end = v.enclosing_fn(n).map(|s| s.location.lines.end).unwrap_or(v.len().min(n + 40));
                    let closed = (n + 1..=end)
                        .any(|k| v.line(k).contains(&format!("{var}.close()")) || v.line(k).contains(&format!("closing({var})")));
                    if !closed {
                        out.push(v.candidate("resource_leak", "resource/py-open-no-with", C::ResourceLeak, S::Low, 0.6, LineRange::single(n),
                            format!("File handle `{var}` is opened without `with` or `close()`"),
                            "The file is never closed on this path (and never on exceptions); use `with open(...) as f:` so the handle is released deterministically.")
                            .with_fix("Use a context manager.", None));
                    }
                }
            }
            Language::Go => {
                if let Some(c) = GO_OPEN.captures(line) {
                    let var = &c[1];
                    let closes = (n + 1..=v.len().min(n + 15)).any(|k| {
                        let l = v.line(k);
                        l.contains(&format!("{var}.Close()")) || l.contains(&format!("{var}.Body.Close()"))
                    });
                    if !closes && var != "_" {
                        out.push(v.candidate(
                            "resource_leak",
                            "resource/go-missing-close",
                            C::ResourceLeak,
                            S::Medium,
                            0.65,
                            LineRange::single(n),
                            format!("`{var}` from `{}` is never closed", &c[3]),
                            format!("No `defer {var}.Close()` follows the open; file descriptors / connections leak on every call."),
                        ));
                    }
                }
            }
            Language::Java => {
                if let Some(c) = JAVA_OPEN.captures(line) {
                    let var = &c[1];
                    let in_try_with = line.contains("try (") || line.contains("try(");
                    let end = v.enclosing_fn(n).map(|s| s.location.lines.end).unwrap_or(v.len().min(n + 40));
                    let closed = (n + 1..=end).any(|k| v.line(k).contains(&format!("{var}.close()")));
                    if !in_try_with && !closed {
                        out.push(v.candidate(
                            "resource_leak",
                            "resource/java-no-try-with-resources",
                            C::ResourceLeak,
                            S::Low,
                            0.6,
                            LineRange::single(n),
                            format!("`{var}` ({}) is not closed", &c[2]),
                            "Open the stream in a try-with-resources block so it is closed on all paths.",
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Go: `go func(){...}()` inside a `for` loop with no context/done/WaitGroup in its body.
pub fn goroutine_leaks(v: &FileView) -> Vec<Candidate> {
    if v.lang != Language::Go {
        return vec![];
    }
    let mut out = vec![];
    for (n, line) in v.added_code() {
        if !GO_FUNC.is_match(line) {
            continue;
        }
        let in_loop = (n.saturating_sub(30).max(1)..n).rev().any(|k| GO_FOR.is_match(v.line(k)) && v.block_end(k) >= n);
        if !in_loop {
            continue;
        }
        let end = v.block_end(n);
        let body = v.text(LineRange::new(n, end));
        let managed = ["ctx", "context", "done", "Done()", "wg.", "WaitGroup", "quit", "select", "<-", "errgroup", "sem"]
            .iter()
            .any(|k| body.contains(k));
        if !managed {
            out.push(v.candidate("goroutine_leak", "concurrency/go-unmanaged-goroutine", C::Concurrency, S::Medium, 0.55, LineRange::new(n, end.max(n)),
                "Goroutine started per loop iteration with no cancellation or join",
                "Each iteration spawns a goroutine that nothing waits for or cancels (no context, done channel or WaitGroup); a slow or blocked body accumulates goroutines without bound."));
        }
    }
    out
}

pub fn analyzers() -> Vec<(&'static str, super::Analyzer)> {
    vec![
        ("lock_across_await", lock_across_await as super::Analyzer),
        ("resource_leaks", resource_leaks),
        ("goroutine_leaks", goroutine_leaks),
    ]
}
