//!
//! Tests for the shared step-evidence classification
//!

use crate::reflection::step_evidence::tool_failure_evidence;
use crate::reflection::step_evidence::{StepEvidence, classify};
use crate::types::{ExecutionResult, TaskOutcome, TaskType};

use super::{create_test_episode, failed_step, successful_step, timeout_step, unrecorded_step};

fn episode_with(steps: Vec<crate::ExecutionStep>) -> crate::episode::Episode {
    create_test_episode(
        "evidence",
        TaskType::Testing,
        steps,
        Some(TaskOutcome::Failure {
            reason: "task failed".to_string(),
            error_details: None,
        }),
    )
}

#[test]
fn test_classify_treats_missing_result_as_unknown() {
    assert_eq!(classify(None), StepEvidence::Unknown);
    assert_eq!(
        classify(Some(&ExecutionResult::Error {
            message: "boom".to_string()
        })),
        StepEvidence::Failure
    );
    assert_eq!(
        classify(Some(&ExecutionResult::Timeout)),
        StepEvidence::Failure
    );
    assert_eq!(
        classify(Some(&ExecutionResult::Success {
            output: "ok".to_string()
        })),
        StepEvidence::Success
    );
}

#[test]
fn test_alternating_failures_have_no_streak() {
    let episode = episode_with(vec![
        failed_step(1, "tool", "a1", "Error"),
        successful_step(2, "tool", "a2"),
        failed_step(3, "tool", "a3", "Error"),
        successful_step(4, "tool", "a4"),
        failed_step(5, "tool", "a5", "Error"),
    ]);

    let evidence = tool_failure_evidence(&episode);
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].total, 3);
    assert_eq!(evidence[0].longest_streak, 1);
    // The first longest run is kept, so repeated single failures stay stable.
    assert_eq!(evidence[0].longest_streak_steps, Some((1, 1)));
    assert_eq!(evidence[0].steps, vec![1, 3, 5]);
}

#[test]
fn test_error_timeout_error_is_one_streak_of_three() {
    let episode = episode_with(vec![
        failed_step(1, "tool", "a1", "Error"),
        timeout_step(2, "tool", "a2"),
        failed_step(3, "tool", "a3", "Error"),
    ]);

    let evidence = tool_failure_evidence(&episode);
    assert_eq!(evidence[0].total, 3);
    assert_eq!(evidence[0].longest_streak, 3);
    assert_eq!(evidence[0].longest_streak_steps, Some((1, 3)));
}

#[test]
fn test_success_or_missing_result_breaks_a_streak() {
    let with_success = episode_with(vec![
        failed_step(1, "tool", "a1", "Error"),
        successful_step(2, "tool", "a2"),
        failed_step(3, "tool", "a3", "Error"),
        failed_step(4, "tool", "a4", "Error"),
    ]);
    assert_eq!(tool_failure_evidence(&with_success)[0].longest_streak, 2);

    let with_missing = episode_with(vec![
        failed_step(1, "tool", "a1", "Error"),
        unrecorded_step(2, "tool", "a2"),
        failed_step(3, "tool", "a3", "Error"),
        failed_step(4, "tool", "a4", "Error"),
    ]);
    assert_eq!(tool_failure_evidence(&with_missing)[0].longest_streak, 2);
}

#[test]
fn test_tool_change_breaks_a_streak() {
    let episode = episode_with(vec![
        failed_step(1, "tool_a", "a1", "Error"),
        failed_step(2, "tool_b", "b1", "Error"),
        failed_step(3, "tool_a", "a2", "Error"),
    ]);

    let evidence = tool_failure_evidence(&episode);
    let tool_a = evidence
        .iter()
        .find(|item| item.tool == "tool_a")
        .expect("tool_a evidence");
    assert_eq!(tool_a.total, 2);
    assert_eq!(tool_a.longest_streak, 1);
}

#[test]
fn test_missing_results_produce_no_failure_evidence() {
    let episode = episode_with(vec![
        unrecorded_step(1, "tool", "a1"),
        unrecorded_step(2, "tool", "a2"),
        unrecorded_step(3, "tool", "a3"),
    ]);

    assert_eq!(tool_failure_evidence(&episode).len(), 0);
}

#[test]
fn test_reported_step_positions_are_bounded() {
    let steps: Vec<_> = (1..=7)
        .map(|i| failed_step(i, "tool", &format!("a{i}"), "Error"))
        .collect();
    let episode = episode_with(steps);

    let evidence = tool_failure_evidence(&episode);
    assert_eq!(evidence[0].total, 7);
    assert_eq!(evidence[0].steps, vec![1, 2, 3, 4, 5]);
    assert_eq!(evidence[0].steps_elided, 2);
    let rendered = evidence[0].step_positions();
    assert!(rendered.contains('…'), "rendered = {rendered}");
    assert!(rendered.contains("7 total"), "rendered = {rendered}");
}

#[test]
fn test_equal_totals_sort_by_tool_name() {
    let episode = episode_with(vec![
        failed_step(1, "b_tool", "b1", "Error"),
        failed_step(2, "a_tool", "a1", "Error"),
        failed_step(3, "b_tool", "b2", "Error"),
        failed_step(4, "a_tool", "a2", "Error"),
    ]);

    let evidence = tool_failure_evidence(&episode);
    let order: Vec<_> = evidence.iter().map(|item| item.tool.as_str()).collect();
    assert_eq!(order, vec!["a_tool", "b_tool"]);
}
