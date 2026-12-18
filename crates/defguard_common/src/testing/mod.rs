//! Test-only helpers shared across the workspace.
//!
//! Other crates enable it with the `test-support` feature.

pub mod fixtures;
// Needs tokio features from `test-support`.
#[cfg(feature = "test-support")]
pub mod smtp;
