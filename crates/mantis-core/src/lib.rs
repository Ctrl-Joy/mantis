//! MANTIS shared domain types and cross-crate contracts.
//!
//! Every crate depends on this one; it must stay free of I/O, HTTP, database
//! and provider-specific code. Changes here are interface changes: keep them
//! additive and update `docs/architecture.md` when you make one.

pub mod agent;
pub mod code;
pub mod config;
pub mod context;
pub mod diff;
pub mod error;
pub mod ids;
pub mod review;
pub mod testing;

pub use agent::*;
pub use code::*;
pub use config::*;
pub use context::*;
pub use diff::*;
pub use error::*;
pub use ids::*;
pub use review::*;
pub use testing::*;
