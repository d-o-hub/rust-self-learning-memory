//! Standing recall rule for every tool that answers about earlier work.
//!
//! A compaction summary keeps the current task state and loses exact details
//! (paths, numbers, commands, error lines), so an agent that answers from its
//! own context reports less than this store holds. A tool description is the
//! only guidance surface an MCP server controls, so every recall tool carries
//! the rule and tells the model to search before answering and before claiming
//! that something cannot be found.

/// Rule appended to the description of every tool that reads past work.
///
/// Measured against post-compaction agents, an imperative of this shape is what
/// separates a store that is searched from one that is ignored: without it,
/// agents skipped the search on most gist questions and lost the details the
/// record still held.
pub const STANDING_RECALL_RULE: &str = "Standing rule: earlier work is not all in your \
context, and a compaction summary leaves details out. Before answering anything about earlier \
work, search this memory. Do not report that something cannot be found until you have searched.";

/// Append [`STANDING_RECALL_RULE`] to a tool description.
///
/// Prefixing is deliberately avoided: the leading verb stays first so a client
/// that truncates a description still shows what the tool does.
#[must_use]
pub fn with_recall_rule(description: &str) -> String {
    format!("{description} {STANDING_RECALL_RULE}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_is_imperative_and_names_the_contract() {
        assert!(STANDING_RECALL_RULE.contains("Before answering anything about earlier work"));
        assert!(STANDING_RECALL_RULE.contains("until you have searched"));
    }

    #[test]
    fn rule_is_appended_once_after_the_description() {
        let description = with_recall_rule("Get complete details of an episode");
        assert!(description.starts_with("Get complete details of an episode "));
        assert!(description.ends_with(STANDING_RECALL_RULE));
        assert_eq!(description.matches(STANDING_RECALL_RULE).count(), 1);
    }
}
