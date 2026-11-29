//! MANTIS git engine.
//!
//! Network operations (clone / fetch) shell out to the `git` CLI so we get the
//! battle-tested transport and credential handling; credentials are passed only
//! through `GIT_CONFIG_*` environment variables (never argv, never the remote
//! URL). Everything else (rev-parse, trees, blobs, diffs with rename detection,
//! merge-base, history, exports) goes through gitoxide (`gix`), a pure-Rust git
//! implementation, built without network features.

pub mod git_engine;

pub use git_engine::{BranchInfo, ChangedPath, CommitInfo, GitAuth, GitRepo, TreeEntry};
