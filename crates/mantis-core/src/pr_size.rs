//! PR size report (Graphite-style "keep PRs small").
//!
//! Graphite's guidance: PRs under 200 changed lines merge much faster, ~50 is
//! ideal, and teams commonly flag PRs above 500 lines or 10 files. The report
//! is computed by `mantis-intel::pr_size` and rendered in the review summary.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SizeBucket {
    XS,
    S,
    M,
    L,
    XL,
}

impl SizeBucket {
    /// XS ≤ 50 · S ≤ 200 · M ≤ 500 · L ≤ 1000 · XL above.
    pub fn for_lines(lines: u32) -> Self {
        match lines {
            0..=50 => SizeBucket::XS,
            51..=200 => SizeBucket::S,
            201..=500 => SizeBucket::M,
            501..=1000 => SizeBucket::L,
            _ => SizeBucket::XL,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            SizeBucket::XS => "XS",
            SizeBucket::S => "S",
            SizeBucket::M => "M",
            SizeBucket::L => "L",
            SizeBucket::XL => "XL",
        }
    }
}

/// One suggested smaller PR. Parts are ordered so each one only depends on
/// earlier parts (merge / stack them in this order).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SplitPart {
    pub title: String,
    pub files: Vec<String>,
    pub lines: u32,
    /// Indices of earlier parts this one imports from.
    pub depends_on: Vec<usize>,
    /// Graphite CLI pathspecs for `gt split --by-file` (one `-f` each).
    pub pathspecs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrSizeReport {
    /// Changed lines (additions + deletions) in reviewed files.
    pub lines: u32,
    pub additions: u32,
    pub deletions: u32,
    pub files: u32,
    /// Changed files left out of the count (lockfiles, generated, ignored).
    pub excluded_files: u32,
    pub bucket: SizeBucket,
    /// Above the configured line or file threshold.
    pub large: bool,
    pub split: Vec<SplitPart>,
}

impl PrSizeReport {
    /// `gt split` command for a part (`gt split --by-file 'a/**' --by-file 'b.rs'`).
    /// Each pathspec is POSIX single-quoted, so file names cannot trigger shell
    /// expansion when the command is pasted.
    pub fn gt_command(part: &SplitPart) -> String {
        let mut s = String::from("gt split");
        for p in &part.pathspecs {
            s.push_str(&format!(" --by-file '{}'", p.replace('\'', "'\\''")));
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gt_command_single_quotes_pathspecs() {
        let part = SplitPart {
            title: "t".into(),
            files: vec![],
            lines: 0,
            depends_on: vec![],
            pathspecs: vec!["src/**".into(), "$(touch x)'s.rs".into()],
        };
        assert_eq!(PrSizeReport::gt_command(&part), r#"gt split --by-file 'src/**' --by-file '$(touch x)'\''s.rs'"#);
    }
}
