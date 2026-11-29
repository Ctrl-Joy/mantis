//! Security analyzers: SQL / command injection via string building, path
//! traversal, hardcoded secrets, disabled TLS verification, permissive CORS
//! with credentials, weak password hashing, eval of dynamic input, routes
//! missing auth middleware that their siblings have, and dependency
//! manifest changes matched against a small embedded advisory sample.

pub mod auth;
pub mod deps;
pub mod secrets;

use crate::bug_detection::{Analyzer, Candidate, FileView};
use crate::util::mask_strings;
use mantis_core::{FindingCategory as C, Language, LineRange, Severity as S};
use once_cell::sync::Lazy;
use regex::Regex;
use std::ops::Deref;

macro_rules! re {
    ($name:ident, $pat:expr) => {
        static $name: Lazy<Regex> = Lazy::new(|| Regex::new($pat).unwrap());
    };
}

re!(SQL_KW, r"(?i)\b(select\s+.+\s+from|insert\s+into|update\s+\w+\s+set|delete\s+from|drop\s+table|where\s+\w+\s*(=|like|in)\b)");
// Interpolation forms: f-strings / format! / template literals / % / + / .format / Sprintf / String.format
re!(PY_FSTRING_SQL, r#"\bf["'].*\{[^}]+\}"#);
re!(JS_TEMPLATE_INTERP, r"`[^`]*\$\{[^}]+\}[^`]*`");
re!(CONCAT_STR, r#"(["'])\s*\+\s*[A-Za-z_$(]|[A-Za-z_$)\]]\s*\+\s*["']"#);
re!(PERCENT_FMT, r#"["']\s*%\s*[A-Za-z_(\[]"#);
re!(DOT_FORMAT, r#"["']\s*\.format\("#);
re!(RUST_FORMAT, r#"\bformat!\s*\(\s*"[^"]*\{[^}]*\}"#);
re!(GO_SPRINTF, r#"\bfmt\.Sprintf\(\s*"[^"]*%[sdvq]"#);
re!(JAVA_FORMAT, r#"\bString\.format\(\s*"[^"]*%[sd]"#);
re!(
    SQL_SINK,
    r"(\.(execute|executemany|executescript|query|raw|exec|prepare|query_row|query_one|fetch_one|fetch_all|fetch_optional|executeQuery|executeUpdate|createQuery|createNativeQuery|Query|QueryRow|Exec|sql)\s*\(|\bsqlx::query(_as)?(::<[^>]*>)?\s*\(|\bknex\.raw\(|\$queryRawUnsafe\(|\$executeRawUnsafe\()"
);
// Bare helper calls (`query(sql)`, `execute(sql)`) — common thin DB wrappers. Only
// consulted after the SQL-keyword and interpolation checks pass, so precision holds.
re!(BARE_SQL_SINK, r"(^|[^\w.$])(query|execute|exec_sql|run_query|raw_query|db_query|sql_query)\s*\(");
re!(ASSIGN_VAR, r"^\s*(?:let\s+(?:mut\s+)?|const\s+|var\s+|final\s+String\s+|String\s+)?([A-Za-z_$][\w$]*)\s*(?::=|=)[^=]");

re!(PY_SHELL_TRUE, r"\bsubprocess\.\w+\(.*shell\s*=\s*True");
re!(PY_OS_SYSTEM, r"\bos\.(system|popen)\(");
re!(JS_EXEC, r"((^|[^\w.$])(exec|execSync)\(|\b(child_process|cp|childProcess)\.(exec|execSync)\()");
re!(RUST_SHELL, r#"Command::new\(\s*"(sh|bash|zsh|cmd|powershell|/bin/sh|/bin/bash)"\s*\)"#);
re!(GO_SHELL, r#"exec\.Command\(\s*"(sh|bash|/bin/sh|/bin/bash|cmd)"\s*,\s*"(-c|/C)""#);
re!(JAVA_EXEC, r"Runtime\.getRuntime\(\)\.exec\(");

re!(
    USER_INPUT,
    r#"(\breq\.(params|query|body|headers|cookies)\b|\brequest\.(args|form|values|json|GET|POST|query_params|files|data|path_params)\b|\bparams\[|\bc\.(Param|Query|PostForm|FormValue)\(|\br\.(URL\.Query\(\)|FormValue\(|PostFormValue\()|\bctx\.(params|query|request\.body)\b|@PathVariable|@RequestParam|\bQuery\(|\bPath\(|\binput\(|\bsys\.argv\b|\bprocess\.argv\b|\bos\.Args\b|\bargs\.\w+)"#
);
re!(
    FS_SINK,
    r#"(\bopen\(|\bos\.path\.join\(|\bpath\.(join|resolve)\(|\bfs\.(readFile|readFileSync|createReadStream|writeFile|writeFileSync|unlink|readdir)\(|\bsendFile\(|\bres\.download\(|\bFile::(open|create)\(|\bfs::(read|read_to_string|write|remove_file)\(|\bPathBuf::from\(|\.join\(|\bfilepath\.Join\(|\bos\.(Open|ReadFile|Create|Remove)\(|\bhttp\.ServeFile\(|\bnew\s+File\(|\bPaths\.get\(|\bsend_file\(|\bsend_from_directory\()"#
);
re!(
    PATH_SANITIZE,
    r"(basename|secure_filename|canonicalize|realpath|normpath|filepath\.Clean|filepath\.Base|path\.normalize|startsWith|starts_with|HasPrefix|is_relative_to|safe_join|resolve\(\)\.is_relative_to)"
);

re!(
    TLS_OFF,
    r#"(\bverify\s*=\s*False\b|rejectUnauthorized\s*:\s*false|danger_accept_invalid_certs\s*\(\s*true\s*\)|danger_accept_invalid_hostnames\s*\(\s*true\s*\)|InsecureSkipVerify\s*:\s*true|NODE_TLS_REJECT_UNAUTHORIZED["']?\s*\]?\s*=\s*["']?0|ssl\._create_unverified_context|\bCERT_NONE\b|check_hostname\s*=\s*False|setHostnameVerifier\(\s*\(?[^)]*\)?\s*->\s*true|TrustAllCerts|NoopHostnameVerifier)"#
);
re!(
    CORS_ANY,
    r#"(Access-Control-Allow-Origin["']?\s*[,:]\s*["']\*["']|\borigin\s*:\s*["']\*["']|\borigin\s*:\s*true\b|allow_origins\s*=\s*\[\s*["']\*["']\s*\]|AllowOrigins\s*:\s*\[\]string\{\s*"\*"\s*\}|AllowAllOrigins\s*:\s*true|allow_origin\(\s*(Any|AllowOrigin::any\(\)|"\*")\s*\)|CorsLayer::permissive\(\)|allowedOrigins\(\s*"\*"\s*\)|CORS_ORIGIN_ALLOW_ALL\s*=\s*True)"#
);
re!(
    CORS_CREDS,
    r#"(credentials\s*:\s*true|allow_credentials\s*=\s*True|Access-Control-Allow-Credentials["']?\s*[,:]\s*["']?true|AllowCredentials\s*:\s*true|allow_credentials\(\s*true\s*\)|allowCredentials\(\s*true\s*\)|CORS_ALLOW_CREDENTIALS\s*=\s*True|supports_credentials\s*=\s*True)"#
);
re!(
    WEAK_HASH,
    r#"(?i)(\bhashlib\.(md5|sha1)\(|\bcreateHash\(\s*["'](md5|sha1)["']|\bMd5::|\bSha1::|\bmd5::compute\(|\bmd5\.(New|Sum)\(|\bsha1\.(New|Sum)\(|MessageDigest\.getInstance\(\s*"(MD5|SHA-?1)"|\bmd5\(|\bsha1\()"#
);
re!(PASSWORDISH, r"(?i)(passw(or)?d|passwd|\bpwd\b|credential|secret)");
re!(EVAL, r"(^|[^\w.$])(eval|exec|Function)\s*\(");

fn interpolated(m: &str, raw: &str, lang: Language) -> bool {
    match lang {
        Language::Python => PY_FSTRING_SQL.is_match(raw) || PERCENT_FMT.is_match(m) || DOT_FORMAT.is_match(m) || CONCAT_STR.is_match(m),
        Language::JavaScript | Language::TypeScript | Language::Tsx => JS_TEMPLATE_INTERP.is_match(raw) || CONCAT_STR.is_match(m),
        Language::Rust => RUST_FORMAT.is_match(raw) || CONCAT_STR.is_match(m),
        Language::Go => GO_SPRINTF.is_match(raw) || CONCAT_STR.is_match(m),
        Language::Java => JAVA_FORMAT.is_match(raw) || CONCAT_STR.is_match(m),
        Language::Unknown => false,
    }
}

/// SQL text built by interpolation/concatenation and passed to a query sink
/// (same line, or assigned to a variable that reaches a sink within 12 lines).
pub fn sql_injection(v: &FileView) -> Vec<Candidate> {
    let mut out = vec![];
    for (n, line) in v.added_code() {
        if !SQL_KW.is_match(line) {
            continue;
        }
        let m = mask_strings(line);
        if !interpolated(&m, line, v.lang) {
            continue;
        }
        // A Python `execute("... %s", params)` with a separate params tuple is parameterized.
        if v.lang == Language::Python && {
            static R: Lazy<Regex> = Lazy::new(|| Regex::new(r#"execute\(\s*["'][^"']*%s[^"']*["']\s*,"#).unwrap());
            R.deref()
        }
        .is_match(line)
        {
            continue;
        }
        let (sink_line, conf) = if SQL_SINK.is_match(&m) {
            (n, 0.85)
        } else if BARE_SQL_SINK.is_match(&m) {
            (n, 0.8)
        } else if let Some(var) = ASSIGN_VAR.captures(&m).map(|c| c[1].to_string()) {
            let use_re =
                Regex::new(&format!(r"{}\s*\(\s*{}\b|\(\s*{}\s*[,)]", SQL_SINK.as_str(), regex::escape(&var), regex::escape(&var)))
                    .unwrap();
            match (n + 1..=v.len().min(n + 12)).find(|k| {
                let lk = mask_strings(v.line(*k));
                SQL_SINK.is_match(&lk) && use_re.is_match(&lk)
            }) {
                Some(k) => (k, 0.8),
                None => continue,
            }
        } else {
            continue;
        };
        let lines = LineRange::new(n, sink_line);
        let mut c = v.candidate("sql_injection", "security/sql-injection", C::Injection, S::High, conf, lines,
            "SQL query built from interpolated input (SQL injection)",
            format!("The SQL text on line {n} is assembled with string interpolation/concatenation and executed{}. Any attacker-influenced value can change the query. Use bound parameters (placeholders) instead.",
                if sink_line != n { format!(" on line {sink_line}") } else { String::new() }));
        c = c.with_fix("Pass values as query parameters (e.g. `execute(\"... WHERE id = %s\", (id,))`, `$1`, `?`).", None);
        out.push(c);
    }
    out
}

pub fn command_injection(v: &FileView) -> Vec<Candidate> {
    let mut out = vec![];
    for (n, line) in v.added_code() {
        let m = mask_strings(line);
        let interp = interpolated(&m, line, v.lang);
        let window = v.text(LineRange::new(n, (n + 3).min(v.len())));
        let hit = match v.lang {
            Language::Python => {
                (PY_OS_SYSTEM.is_match(&m)
                    && (interp || {
                        static R: Lazy<Regex> = Lazy::new(|| Regex::new(r"(system|popen)\(\s*[A-Za-z_]").unwrap());
                        R.deref()
                    }
                    .is_match(&m)))
                    || (PY_SHELL_TRUE.is_match(&m)
                        && (interp
                            || !{
                                static R: Lazy<Regex> = Lazy::new(|| Regex::new(r#"\(\s*["']"#).unwrap());
                                R.deref()
                            }
                            .is_match(&m)))
            }
            Language::JavaScript | Language::TypeScript | Language::Tsx => JS_EXEC.is_match(&m) && interp,
            Language::Rust => {
                RUST_SHELL.is_match(line) && (RUST_FORMAT.is_match(&window) || window.contains(".arg(&") && window.contains("\"-c\""))
            }
            Language::Go => GO_SHELL.is_match(line) && (interp || GO_SPRINTF.is_match(&window)),
            Language::Java => JAVA_EXEC.is_match(&m) && interp,
            Language::Unknown => false,
        };
        if hit {
            out.push(v.candidate("command_injection", "security/command-injection", C::Injection, S::Critical, 0.8, LineRange::single(n),
                "Shell command built from dynamic input (command injection)",
                "A shell is invoked with a command string assembled at runtime; metacharacters in any interpolated value (`;`, `&&`, `$()`) execute arbitrary commands. Pass an argument vector without a shell, and validate inputs."));
        }
    }
    out
}

pub fn path_traversal(v: &FileView) -> Vec<Candidate> {
    if v.is_test {
        return vec![];
    }
    let mut out = vec![];
    // Variables assigned from request input in this file (added or context lines).
    let mut tainted: Vec<(String, u32)> = vec![];
    for n in 1..=v.len() {
        let l = v.line(n);
        if USER_INPUT.is_match(l) {
            if let Some(c) = ASSIGN_VAR.captures(&mask_strings(l)) {
                tainted.push((c[1].to_string(), n));
            }
        }
    }
    for (n, line) in v.added_code() {
        let m = mask_strings(line);
        if !FS_SINK.is_match(&m) {
            continue;
        }
        let direct = USER_INPUT.is_match(line);
        let via_var = tainted.iter().find(|(var, at)| {
            *at < n && n - *at <= 25 && crate::util::find_word(&m, var).is_some() && !m.trim_start().starts_with(&format!("{var} ="))
        });
        if !direct && via_var.is_none() {
            continue;
        }
        let ctx = v.text(LineRange::new(n.saturating_sub(5).max(1), (n + 3).min(v.len())));
        if PATH_SANITIZE.is_match(&ctx) {
            continue;
        }
        let what =
            via_var.map(|(var, at)| format!("`{var}` (from request input on line {at})")).unwrap_or_else(|| "request input".to_string());
        out.push(v.candidate("path_traversal", "security/path-traversal", C::Injection, S::High, if direct { 0.75 } else { 0.7 }, LineRange::single(n),
            "User-controlled value used in a filesystem path (path traversal)",
            format!("{what} flows into a filesystem path without normalization or a base-directory check; `../` sequences or absolute paths escape the intended directory.")));
    }
    out
}

pub fn tls_disabled(v: &FileView) -> Vec<Candidate> {
    v.added_code()
        .into_iter()
        .filter(|(_, l)| TLS_OFF.is_match(l))
        .map(|(n, _)| {
            v.candidate("tls_disabled", "security/tls-verification-disabled", C::InsecureConfig, if v.is_test { S::Low } else { S::High }, if v.is_test { 0.5 } else { 0.9 }, LineRange::single(n),
                "TLS certificate verification is disabled",
                "Disabling certificate/hostname verification lets anyone on the network path impersonate the server (MITM) and read or alter traffic. Configure a trusted CA bundle instead.")
        })
        .collect()
}

pub fn permissive_cors(v: &FileView) -> Vec<Candidate> {
    let mut out = vec![];
    for (n, line) in v.added_code() {
        if !CORS_ANY.is_match(line) {
            continue;
        }
        let lo = n.saturating_sub(10).max(1);
        let hi = (n + 10).min(v.len());
        if let Some(k) = (lo..=hi).find(|k| CORS_CREDS.is_match(v.line(*k))) {
            out.push(v.candidate("permissive_cors", "security/cors-wildcard-credentials", C::InsecureConfig, S::High, 0.8, LineRange::new(n.min(k), n.max(k)),
                "CORS allows any origin together with credentials",
                "A wildcard/reflected origin combined with `credentials: true` lets any website make authenticated requests with the user's cookies and read the responses. Restrict origins to an explicit allow-list."));
        }
    }
    out
}

pub fn weak_password_hash(v: &FileView) -> Vec<Candidate> {
    let mut out = vec![];
    for (n, line) in v.added_code() {
        if !WEAK_HASH.is_match(line) {
            continue;
        }
        let ctx = v.text(LineRange::new(n.saturating_sub(3).max(1), (n + 3).min(v.len())));
        if !PASSWORDISH.is_match(&ctx) {
            continue;
        }
        out.push(v.candidate("weak_password_hash", "security/weak-password-hash", C::InsecureConfig, S::High, 0.8, LineRange::single(n),
            "Password hashed with a fast, broken hash (MD5/SHA-1)",
            "MD5/SHA-1 are fast and unsalted here, so leaked hashes are cracked quickly with GPUs/rainbow tables. Use a password KDF (argon2id, bcrypt, scrypt)."));
    }
    out
}

pub fn dynamic_eval(v: &FileView) -> Vec<Candidate> {
    if !(v.is_js() || v.lang == Language::Python) || v.is_test {
        return vec![];
    }
    let mut out = vec![];
    for (n, line) in v.added_code() {
        let m = mask_strings(line);
        let Some(c) = EVAL.captures(&m) else { continue };
        let start = c.get(2).map(|g| g.start()).unwrap_or(0);
        let rest = &m[start..];
        let open = match rest.find('(') {
            Some(i) => i,
            None => continue,
        };
        let arg = crate::util::paren_contents(&rest[open..]).unwrap_or("").trim().to_string();
        if arg.is_empty()
            || arg.starts_with('"')
            || arg.starts_with('\'') && !arg.contains('+')
            || arg.starts_with('`') && !line.contains("${")
        {
            continue; // literal argument
        }
        if v.lang == Language::JavaScript && m.contains(".exec(") {
            continue; // RegExp.exec
        }
        let user = USER_INPUT.is_match(line);
        let (sev, conf) = if user { (S::Critical, 0.85) } else { (S::Medium, 0.55) };
        out.push(v.candidate("dynamic_eval", "security/eval-dynamic", C::Injection, sev, conf, LineRange::single(n),
            format!("`{}` executes dynamically built code", &c[2]),
            if user { "Request-controlled input is evaluated as code: remote code execution." } else { "Evaluating a non-literal string runs whatever code ends up in it; if any part is attacker-influenced this is code injection. Parse data instead (e.g. JSON.parse / ast.literal_eval)." }));
    }
    out
}

pub fn analyzers() -> Vec<(&'static str, Analyzer)> {
    vec![
        ("sql_injection", sql_injection as Analyzer),
        ("command_injection", command_injection),
        ("path_traversal", path_traversal),
        ("hardcoded_secrets", secrets::hardcoded_secrets),
        ("tls_disabled", tls_disabled),
        ("permissive_cors", permissive_cors),
        ("weak_password_hash", weak_password_hash),
        ("dynamic_eval", dynamic_eval),
        ("route_auth", auth::routes_missing_auth),
    ]
}

#[cfg(test)]
mod sql_tests {
    use super::*;
    use std::collections::BTreeSet;

    fn run(src: &str, lang: Language) -> Vec<Candidate> {
        let added: BTreeSet<u32> = (1..=src.lines().count() as u32).collect();
        let v = FileView { path: "db.js", lang, lines: src.lines().collect(), added: &added, symbols: &[], is_test: false };
        sql_injection(&v)
    }

    #[test]
    fn bare_query_helper_with_concatenation_is_flagged() {
        let src = r#"  const res = await query("SELECT id, email FROM users WHERE email LIKE '%" + email + "%'");"#;
        assert_eq!(run(src, Language::JavaScript).len(), 1);
    }

    #[test]
    fn parameterized_bare_helper_is_not_flagged() {
        let src = r#"  const res = await query('SELECT id, email, tier FROM users WHERE id = $1', [id]);"#;
        assert!(run(src, Language::JavaScript).is_empty());
        // `runQuery`-style names that merely contain "query" are not bare sinks.
        let src = r#"  log.myquery("SELECT * FROM t WHERE a = " + a);"#;
        assert!(run(src, Language::JavaScript).is_empty());
    }
}
