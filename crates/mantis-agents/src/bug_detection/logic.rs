//! Logic & correctness analyzers: constant/self comparisons, `== None` / `is`
//! misuse, assignment in conditions, unchecked unwrap / non-null assertions
//! on fallible results, swallowed errors, missing `await`, off-by-one loops,
//! inverted error checks and dereference inside a null guard.

use super::{Candidate, FileView};
use crate::util::mask_strings;
use mantis_core::{FindingCategory as C, Language, LineRange, Severity as S};
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::HashSet;
use std::ops::Deref;

macro_rules! re {
    ($name:ident, $pat:expr) => {
        static $name: Lazy<Regex> = Lazy::new(|| Regex::new($pat).unwrap());
    };
}

re!(
    SELF_CMP,
    r"(?:^|[^\w.$])([A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*)\s*(===|==|<=|>=|<|>)\s*([A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*)(?:$|[^\w.$(\[])"
);
re!(CONST_COND, r"\b(if|elif|else if)\s*\(?\s*(true|false|True|False)\s*\)?\s*(\{|:|then|$)");
re!(OR_TRUE, r"(\|\||\bor\b)\s*(true|True)\b|(&&|\band\b)\s*(false|False)\b");
re!(EQ_NONE, r"(==|!=)\s*None\b");
re!(IS_LITERAL, r#"\bis\s+(not\s+)?("|'|\d|\[|\{|\(\s*\))"#);
re!(NAN_CMP, r#"(===?|!==?)\s*NaN\b|\bNaN\s*(===?|!==?)|==\s*float\(\s*['"]nan['"]\s*\)"#);
re!(ASSIGN_IN_COND, r"\b(if|while)\s*\(\s*[A-Za-z_$][\w$.]*(\[[^\]]*\])?\s*=[^=>]");
re!(RUST_UNWRAP, r"\.(unwrap\(\)|expect\()");
re!(
    RUST_FALLIBLE,
    r"(\.parse(::<[^>]+>)?\(|File::open|File::create|read_to_string|from_str|env::var\(|serde_json::from_|fs::read|fs::write|TcpStream::connect|\.send\(|\.recv\(|\.get\(|reqwest::|Url::parse|\.json\(\))"
);
re!(TS_NON_NULL, r"\.(find|get|querySelector|getElementById|match|exec|pop|shift|at)\([^()]*\)!(\.|;|\)|\s|$)");
re!(PY_MATCH_DEREF, r"\bre\.(match|search|fullmatch)\(.*\)\.(group|groups|groupdict|span|start|end)\(");
re!(PY_GET_DEREF, r"(?P<recv>[\w.]*)\.get\([^(),]*\)\.[A-Za-z_]\w*");
re!(JS_EMPTY_CATCH, r"\bcatch\s*(\([^)]*\))?\s*\{\s*\}");
re!(JS_CATCH_OPEN, r"\bcatch\s*(\([^)]*\))?\s*\{\s*$");
re!(JS_PROMISE_CATCH, r"\.catch\(\s*(\(\s*\w*\s*\)|\w+)\s*=>\s*\{\s*\}\s*\)");
re!(PY_EXCEPT_PASS, r"^\s*except\b[^:]*:\s*(pass|\.\.\.)\s*(#.*)?$");
re!(PY_EXCEPT_OPEN, r"^\s*except\b[^:]*:\s*(#.*)?$");
re!(
    RUST_LET_UNDERSCORE,
    r"^\s*let\s+_\s*=\s*.*\b(write|write_all|send|remove_file|remove_dir_all|flush|execute|commit|insert|delete|save|sync_all|set_permissions|rename|copy)\w*\s*\("
);
re!(GO_DISCARD_ERR, r"^\s*(\w+)\s*,\s*_\s*:?=\s*([\w.]+)\(");
re!(GO_ERR_EQ_NIL, r"^\s*if\s+err\s*==\s*nil\s*\{\s*$");
re!(GO_RETURN_ERR, r"^\s*return\b.*\berr\b");
re!(GO_ERR_NE_NIL_OPEN, r"^\s*if\s+err\s*!=\s*nil\s*\{\s*$");
re!(OFF_BY_ONE_C, r"\bfor\s*\(.*;\s*\w+\s*<=\s*[\w.\[\]]+\.(length|size\(\)|Count|count\(\))\s*;");
re!(OFF_BY_ONE_GO, r"\bfor\s+\w+\s*:=\s*0\s*;\s*\w+\s*<=\s*len\(");
re!(OFF_BY_ONE_RS, r"\b0\s*\.\.=\s*[\w.]+\.len\(\)");
re!(OFF_BY_ONE_PY, r"\brange\(\s*(0\s*,\s*)?len\(([^()]*)\)\s*\+\s*1\s*\)");
re!(JS_NULL_GUARD, r"^\s*if\s*\(\s*(!\s*([A-Za-z_$][\w$]*)|([A-Za-z_$][\w$]*)\s*===?\s*(null|undefined))\s*\)\s*\{?\s*$");
re!(PY_NULL_GUARD, r"^\s*if\s+(not\s+([A-Za-z_]\w*)|([A-Za-z_]\w*)\s+is\s+None)\s*:\s*$");
re!(JAVA_NULL_GUARD, r"^\s*if\s*\(\s*([A-Za-z_]\w*)\s*==\s*null\s*\)\s*\{?\s*$");
re!(GO_NIL_GUARD, r"^\s*if\s+([A-Za-z_]\w*)\s*==\s*nil\s*\{\s*$");

fn one(n: u32) -> LineRange {
    LineRange::single(n)
}

/// `x == x`, `a.b < a.b`: comparisons of an expression with itself.
pub fn self_comparison(v: &FileView) -> Vec<Candidate> {
    let mut out = vec![];
    for (n, line) in v.added_code() {
        let m = mask_strings(line);
        for c in SELF_CMP.captures_iter(&m) {
            let (a, op, b) = (&c[1], &c[2], &c[3]);
            if a != b || a.chars().all(|ch| ch.is_ascii_digit()) || matches!(a, "true" | "false" | "None" | "null" | "nil") {
                continue;
            }
            let always = if matches!(op, "==" | "===" | "<=" | ">=") { "true" } else { "false" };
            out.push(
                v.candidate("self_comparison", "logic/self-comparison", C::LogicError, S::Medium, 0.8, one(n),
                    format!("Comparison of `{a}` with itself is always {always}"),
                    format!("`{a} {op} {b}` compares an expression with itself, so the condition is always {always}. One side was probably meant to be a different variable."))
            );
        }
    }
    out
}

/// `if true`, `if (false)`, `|| true`, `&& false`.
pub fn constant_condition(v: &FileView) -> Vec<Candidate> {
    let mut out = vec![];
    for (n, line) in v.added_code() {
        let m = mask_strings(line);
        if let Some(c) = CONST_COND.captures(&m) {
            let lit = c[2].to_ascii_lowercase();
            out.push(v.candidate(
                "constant_condition",
                "logic/constant-condition",
                C::LogicError,
                S::Medium,
                0.7,
                one(n),
                format!("Condition is the constant `{}`", &c[2]),
                format!(
                    "This branch condition is always {lit}, so the {} branch is dead code. Leftover debugging toggle?",
                    if lit == "true" { "else" } else { "guarded" }
                ),
            ));
        } else if OR_TRUE.is_match(&m) && (m.contains("if") || m.contains("while") || m.contains("return")) {
            out.push(v.candidate(
                "constant_condition",
                "logic/constant-condition",
                C::LogicError,
                S::Medium,
                0.7,
                one(n),
                "Boolean expression short-circuits to a constant",
                "`|| true` / `&& false` makes the whole expression constant, so the other operands never matter.",
            ));
        }
    }
    out
}

/// `x > 100 && x < 0` (unsatisfiable) and `x > 0 || x < 100` (tautology):
/// two numeric bounds on the same operand joined by a connective that makes
/// the whole condition constant. Typical cause: `||` and `&&` swapped.
pub fn contradictory_range(v: &FileView) -> Vec<Candidate> {
    static CMP_PAIR: Lazy<Regex> = Lazy::new(|| {
        let side = r"([A-Za-z_$][\w$.]*)\s*(<=|>=|<|>)\s*(-?\d+(?:\.\d+)?)";
        Regex::new(&format!(r"{side}\s*(&&|\|\||\band\b|\bor\b)\s*{side}")).unwrap()
    });
    // (is_lower_bound, value, inclusive) for `var op value`
    fn bound(op: &str, val: f64) -> (bool, f64, bool) {
        match op {
            ">" => (true, val, false),
            ">=" => (true, val, true),
            "<" => (false, val, false),
            _ => (false, val, true), // "<="
        }
    }
    let mut out = vec![];
    for (n, line) in v.added_code() {
        let m = mask_strings(line);
        for c in CMP_PAIR.captures_iter(&m) {
            if c[1] != c[5] {
                continue;
            }
            let (Ok(a), Ok(b)) = (c[3].parse::<f64>(), c[7].parse::<f64>()) else { continue };
            let (lo_a, va, ia) = bound(&c[2], a);
            let (lo_b, vb, ib) = bound(&c[6], b);
            if lo_a == lo_b {
                continue; // two lower (or two upper) bounds: not a range
            }
            let (lo, lo_inc, hi, hi_inc) = if lo_a { (va, ia, vb, ib) } else { (vb, ib, va, ia) };
            let and = matches!(&c[4], "&&" | "and");
            let var = &c[1];
            // AND: empty when lo > hi, or lo == hi unless both inclusive.
            let empty = lo > hi || (lo == hi && !(lo_inc && hi_inc));
            // OR: covers everything when the two half-lines overlap/touch.
            let total = hi > lo || (hi == lo && (lo_inc || hi_inc));
            let (always, why) = if and && empty {
                ("false", format!("no value of `{var}` can be both above {lo} and below {hi}"))
            } else if !and && total {
                ("true", format!("every value of `{var}` is either above {lo} or below {hi}"))
            } else {
                continue;
            };
            out.push(v.candidate(
                "contradictory_range",
                "logic/contradictory-range",
                C::LogicError,
                S::High,
                0.9,
                one(n),
                format!("Condition on `{var}` is always {always}"),
                format!(
                    "`{}` is always {always}: {why}. The `{}` was probably meant to be `{}`, so the guarded branch {}.",
                    c[0].trim(),
                    &c[4],
                    if and { "||" } else { "&&" },
                    if always == "false" { "never runs and the check it performs is silently disabled" } else { "always runs" }
                ),
            ));
        }
    }
    out
}

/// Python `== None` and `is` with literals; NaN comparisons everywhere.
pub fn none_and_identity(v: &FileView) -> Vec<Candidate> {
    let mut out = vec![];
    for (n, line) in v.added_code() {
        let m = mask_strings(line);
        if v.lang == Language::Python {
            if EQ_NONE.is_match(&m) {
                out.push(v.candidate("none_comparison", "logic/eq-none", C::LogicError, S::Low, 0.8, one(n),
                    "Use `is None` instead of `== None`",
                    "`== None` calls `__eq__`, which objects may override (e.g. numpy arrays, ORM columns); `is None` is the correct identity check.")
                    .with_fix("Compare with `is None` / `is not None`.", Some(line.replace("!= None", "is not None").replace("== None", "is None"))));
            }
            if IS_LITERAL.is_match(&m) {
                out.push(v.candidate("identity_literal", "logic/is-literal", C::LogicError, S::Medium, 0.85, one(n),
                    "Identity comparison (`is`) with a literal",
                    "`is` compares object identity, not value; with str/int/container literals the result depends on interning and is unreliable (CPython emits a SyntaxWarning). Use `==`."));
            }
        }
        if NAN_CMP.is_match(&m) {
            out.push(v.candidate(
                "nan_comparison",
                "logic/nan-compare",
                C::LogicError,
                S::Medium,
                0.9,
                one(n),
                "Comparison with NaN is always false",
                "NaN is not equal to anything, including itself. Use `Number.isNaN(x)` / `math.isnan(x)`.",
            ));
        }
    }
    out
}

/// `if (x = y)` in C-like languages.
pub fn assignment_in_condition(v: &FileView) -> Vec<Candidate> {
    if !v.is_c_like() {
        return vec![];
    }
    v.added_code()
        .into_iter()
        .filter(|(_, l)| ASSIGN_IN_COND.is_match(&mask_strings(l)))
        .map(|(n, _)| {
            v.candidate("assignment_in_condition", "logic/assign-in-condition", C::LogicError, S::Medium, 0.75, one(n),
                "Assignment inside a condition",
                "The condition assigns (`=`) instead of comparing (`==`/`===`), so it tests the assigned value and overwrites the variable.")
        })
        .collect()
}

/// Rust `.unwrap()`/`.expect()` on fallible calls; TS `!` on maybe-missing
/// results; Python attribute access on `re.match(...)` / `.get(...)` results.
pub fn unchecked_results(v: &FileView) -> Vec<Candidate> {
    if v.is_test {
        return vec![];
    }
    let mut out = vec![];
    for (n, line) in v.added_code() {
        let m = mask_strings(line);
        match v.lang {
            Language::Rust => {
                if RUST_UNWRAP.is_match(&m) && RUST_FALLIBLE.is_match(&m) && !m.contains(".lock()") && !m.contains("RwLock") {
                    let returns_result = v
                        .enclosing_fn(n)
                        .map(|s| s.signature.clone().unwrap_or_else(|| v.line(s.location.lines.start).to_string()))
                        .is_some_and(|sig| sig.contains("Result<") || sig.contains("-> Result") || sig.contains("io::Result"));
                    let (sev, conf, extra) = if returns_result {
                        (
                            S::Medium,
                            0.7,
                            " The enclosing function already returns `Result`, so `?` propagates the error instead of panicking.",
                        )
                    } else {
                        (S::Low, 0.55, "")
                    };
                    let mut c = v.candidate("unchecked_unwrap", "logic/unwrap-fallible", C::ErrorHandling, sev, conf, one(n),
                        "`unwrap()`/`expect()` on a fallible call can panic",
                        format!("This added line unwraps the result of an operation that fails on bad input or I/O errors, turning a recoverable error into a panic.{extra}"));
                    if returns_result {
                        c = c.with_fix("Propagate the error with `?`.", Some(line.replacen(".unwrap()", "?", 1)));
                    }
                    out.push(c);
                }
            }
            Language::TypeScript | Language::Tsx => {
                if TS_NON_NULL.is_match(&m) {
                    out.push(v.candidate("non_null_assertion", "logic/non-null-assertion", C::NullReference, S::Medium, 0.65, one(n),
                        "Non-null assertion on a result that can be undefined/null",
                        "`find`/`get`/`querySelector`/`match`/`exec` return undefined or null when nothing matches; `!` only silences the compiler and the access throws at runtime."));
                }
            }
            Language::Python => {
                if PY_MATCH_DEREF.is_match(&m) {
                    out.push(v.candidate("unchecked_match", "logic/unchecked-re-match", C::NullReference, S::Medium, 0.75, one(n),
                        "`re.match/search(...)` result used without a None check",
                        "`re.match`/`re.search` return None when the pattern does not match; calling `.group()` on it raises AttributeError."));
                } else if PY_GET_DEREF.captures(&m).is_some_and(|c| {
                    let r = c["recv"].to_ascii_lowercase();
                    !(r.contains("request") || r.contains("session") || r.contains("client") || r.contains("http") || r.ends_with("api"))
                }) {
                    out.push(v.candidate("unchecked_get", "logic/unchecked-get", C::NullReference, S::Medium, 0.6, one(n),
                        "Attribute access on `.get(...)` result that may be None",
                        "`.get()` returns None for a missing key unless a default is given; the chained attribute access raises AttributeError."));
                }
            }
            _ => {}
        }
    }
    out
}

/// Empty catch blocks, `except: pass`, discarded Rust results, Go `_` errors.
pub fn swallowed_errors(v: &FileView) -> Vec<Candidate> {
    let mut out = vec![];
    let next_code_line = |from: u32| -> Option<(u32, &str)> {
        (from + 1..=v.len().min(from + 3)).map(|k| (k, v.line(k))).find(|(_, l)| !l.trim().is_empty())
    };
    for (n, line) in v.added_code() {
        let m = mask_strings(line);
        match v.lang {
            Language::JavaScript | Language::TypeScript | Language::Tsx | Language::Java => {
                let empty_same_line = JS_EMPTY_CATCH.is_match(&m) || JS_PROMISE_CATCH.is_match(&m);
                let empty_next = JS_CATCH_OPEN.is_match(&m) && next_code_line(n).is_some_and(|(_, l)| l.trim() == "}" || l.trim() == "});");
                if empty_same_line || empty_next {
                    let end = if empty_next { next_code_line(n).map(|(k, _)| k).unwrap_or(n) } else { n };
                    out.push(v.candidate("swallowed_error", "logic/empty-catch", C::ErrorHandling, S::Medium, 0.8, LineRange::new(n, end),
                        "Error is caught and silently ignored",
                        "The catch handler is empty, so failures disappear without logging or propagation and callers proceed with partial state."));
                }
            }
            Language::Python => {
                let open_then_pass =
                    PY_EXCEPT_OPEN.is_match(&m) && next_code_line(n).is_some_and(|(_, l)| matches!(l.trim(), "pass" | "..."));
                if PY_EXCEPT_PASS.is_match(&m) || open_then_pass {
                    let end = if open_then_pass { next_code_line(n).map(|(k, _)| k).unwrap_or(n) } else { n };
                    let bare =
                        m.trim_start().starts_with("except:") || m.contains("except Exception") || m.contains("except BaseException");
                    out.push(v.candidate("swallowed_error", "logic/except-pass", C::ErrorHandling, if bare { S::Medium } else { S::Low }, if bare { 0.85 } else { 0.65 }, LineRange::new(n, end),
                        "Exception is caught and silently ignored",
                        if bare { "A broad `except` with `pass` hides every error (including bugs such as NameError/KeyError) and leaves the operation half-done without a trace." } else { "The exception is swallowed with `pass`; at minimum log it so failures are observable." }));
                }
            }
            Language::Rust => {
                if RUST_LET_UNDERSCORE.is_match(&m) {
                    out.push(v.candidate(
                        "swallowed_error",
                        "logic/let-underscore-result",
                        C::ErrorHandling,
                        S::Low,
                        0.55,
                        one(n),
                        "Result of a fallible write/send is discarded",
                        "`let _ =` drops the `Result`, so an I/O or channel error goes unnoticed. Handle or at least log it.",
                    ));
                }
            }
            Language::Go => {
                if let Some(c) = GO_DISCARD_ERR.captures(&m) {
                    out.push(v.candidate(
                        "swallowed_error",
                        "logic/go-discarded-error",
                        C::ErrorHandling,
                        S::Medium,
                        0.65,
                        one(n),
                        format!("Error returned by `{}` is discarded", &c[2]),
                        format!(
                            "The error result of `{}` is assigned to `_`, so `{}` may hold a zero value when the call fails.",
                            &c[2], &c[1]
                        ),
                    ));
                }
                if GO_ERR_NE_NIL_OPEN.is_match(&m) && next_code_line(n).is_some_and(|(_, l)| l.trim() == "}") {
                    out.push(v.candidate(
                        "swallowed_error",
                        "logic/go-empty-err-branch",
                        C::ErrorHandling,
                        S::Medium,
                        0.8,
                        LineRange::new(n, n + 1),
                        "`if err != nil` branch is empty",
                        "The error is checked but nothing is done, so execution continues as if the call succeeded.",
                    ));
                }
            }
            _ => {}
        }
    }
    out
}

/// Go `if err == nil { return ..err }` — the check is inverted.
pub fn inverted_checks(v: &FileView) -> Vec<Candidate> {
    if v.lang != Language::Go {
        return vec![];
    }
    let mut out = vec![];
    for (n, line) in v.added_code() {
        if GO_ERR_EQ_NIL.is_match(line) {
            if let Some(k) = (n + 1..=v.len().min(n + 2)).find(|k| GO_RETURN_ERR.is_match(v.line(*k))) {
                out.push(v.candidate("inverted_check", "logic/inverted-err-check", C::LogicError, S::High, 0.75, LineRange::new(n, k),
                    "Inverted error check: returns `err` when it is nil",
                    "The branch runs only when `err == nil` yet returns `err`; the success path returns early and real errors fall through. The condition is probably meant to be `err != nil`."));
            }
        }
    }
    out
}

/// `for (i = 0; i <= a.length; i++)`, `0..=v.len()`, `range(len(x) + 1)`.
pub fn off_by_one(v: &FileView) -> Vec<Candidate> {
    let mut out = vec![];
    for (n, line) in v.added_code() {
        let m = mask_strings(line);
        let hit = match v.lang {
            Language::Go => OFF_BY_ONE_GO.is_match(&m),
            Language::Rust => OFF_BY_ONE_RS.is_match(&m),
            Language::Python => OFF_BY_ONE_PY.captures(&m).is_some_and(|c| {
                let coll = c[2].trim().to_string();
                let body_end = v.block_end(n);
                (n + 1..=body_end).any(|k| v.line(k).contains(&format!("{coll}[")))
            }),
            _ => v.is_c_like() && OFF_BY_ONE_C.is_match(&m),
        };
        if hit {
            out.push(v.candidate(
                "off_by_one",
                "logic/off-by-one",
                C::EdgeCase,
                S::Medium,
                0.75,
                one(n),
                "Loop bound includes the collection length (off-by-one)",
                "Indices run from 0 to len-1; iterating while `i <= len` reads one element past the end (out-of-bounds/undefined/panic).",
            ));
        }
    }
    out
}

/// A variable dereferenced inside the very branch that established it is null/None/nil.
pub fn deref_in_null_guard(v: &FileView) -> Vec<Candidate> {
    let mut out = vec![];
    for n in 1..=v.len() {
        let line = v.line(n);
        let var = match v.lang {
            Language::JavaScript | Language::TypeScript | Language::Tsx => {
                JS_NULL_GUARD.captures(line).and_then(|c| c.get(2).or(c.get(3)).map(|m| m.as_str().to_string()))
            }
            Language::Python => PY_NULL_GUARD.captures(line).and_then(|c| c.get(2).or(c.get(3)).map(|m| m.as_str().to_string())),
            Language::Java => JAVA_NULL_GUARD.captures(line).map(|c| c[1].to_string()),
            Language::Go => GO_NIL_GUARD.captures(line).map(|c| c[1].to_string()),
            _ => None,
        };
        let Some(var) = var else { continue };
        if var == "err" {
            continue;
        }
        let end = if v.lang == Language::Python || line.trim_end().ends_with('{') { v.block_end(n) } else { n + 1 };
        let deref = Regex::new(&format!(r"(^|[^\w.$]){}\s*(\.[A-Za-z_]|\[)", regex::escape(&var))).unwrap();
        let assign = Regex::new(&format!(r"(^|[^\w.$]){}\s*=[^=]", regex::escape(&var))).unwrap();
        for k in n + 1..=end.min(n + 6) {
            let l = mask_strings(v.line(k));
            if assign.is_match(&l) {
                break;
            }
            if deref.is_match(&l) && (v.is_added(n) || v.is_added(k)) {
                out.push(v.candidate("deref_in_null_guard", "logic/deref-in-null-guard", C::NullReference, S::High, 0.75, LineRange::new(n, k),
                    format!("`{var}` is dereferenced inside the branch where it is null"),
                    format!("Line {n} enters this branch only when `{var}` is null/None/nil, and line {k} then accesses a member of it, which throws/panics. The guard or the branch body is inverted.")));
                break;
            }
        }
    }
    out
}

/// Calls to functions known to be async that are neither awaited nor handled.
/// `async_names` come from the code context (symbols whose signature is async).
pub fn missing_await(v: &FileView, async_names: &HashSet<String>) -> Vec<Candidate> {
    if async_names.is_empty() || !(v.is_js() || v.lang == Language::Python) || v.is_test {
        return vec![];
    }
    let mut out = vec![];
    for (n, line) in v.added_code() {
        let m = mask_strings(line);
        for name in async_names {
            let Some(pos) = crate::util::find_word(&m, name) else { continue };
            let after = m[pos + name.len()..].trim_start();
            if !after.starts_with('(') {
                continue;
            }
            let before = m[..pos].trim_end();
            let before_tok =
                before.trim_end_matches('.').trim_end_matches(|c: char| c.is_alphanumeric() || c == '_' || c == '$').trim_end_matches('.');
            let prefix = m[..pos].to_string();
            let handled = [
                "await",
                "return",
                "yield",
                "function",
                "def ",
                "async def",
                "void ",
                "create_task(",
                "gather(",
                "ensure_future(",
                "asyncio.run(",
                "run_until_complete(",
                "Promise.all",
                "Promise.race",
                "Promise.allSettled",
                "=>",
            ]
            .iter()
            .any(|k| prefix.contains(k))
                || after.contains(".then(")
                || after.contains(".catch(")
                || before_tok.ends_with("await");
            if handled {
                continue;
            }
            // `const p = load()` followed by `await p` / Promise.all([p]) is fine.
            if let Some(var) = {
                static R: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:const|let|var)?\s*([A-Za-z_$][\w$]*)\s*=\s*$").unwrap());
                R.deref()
            }
            .captures(before)
            .map(|c| c[1].to_string())
            {
                let later = (n + 1..=v.len().min(n + 15)).map(|k| v.line(k)).any(|l| {
                    l.contains(&format!("await {var}"))
                        || l.contains("Promise.all")
                        || l.contains("gather(")
                        || l.contains(&format!("{var}.then"))
                });
                if later {
                    continue;
                }
            }
            let in_async = v.in_async_fn(n);
            if v.lang == Language::Python && !in_async {
                continue;
            }
            let (sev, conf) = if in_async { (S::Medium, 0.7) } else { (S::Low, 0.55) };
            let what = if v.lang == Language::Python {
                "coroutine is created but never awaited, so its body never runs"
            } else {
                "the returned Promise is not awaited: errors become unhandled rejections and the next statements run before it completes"
            };
            out.push(v.candidate(
                "missing_await",
                "logic/missing-await",
                C::LogicError,
                sev,
                conf,
                one(n),
                format!("Async function `{name}` is called without `await`"),
                format!("`{name}` is declared async; here the {what}."),
            ));
            break;
        }
    }
    out
}

/// All synchronous logic analyzers.
pub fn analyzers() -> Vec<(&'static str, super::Analyzer)> {
    vec![
        ("self_comparison", self_comparison as super::Analyzer),
        ("constant_condition", constant_condition),
        ("contradictory_range", contradictory_range),
        ("none_and_identity", none_and_identity),
        ("assignment_in_condition", assignment_in_condition),
        ("unchecked_results", unchecked_results),
        ("swallowed_errors", swallowed_errors),
        ("inverted_checks", inverted_checks),
        ("off_by_one", off_by_one),
        ("deref_in_null_guard", deref_in_null_guard),
    ]
}

#[cfg(test)]
mod range_tests {
    use super::*;
    use std::collections::BTreeSet;

    fn run(src: &str) -> Vec<Candidate> {
        let added: BTreeSet<u32> = (1..=src.lines().count() as u32).collect();
        let v = FileView {
            path: "a.js",
            lang: Language::JavaScript,
            lines: src.lines().collect(),
            added: &added,
            symbols: &[],
            is_test: false,
        };
        contradictory_range(&v)
    }

    #[test]
    fn flags_unsatisfiable_and_and_tautological_or() {
        assert_eq!(run("if (percent > 100 && percent < 0) {").len(), 1);
        assert_eq!(run("if (x < 0 and x > 10):").len(), 1);
        assert_eq!(run("while (n >= 5 && n < 5) {").len(), 1);
        assert_eq!(run("if (age > 0 || age < 120) {").len(), 1);
    }

    #[test]
    fn ignores_valid_ranges() {
        assert!(run("if (percent > 100 || percent < 0) {").is_empty());
        assert!(run("if (x >= 0 && x <= 10) {").is_empty());
        assert!(run("if (n >= 5 && n <= 5) {").is_empty());
        assert!(run("if (a > 1 && b < 0) {").is_empty());
        assert!(run("if (a > 1 && a > 0) {").is_empty());
    }
}
