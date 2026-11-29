//! Tests for the CLI's playbook projection.
//!
//! Declared from `commands.rs` as `#[cfg(test)] mod tests;` so the projection
//! and its assertions stay together without growing the command file.

use super::summarize_playbook;
use do_memory_core::memory::playbook::{PlaybookStep, PlaybookStepSource, RecommendedPlaybook};
use uuid::Uuid;

fn playbook_with(step_sources: Vec<PlaybookStepSource>) -> RecommendedPlaybook {
    let mut playbook = RecommendedPlaybook::new(Uuid::nil(), 0.8);
    playbook.ordered_steps = vec![
        PlaybookStep::new(1, "Use read_file tool".to_string()),
        PlaybookStep::new(2, "Evaluate: test_coverage < 80%".to_string()),
    ];
    playbook.step_sources = step_sources;
    playbook
}

fn source(order: usize, pattern_id: Uuid) -> PlaybookStepSource {
    PlaybookStepSource {
        order,
        pattern_id,
        episode_ids: Vec::new(),
    }
}

#[test]
fn each_step_carries_the_pattern_that_produced_it() {
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();

    let summary = summarize_playbook(&playbook_with(vec![source(1, first), source(2, second)]));

    assert_eq!(summary.step_count, 2);
    assert_eq!(
        summary.steps[0]
            .source
            .as_ref()
            .map(|source| source.pattern_id),
        Some(first)
    );
    assert_eq!(
        summary.steps[1]
            .source
            .as_ref()
            .map(|source| source.pattern_id),
        Some(second)
    );
}

#[test]
fn a_playbook_without_sources_keeps_the_older_shape() {
    let summary = summarize_playbook(&playbook_with(Vec::new()));

    assert_eq!(summary.step_count, 2);
    assert!(summary.steps.iter().all(|step| step.source.is_none()));
    // The key is omitted rather than written as null, so a client that predates
    // step sources sees the same payload it always did.
    let json = serde_json::to_value(&summary).expect("the summary should serialise");
    assert!(json["steps"][0].get("source").is_none());
}

#[test]
fn only_the_matching_order_is_attributed() {
    let pattern = Uuid::new_v4();
    let mut cited = source(2, pattern);
    cited.episode_ids = vec![Uuid::new_v4()];

    let summary = summarize_playbook(&playbook_with(vec![cited]));

    assert!(summary.steps[0].source.is_none(), "order 1 has no citation");
    let attributed = summary.steps[1]
        .source
        .as_ref()
        .expect("order 2 should be attributed");
    assert_eq!(attributed.pattern_id, pattern);
    assert_eq!(attributed.episode_ids.len(), 1);
}
