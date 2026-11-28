use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffLineKind {
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    /// Line number in the base (old) file; None for added lines.
    pub old_line: Option<u32>,
    /// Line number in the head (new) file; None for removed lines.
    pub new_line: Option<u32>,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub header: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    pub path: String,
    pub old_path: Option<String>,
    pub change: FileChangeKind,
    pub is_binary: bool,
    pub additions: u32,
    pub deletions: u32,
    pub hunks: Vec<Hunk>,
}

impl FileDiff {
    /// Head-side line numbers that were added or modified.
    pub fn added_lines(&self) -> Vec<u32> {
        self.hunks
            .iter()
            .flat_map(|h| h.lines.iter())
            .filter(|l| l.kind == DiffLineKind::Added)
            .filter_map(|l| l.new_line)
            .collect()
    }
    /// True if the head-side `line` is visible in the diff (added or context),
    /// i.e. a review comment can be anchored to it.
    pub fn is_commentable(&self, line: u32) -> bool {
        self.hunks
            .iter()
            .flat_map(|h| h.lines.iter())
            .any(|l| l.new_line == Some(line) && l.kind != DiffLineKind::Removed)
    }
}

/// A full change set between two commits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeSet {
    pub base_sha: String,
    pub head_sha: String,
    pub files: Vec<FileDiff>,
}
