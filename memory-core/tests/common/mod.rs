//! Shared test infrastructure for memory-core tests
//!
//! This module provides common utilities, fixtures, builders, and assertion helpers
//! to eliminate code duplication across test files.

// A test binary includes this module as a whole but uses one part of it, so the
// convenience re-exports below are routinely unused in any given binary.
#![allow(unused_imports)]

pub mod assertions;
pub mod fixtures;
pub mod helpers;
pub mod sync_support;

// Re-export commonly used items for convenience
pub use assertions::*;
pub use fixtures::*;
pub use helpers::*;
