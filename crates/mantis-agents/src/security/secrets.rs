//! Hardcoded secret detection: well-known token prefixes plus high-entropy
//! literals assigned to key/secret/token/password-like names. Evidence
//! snippets redact the secret value (`[REDACTED]`) so the review comment does
//! not republish it.

use crate::bug_detection::{Candidate, FileView};
use crate::util::{shannon_entropy, REDACTED};
use mantis_core::{FindingCategory as C, LineRange, Severity as S};
use once_cell::sync::Lazy;
use regex::Regex;

struct Pattern {
    id: &'static str,
    name: &'static str,
    re: Regex,
    severity: S,
}

static PATTERNS: Lazy<Vec<Pattern>> = Lazy::new(|| {
    let p = |id, name, re: &str, severity| Pattern { id, name, re: Regex::new(re).unwrap(), severity };
    vec![
        p("secret/aws-access-key", "AWS access key ID", r"\b(AKIA|ASIA)[0-9A-Z]{16}\b", S::Critical),
        p("secret/github-token", "GitHub token", r"\b(ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{36,}\b", S::Critical),
        p("secret/github-pat", "GitHub fine-grained token", r"\bgithub_pat_[A-Za-z0-9_]{22,}\b", S::Critical),
        p("secret/anthropic-key", "Anthropic API key", r"\bsk-ant-[A-Za-z0-9_\-]{20,}", S::Critical),
        p("secret/openai-style-key", "API secret key (sk-…)", r"\bsk-(proj-|live-|test-)?[A-Za-z0-9]{20,}\b", S::Critical),
        p("secret/slack-token", "Slack token", r"\bxox[abposr]-[A-Za-z0-9-]{10,}", S::Critical),
        p("secret/stripe-live", "Stripe live key", r"\b(sk|rk)_live_[A-Za-z0-9]{16,}\b", S::Critical),
        p("secret/google-api-key", "Google API key", r"\bAIza[0-9A-Za-z_\-]{35}\b", S::High),
        p("secret/private-key", "Private key", r"-----BEGIN ((RSA|EC|DSA|OPENSSH|PGP|ENCRYPTED) )?PRIVATE KEY( BLOCK)?-----", S::Critical),
    ]
});

static ASSIGNED_SECRET: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?i)\b([\w.\-]*(api[_-]?key|secret|token|passw(or)?d|passwd|pwd|private[_-]?key|access[_-]?key|auth)[\w\-]*)["']?\s*(:=|=|:)\s*(?:[bru]?)["']([^"'\s]{8,})["']"#).unwrap()
});

const PLACEHOLDERS: [&str; 16] = [
    "example",
    "xxxx",
    "changeme",
    "change_me",
    "dummy",
    "placeholder",
    "your_",
    "your-",
    "<",
    "${",
    "{{",
    "redacted",
    "test",
    "fake",
    "sample",
    "*****",
];

fn is_placeholder(v: &str) -> bool {
    let l = v.to_ascii_lowercase();
    PLACEHOLDERS.iter().any(|p| l.contains(p)) || v.chars().all(|c| c == v.chars().next().unwrap_or('x'))
}

fn redact_line(line: &str, secret: &str) -> String {
    line.replace(secret, REDACTED)
}

fn preview(secret: &str) -> String {
    let p: String = secret.chars().take(4).collect();
    format!("{p}…")
}

pub fn hardcoded_secrets(v: &FileView) -> Vec<Candidate> {
    let mut out = vec![];
    for (n, line) in v.added_lines() {
        let mut matched = false;
        for p in PATTERNS.iter() {
            let Some(m) = p.re.find(line) else { continue };
            let secret = m.as_str();
            if is_placeholder(secret) {
                continue;
            }
            matched = true;
            let (sev, conf) = if v.is_test { (S::Medium, 0.6) } else { (p.severity, 0.95) };
            let mut c = v.candidate("hardcoded_secret", p.id, C::SecretExposure, sev, conf, LineRange::single(n),
                format!("Hardcoded {} committed to the repository", p.name),
                format!("A {} (`{}`) is embedded in source. Anyone with repository access (and the git history, forever) can use it. Revoke/rotate it now and load it from the environment or a secret manager.", p.name, preview(secret)));
            c.snippet = redact_line(line, secret);
            out.push(c.with_fix("Read the credential from configuration/environment instead of the source file.", None));
            break;
        }
        if matched {
            continue;
        }
        if let Some(c) = ASSIGNED_SECRET.captures(line) {
            let name = c[1].to_string();
            let value = c[5].to_string();
            if is_placeholder(&value) || value.contains(' ') {
                continue;
            }
            let ent = shannon_entropy(&value);
            let lname = name.to_ascii_lowercase();
            let is_password = lname.contains("pass") || lname.contains("pwd");
            let threshold = if is_password { 2.5 } else { 3.5 };
            if ent < threshold || (!is_password && value.len() < 16) {
                continue;
            }
            // Skip obvious non-secrets: env lookups, URLs without credentials, file paths.
            if value.starts_with("http") && !value.contains('@') || value.starts_with('/') || value.contains("process.env") {
                continue;
            }
            let (sev, conf) = if v.is_test { (S::Low, 0.5) } else { (S::High, if is_password { 0.75 } else { 0.7 }) };
            let mut cand = v.candidate("hardcoded_secret", "secret/high-entropy-assignment", C::SecretExposure, sev, conf, LineRange::single(n),
                format!("Hardcoded credential assigned to `{name}`"),
                format!("`{name}` is assigned a literal that looks like a real credential (entropy {ent:.1} bits/char, value starts `{}`). Move it to configuration/secret storage and rotate it.", preview(&value)));
            cand.snippet = redact_line(line, &value);
            out.push(cand);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use mantis_core::Language;
    use std::collections::BTreeSet;

    #[test]
    fn detects_and_redacts() {
        let src = "TOKEN = \"ghp_abcdefghijklmnopqrstuvwxyzABCDEFGHIJ\"\nkey = \"AKIAIOSFODNN7EXAMPLE\"\ndb_password = \"S3cr3t!Pa55\"\nname = \"hello world\"";
        let added: BTreeSet<u32> = [1, 2, 3, 4].into_iter().collect();
        let v = FileView {
            path: "app/config.py",
            lang: Language::Python,
            lines: src.lines().collect(),
            added: &added,
            symbols: &[],
            is_test: false,
        };
        let cs = hardcoded_secrets(&v);
        assert_eq!(cs.len(), 2, "{cs:#?}");
        assert_eq!(cs[0].rule_id, "secret/github-token");
        assert!(cs[0].snippet.contains(REDACTED) && !cs[0].snippet.contains("ghp_abc"));
        assert_eq!(cs[1].rule_id, "secret/high-entropy-assignment");
    }
}
