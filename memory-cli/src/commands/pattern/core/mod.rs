//! Pattern command submodules

pub mod analyze;
#[cfg(feature = "turso")]
pub mod batch;
#[cfg(feature = "turso")]
mod batch_bench;
#[cfg(feature = "turso")]
mod batch_get_report;
#[cfg(feature = "turso")]
mod batch_ids;
#[cfg(feature = "turso")]
mod batch_plan;
pub mod decay;
pub mod effectiveness;
pub mod empty_diagnostics;
pub mod extract;
#[cfg(test)]
mod extract_tests;
#[cfg(test)]
mod inspection_tests;
pub mod inventory;
pub mod list;
pub mod output;
pub mod search;
pub mod types;
pub mod view;

pub use analyze::analyze_pattern;
#[cfg(feature = "turso")]
pub use batch::execute_pattern_batch_command;
pub use decay::decay_patterns;
pub use effectiveness::pattern_effectiveness;
pub use empty_diagnostics::{print_empty_pattern_diagnostics, write_empty_pattern_diagnostics};
pub use extract::extract_patterns;
pub use list::list_patterns;
pub use search::{recommend_patterns, search_patterns};
pub use types::*;
pub use view::view_pattern;
