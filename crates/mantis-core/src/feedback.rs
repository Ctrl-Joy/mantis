//! Feedback tuning: what the team's 👍/👎 votes teach the next review
//! (Greptile-style "make more like this" / "stop making these").
//!
//! Built by the server from stored votes, carried in `ReviewRequest::tuning`, and
//! applied by the validator (suppress findings similar to rejected ones, lower
//! the confidence bar for findings similar to endorsed ones) and by the agents
//! (prompt hint). Critical findings and logic/security categories are never
//! suppressed by it.

use crate::review::FindingCategory;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Titles at least this similar (token Jaccard) count as "the same kind of comment".
pub const SIMILARITY_THRESHOLD: f32 = 0.5;
/// Confidence-bar reduction for findings similar to endorsed ones.
pub const ENDORSED_CONFIDENCE_BONUS: f32 = 0.1;

/// One voted-on finding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeedbackExample {
    pub category: FindingCategory,
    pub title: String,
    pub path: String,
    /// The reason given with the vote, if any ("we don't enforce this in tests").
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FeedbackTuning {
    /// Net-downvoted or dismissed findings: "stop making these comments".
    #[serde(default)]
    pub rejected: Vec<FeedbackExample>,
    /// Net-upvoted findings: "make more comments like this".
    #[serde(default)]
    pub endorsed: Vec<FeedbackExample>,
}

fn tokens(s: &str) -> HashSet<String> {
    const STOP: [&str; 14] = ["a", "an", "the", "of", "in", "on", "to", "is", "be", "and", "or", "for", "with", "may"];
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 1)
        .map(|w| w.to_lowercase())
        .filter(|w| !STOP.contains(&w.as_str()))
        .collect()
}

fn category_slug(c: FindingCategory) -> String {
    serde_json::to_value(c).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// Token-set Jaccard similarity of two finding titles, in [0, 1].
pub fn title_similarity(a: &str, b: &str) -> f32 {
    let (ta, tb) = (tokens(a), tokens(b));
    if ta.is_empty() || tb.is_empty() {
        return 0.0;
    }
    ta.intersection(&tb).count() as f32 / ta.union(&tb).count() as f32
}

impl FeedbackTuning {
    pub fn is_empty(&self) -> bool {
        self.rejected.is_empty() && self.endorsed.is_empty()
    }

    fn best<'a>(list: &'a [FeedbackExample], category: FindingCategory, title: &str) -> Option<&'a FeedbackExample> {
        list.iter()
            .filter(|e| e.category == category)
            .map(|e| (e, title_similarity(&e.title, title)))
            .filter(|(_, s)| *s >= SIMILARITY_THRESHOLD)
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(e, _)| e)
    }

    /// The rejected example a new finding resembles, if any.
    pub fn rejected_match(&self, category: FindingCategory, title: &str) -> Option<&FeedbackExample> {
        Self::best(&self.rejected, category, title)
    }

    /// The endorsed example a new finding resembles, if any.
    pub fn endorsed_match(&self, category: FindingCategory, title: &str) -> Option<&FeedbackExample> {
        Self::best(&self.endorsed, category, title)
    }

    /// Prompt text telling agents what this team values and rejects.
    pub fn prompt_hint(&self) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let line = |e: &FeedbackExample| {
            let why = e.reason.as_deref().map(|r| format!(" — reason: {}", r.chars().take(160).collect::<String>())).unwrap_or_default();
            format!("- [{}] {}{}", category_slug(e.category), e.title, why)
        };
        let mut s = String::from("## Team feedback on earlier MANTIS comments\n");
        if !self.rejected.is_empty() {
            s.push_str("The team marked these as unhelpful; do not raise similar points unless the issue is critical:\n");
            for e in self.rejected.iter().take(12) {
                s.push_str(&line(e));
                s.push('\n');
            }
        }
        if !self.endorsed.is_empty() {
            s.push_str("The team found these valuable; similar issues are worth reporting:\n");
            for e in self.endorsed.iter().take(8) {
                s.push_str(&line(e));
                s.push('\n');
            }
        }
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(cat: FindingCategory, title: &str) -> FeedbackExample {
        FeedbackExample { category: cat, title: title.into(), path: "a.rs".into(), reason: None }
    }

    #[test]
    fn similarity_and_matching() {
        assert!(title_similarity("Missing semicolon on line 23", "Missing semicolon on line 45") >= SIMILARITY_THRESHOLD);
        assert!(title_similarity("Missing semicolon", "SQL injection in query builder") < 0.1);
        let t = FeedbackTuning { rejected: vec![ex(FindingCategory::Style, "Prefer const over let for x")], endorsed: vec![] };
        assert!(t.rejected_match(FindingCategory::Style, "Prefer const over let for y").is_some());
        assert!(t.rejected_match(FindingCategory::NullReference, "Prefer const over let for y").is_none(), "category must match");
        assert!(t.prompt_hint().unwrap().contains("Prefer const over let for x"));
        assert!(FeedbackTuning::default().prompt_hint().is_none());
    }
}
