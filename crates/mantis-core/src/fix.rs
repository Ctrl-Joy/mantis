//! One-click fix hand-off (Cursor Bugbot "Fix in Cursor", Greptile "Fix with
//! your Agent"): an agent-ready prompt for a finding, the documented Cursor
//! prompt deeplinks, and a `git apply`-able patch for concrete replacements.
//!
//! Cursor deeplinks (cursor.com/docs/reference/deeplinks):
//! `cursor://anysphere.cursor-deeplink/prompt?text=…` and the web form
//! `https://cursor.com/link/prompt?text=…`. The prompt is pre-filled and is
//! never executed without the user's confirmation. GitHub strips custom URL
//! schemes from comments, so PR comments use the web form.

use crate::review::{Evidence, Finding};

/// Prompts longer than this are cut for links (the full prompt stays available via the API / UI).
pub const LINK_PROMPT_MAX: usize = 3500;

#[derive(Debug, Clone, Default)]
pub struct FixContext {
    pub repo: String,
    pub branch: Option<String>,
    pub head_sha: Option<String>,
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Agent prompt for fixing one finding.
pub fn fix_prompt(f: &Finding, ctx: &FixContext) -> String {
    let loc = if f.location.lines.start == f.location.lines.end {
        format!("{}:{}", f.location.path, f.location.lines.start)
    } else {
        format!("{}:{}-{}", f.location.path, f.location.lines.start, f.location.lines.end)
    };
    let mut s = format!("Fix this issue found by MANTIS code review in {}", ctx.repo);
    if let Some(b) = &ctx.branch {
        s.push_str(&format!(" (branch `{b}`)"));
    }
    s.push_str(".\n\n");
    s.push_str(&format!("Issue: {}\nSeverity: {:?}\nLocation: {loc}\n", f.title.trim(), f.severity));
    if !f.body.trim().is_empty() {
        s.push_str(&format!("\nDetails:\n{}\n", cut(f.body.trim(), 1500)));
    }
    let code: Vec<&Evidence> = f.evidence.iter().filter(|e| matches!(e, Evidence::Code { .. })).take(2).collect();
    for e in code {
        if let Evidence::Code { location, snippet } = e {
            s.push_str(&format!("\nCode at {}:{}:\n```\n{}\n```\n", location.path, location.lines.start, cut(snippet, 800)));
        }
    }
    if let Some(fix) = &f.suggested_fix {
        if !fix.description.trim().is_empty() {
            s.push_str(&format!("\nSuggested fix: {}\n", fix.description.trim()));
        }
        if let Some(rep) = &fix.replacement {
            s.push_str(&format!(
                "\nProposed replacement for {}:{}-{}:\n```\n{}\n```\n",
                fix.location.path,
                fix.location.lines.start,
                fix.location.lines.end,
                cut(rep, 1500)
            ));
        }
    }
    s.push_str(
        "\nMake the smallest change that fixes the issue. Verify the issue is real first; if it is not, explain why instead of changing code. \
         Add or update a test that fails before the fix and passes after it when the project has tests. Do not change unrelated code.",
    );
    s
}

/// RFC 3986 percent-encoding of a query value.
pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3 / 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// `https://cursor.com/link/prompt?text=…` (works from GitHub comments).
pub fn cursor_web_link(prompt: &str) -> String {
    format!("https://cursor.com/link/prompt?text={}", url_encode(&cut(prompt, LINK_PROMPT_MAX)))
}

/// `cursor://anysphere.cursor-deeplink/prompt?text=…` (opens the desktop app directly).
pub fn cursor_app_link(prompt: &str) -> String {
    format!("cursor://anysphere.cursor-deeplink/prompt?text={}", url_encode(&cut(prompt, LINK_PROMPT_MAX)))
}

/// Shell command that starts Claude Code with the prompt (single-quoted for POSIX shells).
pub fn claude_code_command(prompt: &str) -> String {
    format!("claude '{}'", prompt.replace('\'', "'\\''"))
}

/// Unified diff replacing lines `start..=end` (1-based) of `original` with
/// `replacement`, with 3 lines of context. `None` if the range is invalid or
/// nothing changes.
pub fn unified_patch(path: &str, original: &str, start: u32, end: u32, replacement: &str) -> Option<String> {
    let lines: Vec<&str> = original.split_inclusive('\n').collect();
    let (s, e) = (start.max(1) as usize - 1, end as usize);
    if start == 0 || e < s + 1 || e > lines.len() {
        return None;
    }
    let ends_nl = |l: &str| l.ends_with('\n');
    let mut new: Vec<String> = replacement.split_inclusive('\n').map(str::to_string).collect();
    // Keep the original line ending of the replaced block's last line.
    if let Some(last) = new.last_mut() {
        if !ends_nl(last) && ends_nl(lines[e - 1]) {
            last.push('\n');
        }
    }
    let old: Vec<&str> = lines[s..e].to_vec();
    if old.iter().map(|l| l.to_string()).collect::<Vec<_>>() == new {
        return None;
    }
    let ctx_start = s.saturating_sub(3);
    let ctx_end = (e + 3).min(lines.len());
    let before = &lines[ctx_start..s];
    let after = &lines[e..ctx_end];
    let old_count = before.len() + old.len() + after.len();
    let new_count = before.len() + new.len() + after.len();
    let mut out = format!("--- a/{path}\n+++ b/{path}\n@@ -{},{} +{},{} @@\n", ctx_start + 1, old_count, ctx_start + 1, new_count);
    let mut push = |prefix: char, line: &str| {
        out.push(prefix);
        out.push_str(line);
        if !line.ends_with('\n') {
            out.push_str("\n\\ No newline at end of file\n");
        }
    };
    for l in before {
        push(' ', l);
    }
    for l in &old {
        push('-', l);
    }
    for l in &new {
        push('+', l);
    }
    for l in after {
        push(' ', l);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding_and_links() {
        assert_eq!(url_encode("a b&c/é"), "a%20b%26c%2F%C3%A9");
        let l = cursor_web_link("Fix it");
        assert_eq!(l, "https://cursor.com/link/prompt?text=Fix%20it");
        assert!(cursor_app_link("x").starts_with("cursor://anysphere.cursor-deeplink/prompt?text="));
        assert!(cursor_web_link(&"y".repeat(10_000)).len() < 3 * LINK_PROMPT_MAX + 64);
        assert_eq!(claude_code_command("it's"), "claude 'it'\\''s'");
    }

    #[test]
    fn patch_applies_with_git() {
        let dir = std::env::temp_dir().join(format!("mantis-patch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let original = "a\nb\nif (x > 100 && x < 0) {\n  bad();\n}\nc\nd\n";
        std::fs::write(dir.join("f.js"), original).unwrap();
        let patch = unified_patch("f.js", original, 3, 3, "if (x > 100 || x < 0) {").unwrap();
        std::fs::write(dir.join("fix.patch"), &patch).unwrap();
        let ok = std::process::Command::new("git").args(["apply", "fix.patch"]).current_dir(&dir).status().map(|s| s.success());
        if let Ok(ok) = ok {
            assert!(ok, "git apply failed:\n{patch}");
            assert_eq!(std::fs::read_to_string(dir.join("f.js")).unwrap(), original.replace("&&", "||"));
        }
        assert!(unified_patch("f.js", original, 3, 3, "if (x > 100 && x < 0) {").is_none(), "no-op");
        assert!(unified_patch("f.js", original, 9, 10, "z").is_none(), "out of range");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
