//! MANTIS repository intelligence: parsing, incremental indexing, the code
//! graph, scoped retrieval (`RepoCodeContext: CodeContext`), the static
//! knowledge base and repository configuration.
//!
//! Pure logic: persistence is the caller's job (`mantis-db`), and every
//! CPU-bound entry point is synchronous so it can run in `spawn_blocking`.

pub mod code_graph;
pub mod indexer;
pub mod knowledge_base;
pub mod parser;
pub mod pr_size;
pub mod repo_config;
pub mod retrieval;
pub mod search_index;

pub use code_graph::{CodeGraph, GraphNode, GraphStats};
pub use indexer::{chunk_file, parse_files, plan, resolve_imports, Chunk, IndexLimits, IndexPlan, PreviousIndex};
pub use knowledge_base::{
    build_repo_knowledge, detect_test_commands, discover_instruction_files, generate_static, KnowledgeDocDraft, KnowledgeDocKind,
    TestCommandHint,
};
pub use parser::parse_file;
pub use repo_config::{glob_match, load_repo_config, merge_config, parse_config_rules, PathMatcher};
pub use retrieval::{fuse_rankings, InMemorySearch, RepoCodeContext, SearchBackend, SymbolChange, SymbolChangeKind};
pub use search_index::{IndexDoc, RepoSearchIndex};
