//! MANTIS shared domain types and cross-crate contracts.
//!
//! Every crate depends on this one; it must stay free of I/O, HTTP, database
//! and provider-specific code. Changes here are interface changes: keep them
//! additive and update `docs/architecture.md` when you make one.

pub mod agent;
pub mod autofix;
pub mod code;
pub mod config;
pub mod context;
pub mod diff;
pub mod error;
pub mod feedback;
pub mod fix;
pub mod ids;
pub mod pr_size;
pub mod review;
pub mod testing;

pub use agent::*;
pub use code::*;
pub use config::*;
pub use context::*;
pub use diff::*;
pub use error::*;
pub use feedback::{FeedbackExample, FeedbackTuning};
pub use fix::FixContext;
pub use ids::*;
pub use pr_size::{PrSizeReport, SizeBucket, SplitPart};
pub use review::*;
pub use testing::*;
