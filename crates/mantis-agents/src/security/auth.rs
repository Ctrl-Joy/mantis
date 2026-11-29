//! Route handlers registered without the auth middleware/decorator that their
//! sibling routes in the same file use (Express-style and Flask/FastAPI).

use crate::bug_detection::{Candidate, FileView};
use mantis_core::{FindingCategory as C, Language, LineRange, Severity as S};
use once_cell::sync::Lazy;
use regex::Regex;

static EXPRESS_ROUTE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"\b(app|router|api|server)\.(get|post|put|patch|delete)\(\s*['"`]([^'"`]+)['"`]\s*,(?P<rest>.*)$"#).unwrap());
static PY_ROUTE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"^\s*@(app|router|bp|blueprint|api)\.(route|get|post|put|patch|delete)\(\s*['"]([^'"]+)['"]"#).unwrap());
pub static AUTH_HINT: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(auth\w*|requireAuth|ensureAuth\w*|isAuthenticated|authenticate\w*|login_required|jwt\w*|verifyToken|requireUser|requireLogin|protect(ed)?|passport\.authenticate|permission_required|requires_auth|get_current_user|current_user|Depends\(\s*\w*auth\w*)").unwrap()
});

fn first_auth_token(s: &str) -> Option<String> {
    AUTH_HINT.find(&crate::util::mask_strings(s)).map(|m| m.as_str().to_string())
}

/// Returns candidates for added routes lacking the auth hint used by ≥2 sibling routes.
pub fn routes_missing_auth(v: &FileView) -> Vec<Candidate> {
    if v.is_test {
        return vec![];
    }
    // (line, path, has_auth, auth token)
    let mut routes: Vec<(u32, String, bool, Option<String>)> = vec![];
    for n in 1..=v.len() {
        let l = v.line(n);
        if v.is_js() {
            if let Some(c) = EXPRESS_ROUTE.captures(l) {
                let tok = first_auth_token(&c["rest"]);
                routes.push((n, c[3].to_string(), tok.is_some(), tok));
            }
        } else if v.lang == Language::Python {
            if let Some(c) = PY_ROUTE.captures(l) {
                // decorators directly above/below + the def line's parameters
                let end = (n + 1..=(n + 6).min(v.len()))
                    .find(|k| {
                        let t = v.line(*k).trim_start();
                        t.starts_with("def ") || t.starts_with("async def ")
                    })
                    .unwrap_or(n);
                let tok = first_auth_token(&v.text(LineRange::new(n, end)));
                routes.push((n, c[3].to_string(), tok.is_some(), tok));
            }
        }
    }
    if routes.len() < 3 {
        return vec![];
    }
    // Global middleware (`app.use(auth)`) protects everything registered after it.
    let global_auth = (1..=v.len()).any(|k| {
        let l = v.line(k);
        (l.contains(".use(") || l.contains("before_request")) && AUTH_HINT.is_match(l)
    });
    if global_auth {
        return vec![];
    }
    let siblings_with_auth: Vec<&(u32, String, bool, Option<String>)> = routes.iter().filter(|r| r.2 && !v.is_added(r.0)).collect();
    if siblings_with_auth.len() < 2 {
        return vec![];
    }
    let token = siblings_with_auth[0].3.clone().unwrap_or_default();
    let public_like = |p: &str| {
        let p = p.to_ascii_lowercase();
        [
            "login", "signin", "sign-in", "signup", "register", "health", "status", "public", "webhook", "callback", "logout", "ping",
            "metrics", "docs", "openapi",
        ]
        .iter()
        .any(|k| p.contains(k))
    };
    routes
        .iter()
        .filter(|r| v.is_added(r.0) && !r.2 && !public_like(&r.1))
        .map(|r| {
            let mut c = v.candidate("route_missing_auth", "security/route-missing-auth", C::AuthN, S::High, 0.7, LineRange::single(r.0),
                format!("Route `{}` is registered without the auth check its siblings use", r.1),
                format!("{} other routes in this file are protected by `{token}`, but this new route is not, so it is reachable without authentication.", siblings_with_auth.len()));
            c.related = siblings_with_auth
                .iter()
                .take(3)
                .map(|s| mantis_core::CodeLocation { path: v.path.to_string(), lines: LineRange::single(s.0) })
                .collect();
            c
        })
        .collect()
}
