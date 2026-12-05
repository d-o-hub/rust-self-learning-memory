//! Descriptions shared by every registry that advertises the same tool.
//!
//! `create_default_tools()` and the registry builders both publish
//! `query_memory` and `search_patterns`. Each description lives here once, so
//! the copies cannot drift and the standing recall rule is applied in one
//! place rather than at every call site.

use crate::server::recall_rule::with_recall_rule;

/// The description carried by `query_memory` in every registry.
#[must_use]
pub fn query_memory_description() -> String {
    with_recall_rule("Query episodic memory for relevant past experiences and learned patterns")
}

/// The description carried by `search_patterns` in every registry.
#[must_use]
pub fn search_patterns_description() -> String {
    with_recall_rule(
        "Search for patterns semantically similar to a query using multi-signal ranking",
    )
}
