//! Small text utilities shared by analyzers, regression checks and validation.

use mantis_core::Language;

/// gitignore-ish glob: `**` spans directories, `*` and `?` stay within a segment.
/// A pattern without `/` matches the file name anywhere (like `.gitignore`).
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    let path = path.trim_start_matches("./");
    if !pattern.contains('/') {
        let name = path.rsplit('/').next().unwrap_or(path);
        return glob_seg(pattern.as_bytes(), name.as_bytes()) || glob_rec(pattern.as_bytes(), path.as_bytes());
    }
    glob_rec(pattern.trim_start_matches('/').as_bytes(), path.as_bytes())
}

fn glob_rec(p: &[u8], s: &[u8]) -> bool {
    if p.is_empty() {
        return s.is_empty();
    }
    if p.starts_with(b"**") {
        let rest = p[2..].strip_prefix(b"/").unwrap_or(&p[2..]);
        if glob_rec(rest, s) {
            return true;
        }
        for i in 0..s.len() {
            if (s[i] == b'/' || rest.is_empty()) && glob_rec(rest, &s[i + 1..]) {
                return true;
            }
        }
        return false;
    }
    match p[0] {
        b'*' => {
            for i in 0..=s.len() {
                if i > 0 && s[i - 1] == b'/' {
                    break;
                }
                if glob_rec(&p[1..], &s[i..]) {
                    return true;
                }
            }
            false
        }
        b'?' => !s.is_empty() && s[0] != b'/' && glob_rec(&p[1..], &s[1..]),
        c => !s.is_empty() && s[0] == c && glob_rec(&p[1..], &s[1..]),
    }
}

fn glob_seg(p: &[u8], s: &[u8]) -> bool {
    !s.contains(&b'/') && glob_rec(p, s)
}

/// Collapse all whitespace runs to single spaces and trim.
pub fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Marker used in evidence snippets to avoid re-publishing secret values.
pub const REDACTED: &str = "[REDACTED]";

/// Does `snippet` occur in `text` (whitespace-normalized)? `[REDACTED]` in the
/// snippet matches any non-empty run of characters.
pub fn snippet_matches(snippet: &str, text: &str) -> bool {
    let sn = normalize_ws(snippet);
    let tx = normalize_ws(text);
    if sn.is_empty() {
        return false;
    }
    if !sn.contains(REDACTED) {
        return tx.contains(&sn);
    }
    let parts: Vec<&str> = sn.split(REDACTED).collect();
    let pattern = parts.iter().map(|p| regex::escape(p)).collect::<Vec<_>>().join(".+?");
    regex::Regex::new(&pattern).map(|re| re.is_match(&tx)).unwrap_or(false)
}

pub fn is_test_path(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    let name = p.rsplit('/').next().unwrap_or(&p);
    p.contains("/tests/")
        || p.starts_with("tests/")
        || p.contains("/test/")
        || p.starts_with("test/")
        || p.contains("__tests__")
        || p.contains("/spec/")
        || name.starts_with("test_")
        || name.ends_with("_test.go")
        || name.ends_with("_test.py")
        || name.ends_with("_test.rs")
        || name.contains(".test.")
        || name.contains(".spec.")
        || name.ends_with("test.java")
        || name.ends_with("tests.java")
}

/// Line comment check for the common syntaxes.
pub fn is_comment_line(line: &str, lang: Language) -> bool {
    let t = line.trim_start();
    match lang {
        Language::Python => t.starts_with('#'),
        Language::Unknown => t.starts_with('#') || t.starts_with("//"),
        _ => t.starts_with("//") || t.starts_with("/*") || t.starts_with("* ") || t == "*" || t.starts_with("*/"),
    }
}

/// Replace the contents of string literals with `_` (keeps quotes and length).
/// Used so code patterns are not matched inside strings.
pub fn mask_strings(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in line.chars() {
        match quote {
            Some(q) => {
                if escaped {
                    escaped = false;
                    out.push('_');
                } else if c == '\\' {
                    escaped = true;
                    out.push('_');
                } else if c == q {
                    quote = None;
                    out.push(c);
                } else {
                    out.push('_');
                }
            }
            None => {
                if c == '"' || c == '\'' || c == '`' {
                    quote = Some(c);
                }
                out.push(c);
            }
        }
    }
    out
}

/// Shannon entropy (bits per char).
pub fn shannon_entropy(s: &str) -> f64 {
    let n = s.chars().count() as f64;
    if n == 0.0 {
        return 0.0;
    }
    let mut counts = std::collections::HashMap::new();
    for c in s.chars() {
        *counts.entry(c).or_insert(0usize) += 1;
    }
    counts
        .values()
        .map(|&c| {
            let p = c as f64 / n;
            -p * p.log2()
        })
        .sum()
}

/// Given text starting at an opening `(`, return the content up to the matching `)`.
pub fn paren_contents(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.first() != Some(&b'(') {
        return None;
    }
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut esc = false;
    for (i, &b) in bytes.iter().enumerate() {
        if let Some(q) = quote {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == q {
                quote = None;
            }
            continue;
        }
        match b {
            b'"' | b'\'' | b'`' => quote = Some(b),
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[1..i]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Split on top-level commas (ignoring nested brackets and strings).
pub fn split_top_level(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut esc = false;
    let mut prev = ' ';
    for c in s.chars() {
        if let Some(q) = quote {
            cur.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == q {
                quote = None;
            }
            prev = c;
            continue;
        }
        match c {
            '"' | '\'' | '`' => {
                quote = Some(c);
                cur.push(c);
            }
            '(' | '[' | '{' | '<' => {
                depth += 1;
                cur.push(c);
            }
            ')' | ']' | '}' => {
                depth -= 1;
                cur.push(c);
            }
            '>' if prev != '=' && prev != '-' => {
                depth -= 1;
                cur.push(c);
            }
            ',' if depth <= 0 => {
                out.push(std::mem::take(&mut cur).trim().to_string());
            }
            _ => cur.push(c),
        }
        prev = c;
    }
    let last = cur.trim().to_string();
    if !last.is_empty() || !out.is_empty() {
        out.push(last);
    }
    out.retain(|p| !p.is_empty());
    out
}

/// Accepted positional argument counts of a function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Arity {
    pub required: u32,
    /// None = variadic.
    pub max: Option<u32>,
}

impl Arity {
    pub fn accepts(&self, n: u32) -> bool {
        n >= self.required && self.max.is_none_or(|m| n <= m)
    }
}

impl std::fmt::Display for Arity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.max {
            Some(m) if m == self.required => write!(f, "{m}"),
            Some(m) => write!(f, "{}..{m}", self.required),
            None => write!(f, "{}+", self.required),
        }
    }
}

/// Arity from a signature text (`fn f(&self, a: u32)`, `def f(self, a, b=1)`,
/// `function f(a, ...rest)`), looking at the parameter list after `name`.
pub fn signature_arity(signature: &str, name: &str) -> Option<Arity> {
    let start = find_word(signature, name).map(|i| i + name.len()).unwrap_or(0);
    let rest = &signature[start..];
    let open = rest.find('(')?;
    let params = paren_contents(&rest[open..])?;
    let mut required = 0u32;
    let mut total = 0u32;
    let mut variadic = false;
    for p in split_top_level(params) {
        let p = p.trim();
        let bare = p.trim_start_matches("mut ").trim();
        if matches!(bare, "self" | "&self" | "&mut self" | "cls" | "/" | "*")
            || bare.starts_with("self:")
            || bare.starts_with("&'")
            || bare.starts_with("this:")
            || bare.starts_with("this ")
        {
            continue;
        }
        if p.starts_with('*') || p.starts_with("...") || p.contains("...") {
            variadic = true;
            continue;
        }
        total += 1;
        let optional = p.contains('=') && !p.contains("=>") || p.split(':').next().is_some_and(|n| n.trim_end().ends_with('?'));
        if !optional {
            required += 1;
        }
    }
    Some(Arity { required, max: if variadic { None } else { Some(total) } })
}

/// Number of positional arguments at a call `name(` found in `text`.
/// None when it cannot be determined (spread/keyword args, unbalanced parens).
pub fn call_arg_count(text: &str, name: &str) -> Option<u32> {
    let mut search_from = 0;
    while let Some(rel) = find_word(&text[search_from..], name) {
        let at = search_from + rel + name.len();
        let rest = text[at..].trim_start();
        if rest.starts_with('(') {
            let args = paren_contents(rest)?;
            let parts = split_top_level(args);
            if parts.iter().any(|a| a.starts_with("...") || a.starts_with('*')) {
                return None;
            }
            if parts.iter().any(|a| {
                let m = mask_strings(a);
                m.contains('=') && !m.contains("==") && !m.contains("=>") && !m.contains("!=") && !m.contains("<=") && !m.contains(">=")
            }) {
                return None; // keyword args
            }
            return Some(parts.len() as u32);
        }
        search_from = at;
    }
    None
}

/// Byte index of `word` in `s` at identifier boundaries.
pub fn find_word(s: &str, word: &str) -> Option<usize> {
    if word.is_empty() {
        return None;
    }
    let is_ident = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut from = 0;
    while let Some(i) = s[from..].find(word) {
        let at = from + i;
        let before = s[..at].chars().next_back();
        let after = s[at + word.len()..].chars().next();
        if !before.is_some_and(is_ident) && !after.is_some_and(is_ident) {
            return Some(at);
        }
        from = at + word.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob_match("**/*.lock", "Cargo.lock"));
        assert!(glob_match("**/*.lock", "a/b/yarn.lock"));
        assert!(glob_match("**/dist/**", "web/dist/app.js"));
        assert!(glob_match("*.min.js", "static/x.min.js"));
        assert!(glob_match("src/*.rs", "src/a.rs"));
        assert!(!glob_match("src/*.rs", "src/a/b.rs"));
        assert!(!glob_match("**/vendor/**", "src/main.rs"));
    }

    #[test]
    fn arity_parsing() {
        assert_eq!(signature_arity("fn f(&self, a: u32, b: Vec<(u8, u8)>) -> u8", "f"), Some(Arity { required: 2, max: Some(2) }));
        assert_eq!(signature_arity("def f(self, a, b=1, *args)", "f"), Some(Arity { required: 1, max: None }));
        assert_eq!(signature_arity("export function g(a: string, b?: number)", "g"), Some(Arity { required: 1, max: Some(2) }));
        assert_eq!(signature_arity("func (s *S) Do(ctx context.Context, n int) error", "Do"), Some(Arity { required: 2, max: Some(2) }));
        assert_eq!(call_arg_count("x = compute(a, f(b, c))", "compute"), Some(2));
        assert_eq!(call_arg_count("compute()", "compute"), Some(0));
        assert_eq!(call_arg_count("compute(a, key=1)", "compute"), None);
        assert_eq!(call_arg_count("recompute(a)", "compute"), None);
    }

    #[test]
    fn snippets_and_masking() {
        assert!(snippet_matches("let  x = 1;", "    let x = 1;\n"));
        assert!(snippet_matches("token = \"[REDACTED]\"", "token = \"ghp_abc\""));
        assert!(!snippet_matches("token = 2", "token = 1"));
        assert_eq!(mask_strings("a(\"x,y\") + 'z'"), "a(\"___\") + '_'");
        assert!(shannon_entropy("aaaa") < 0.1);
        assert!(shannon_entropy("aB3$xY9!kLm2") > 3.0);
    }
}
