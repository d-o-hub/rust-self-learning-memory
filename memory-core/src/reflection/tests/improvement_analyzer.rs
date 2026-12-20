//!
//! Tests for the improvement analyzer module
//!

#![allow(unused_imports)]

use crate::ExecutionStep;
use crate::reflection::improvement_analyzer;
use crate::types::{ExecutionResult, TaskOutcome, TaskType};

use super::create_test_episode;
use super::successful_step;

fn failed_step(step_number: usize, tool: &str, action: &str, error_msg: &str) -> ExecutionStep {
    let mut step = ExecutionStep::new(step_number, tool.to_string(), action.to_string());
    step.result = Some(ExecutionResult::Error {
        message: error_msg.to_string(),
    });
    step.latency_ms = 200;
    step.tokens_used = Some(25);
    step
}

fn successful_step_with_latency(
    step_number: usize,
    tool: &str,
    action: &str,
    latency_ms: u64,
) -> ExecutionStep {
    let mut step = successful_step(step_number, tool, action);
    step.latency_ms = latency_ms;
    step
}

#[test]
fn test_identify_improvements_failed_episode() {
    let steps = vec![
        successful_step(1, "tool1", "action1"),
        failed_step(2, "tool2", "action2", "Error occurred"),
    ];

    let outcome = TaskOutcome::Failure {
        reason: "Task failed".to_string(),
        error_details: None,
    };

    let episode = create_test_episode("Failed task", TaskType::Testing, steps, Some(outcome));
    let improvements = improvement_analyzer::identify_improvements(&episode, 5);

    assert_ne!(improvements.len(), 0);
    assert!(improvements.iter().any(|i| i.contains("failed")));
}

#[test]
fn test_identify_improvements_partial_success() {
    let steps = vec![
        successful_step(1, "tool1", "action1"),
        failed_step(2, "tool2", "action2", "Error"),
    ];

    let outcome = TaskOutcome::PartialSuccess {
        verdict: "Partial".to_string(),
        completed: vec!["step1".to_string()],
        failed: vec!["step2".to_string()],
    };

    let episode = create_test_episode("Partial", TaskType::Testing, steps, Some(outcome));
    let improvements = improvement_analyzer::identify_improvements(&episode, 5);

    assert!(improvements.iter().any(|i| i.contains("failed")));
}

#[test]
fn test_identify_improvements_long_duration() {
    let steps = vec![successful_step(1, "tool", "action")];
    let outcome = TaskOutcome::Success {
        verdict: "Slow".to_string(),
        artifacts: vec![],
    };

    let mut episode = create_test_episode("Slow task", TaskType::Testing, steps, None);
    // Simulate long duration by setting end_time far in the future
    episode.end_time = Some(episode.start_time + chrono::Duration::seconds(400));
    episode.outcome = Some(outcome);

    let improvements = improvement_analyzer::identify_improvements(&episode, 5);

    assert!(improvements.iter().any(|i| i.contains("execution time")));
}

#[test]
fn test_identify_improvements_many_steps() {
    let steps: Vec<_> = (1..60)
        .map(|i| successful_step(i, "tool", &format!("action{i}")))
        .collect();

    let outcome = TaskOutcome::Success {
        verdict: "Many steps".to_string(),
        artifacts: vec![],
    };

    let episode = create_test_episode("Many steps", TaskType::Testing, steps, Some(outcome));
    let improvements = improvement_analyzer::identify_improvements(&episode, 5);

    assert!(improvements.iter().any(|i| i.contains("execution steps")));
}

#[test]
fn test_identify_improvements_repeated_errors() {
    let steps = vec![
        failed_step(1, "tool", "action1", "Same error"),
        failed_step(2, "tool", "action2", "Same error"),
        failed_step(3, "tool", "action3", "Same error"),
    ];

    let outcome = TaskOutcome::Failure {
        reason: "Repeated errors".to_string(),
        error_details: None,
    };

    let episode = create_test_episode("Repeated errors", TaskType::Testing, steps, Some(outcome));
    let improvements = improvement_analyzer::identify_improvements(&episode, 5);

    assert!(improvements.iter().any(|i| i.contains("Repeated error")));
}

#[test]
fn test_analyze_improvement_opportunities_bottlenecks() {
    let steps = vec![
        successful_step_with_latency(1, "fast_tool", "fast_action", 1),
        successful_step_with_latency(2, "fast_tool", "fast_action2", 1),
        successful_step_with_latency(3, "fast_tool", "fast_action3", 1),
        successful_step_with_latency(4, "slow_tool", "slow_action", 5000), // Very slow
    ];

    let outcome = TaskOutcome::Success {
        verdict: "Success".to_string(),
        artifacts: vec![],
    };

    let episode = create_test_episode("Bottleneck", TaskType::Testing, steps, Some(outcome));
    let opportunities = improvement_analyzer::analyze_improvement_opportunities(&episode);

    assert!(opportunities.iter().any(|o| o.contains("bottleneck")));
}

#[test]
fn test_analyze_improvement_opportunities_redundancy() {
    let steps: Vec<_> = (1..8)
        .map(|i| successful_step(i, "same_tool", "action"))
        .collect();

    let outcome = TaskOutcome::Success {
        verdict: "Redundant".to_string(),
        artifacts: vec![],
    };

    let episode = create_test_episode("Redundant", TaskType::Testing, steps, Some(outcome));
    let opportunities = improvement_analyzer::analyze_improvement_opportunities(&episode);

    assert!(opportunities.iter().any(|o| o.contains("repetition")));
}

#[test]
fn test_analyze_improvement_opportunities_error_patterns() {
    let steps = vec![
        failed_step(1, "tool1", "action1", "Error"),
        failed_step(2, "tool1", "action2", "Error"),
        failed_step(3, "tool1", "action3", "Error"),
    ];

    let outcome = TaskOutcome::Failure {
        reason: "Systematic failure".to_string(),
        error_details: None,
    };

    let episode = create_test_episode("Error pattern", TaskType::Testing, steps, Some(outcome));
    let opportunities = improvement_analyzer::analyze_improvement_opportunities(&episode);

    assert!(opportunities.iter().any(|o| o.contains("Systematic issue")));
}

#[test]
fn test_analyze_improvement_opportunities_parallelization() {
    let steps = vec![
        successful_step(1, "tool", "action1"),
        successful_step(2, "tool", "action2"),
        successful_step(3, "tool", "action3"),
        successful_step(4, "tool", "action4"),
    ];

    let outcome = TaskOutcome::Success {
        verdict: "Sequential".to_string(),
        artifacts: vec![],
    };

    let episode = create_test_episode("Sequential", TaskType::Testing, steps, Some(outcome));
    let opportunities = improvement_analyzer::analyze_improvement_opportunities(&episode);

    assert!(opportunities.iter().any(|o| o.contains("parallelization")));
}

#[test]
fn test_analyze_improvement_opportunities_resource_usage() {
    let mut high_token_step = successful_step(1, "tool", "action");
    high_token_step.tokens_used = Some(15000); // High token usage

    let steps = vec![high_token_step];

    let outcome = TaskOutcome::Success {
        verdict: "High tokens".to_string(),
        artifacts: vec![],
    };

    let episode = create_test_episode("High tokens", TaskType::Testing, steps, Some(outcome));
    let opportunities = improvement_analyzer::analyze_improvement_opportunities(&episode);

    assert!(opportunities.iter().any(|o| o.contains("token usage")));
}

// ---------------------------------------------------------------------------
// Evidence-based failure reporting (issue #1411)
// ---------------------------------------------------------------------------

fn timeout_step(step_number: usize, tool: &str, action: &str) -> ExecutionStep {
    let mut step = ExecutionStep::new(step_number, tool.to_string(), action.to_string());
    step.result = Some(ExecutionResult::Timeout);
    step.latency_ms = 5_000;
    step
}

fn unrecorded_step(step_number: usize, tool: &str, action: &str) -> ExecutionStep {
    let mut step = ExecutionStep::new(step_number, tool.to_string(), action.to_string());
    step.result = None;
    step
}

#[test]
fn test_alternating_failures_report_totals_without_a_streak() {
    let steps = vec![
        failed_step(1, "tool", "action1", "Error"),
        successful_step(2, "tool", "action2"),
        failed_step(3, "tool", "action3", "Error"),
        successful_step(4, "tool", "action4"),
        failed_step(5, "tool", "action5", "Error"),
    ];
    let episode = create_test_episode(
        "Alternating",
        TaskType::Testing,
        steps,
        Some(TaskOutcome::Success {
            verdict: "Recovered".to_string(),
            artifacts: vec![],
        }),
    );

    let improvements = improvement_analyzer::identify_improvements(&episode, 5);
    assert!(
        improvements
            .iter()
            .any(|item| item.contains("Reduce failed execution steps (current: 3)")),
        "improvements = {improvements:?}"
    );

    let opportunities = improvement_analyzer::analyze_improvement_opportunities(&episode);
    let root_cause = opportunities
        .iter()
        .find(|item| item.contains("failed 3 times"))
        .expect("totals reported");
    assert!(!root_cause.contains("consecutive failures (steps"));
    assert!(root_cause.contains("intermittent"), "got {root_cause}");
}

#[test]
fn test_missing_results_produce_no_tool_failure_claim() {
    let steps = vec![
        unrecorded_step(1, "tool", "action1"),
        unrecorded_step(2, "tool", "action2"),
        unrecorded_step(3, "tool", "action3"),
    ];
    let episode = create_test_episode(
        "Unrecorded",
        TaskType::Testing,
        steps,
        Some(TaskOutcome::Success {
            verdict: "Verdict recorded, steps were not".to_string(),
            artifacts: vec![],
        }),
    );

    let improvements = improvement_analyzer::identify_improvements(&episode, 5);
    assert!(
        !improvements
            .iter()
            .any(|item| item.contains("Reduce failed execution steps")),
        "improvements = {improvements:?}"
    );
    assert!(
        !improvements
            .iter()
            .any(|item| item.contains("needs attention"))
    );

    let opportunities = improvement_analyzer::analyze_improvement_opportunities(&episode);
    assert!(
        !opportunities.iter().any(|item| item.contains("failure")),
        "opportunities = {opportunities:?}"
    );
}

#[test]
fn test_streak_reports_its_step_range() {
    let steps = vec![
        failed_step(1, "tool_a", "action1", "Error"),
        timeout_step(2, "tool_a", "action2"),
        failed_step(3, "tool_a", "action3", "Error"),
    ];
    let episode = create_test_episode(
        "Streak",
        TaskType::Testing,
        steps,
        Some(TaskOutcome::Failure {
            reason: "Streak".to_string(),
            error_details: None,
        }),
    );

    let opportunities = improvement_analyzer::analyze_improvement_opportunities(&episode);
    assert!(
        opportunities.iter().any(|item| item
            .contains("Systematic issue with 'tool_a' - 3 consecutive failures (steps 1-3)")),
        "opportunities = {opportunities:?}"
    );
}

#[test]
fn test_missing_result_breaks_the_streak_before_it_is_claimed() {
    let steps = vec![
        failed_step(1, "tool_a", "action1", "Error"),
        unrecorded_step(2, "tool_a", "action2"),
        failed_step(3, "tool_a", "action3", "Error"),
        failed_step(4, "tool_a", "action4", "Error"),
    ];
    let episode = create_test_episode(
        "Broken streak",
        TaskType::Testing,
        steps,
        Some(TaskOutcome::Failure {
            reason: "Broken".to_string(),
            error_details: None,
        }),
    );

    let opportunities = improvement_analyzer::analyze_improvement_opportunities(&episode);
    assert!(
        !opportunities
            .iter()
            .any(|item| item.contains("Systematic issue")),
        "opportunities = {opportunities:?}"
    );
    assert!(
        opportunities
            .iter()
            .any(|item| item.contains("failed 3 times")),
        "opportunities = {opportunities:?}"
    );
}

#[test]
fn test_tool_change_cannot_form_a_streak() {
    let steps = vec![
        failed_step(1, "tool_a", "action1", "Error"),
        failed_step(2, "tool_b", "action2", "Error"),
        failed_step(3, "tool_a", "action3", "Error"),
    ];
    let episode = create_test_episode(
        "Interleaved tools",
        TaskType::Testing,
        steps,
        Some(TaskOutcome::Failure {
            reason: "Interleaved".to_string(),
            error_details: None,
        }),
    );

    let opportunities = improvement_analyzer::analyze_improvement_opportunities(&episode);
    assert!(
        !opportunities
            .iter()
            .any(|item| item.contains("Systematic issue")),
        "opportunities = {opportunities:?}"
    );
}

#[test]
fn test_equal_tool_counts_pick_one_tool_deterministically() {
    let steps = vec![
        failed_step(1, "zeta_tool", "action1", "Error"),
        failed_step(2, "alpha_tool", "action2", "Error"),
        failed_step(3, "zeta_tool", "action3", "Error"),
        failed_step(4, "alpha_tool", "action4", "Error"),
    ];
    let episode = create_test_episode(
        "Tie",
        TaskType::Testing,
        steps,
        Some(TaskOutcome::Failure {
            reason: "Tie".to_string(),
            error_details: None,
        }),
    );

    let first = improvement_analyzer::identify_improvements(&episode, 5);
    let second = improvement_analyzer::identify_improvements(&episode, 5);
    assert_eq!(first, second);
    assert!(
        first
            .iter()
            .any(|item| item.contains("Tool 'alpha_tool' failed 2 times")),
        "improvements = {first:?}"
    );
}

#[test]
fn test_longer_streak_wins_over_a_shorter_one() {
    let steps = vec![
        failed_step(1, "tool_a", "a1", "Error"),
        failed_step(2, "tool_a", "a2", "Error"),
        failed_step(3, "tool_a", "a3", "Error"),
        failed_step(4, "tool_b", "b1", "Error"),
        failed_step(5, "tool_b", "b2", "Error"),
        failed_step(6, "tool_b", "b3", "Error"),
        failed_step(7, "tool_b", "b4", "Error"),
    ];
    let episode = create_test_episode(
        "Two streaks",
        TaskType::Testing,
        steps,
        Some(TaskOutcome::Failure {
            reason: "Two streaks".to_string(),
            error_details: None,
        }),
    );

    let opportunities = improvement_analyzer::analyze_improvement_opportunities(&episode);
    assert!(
        opportunities
            .iter()
            .any(|item| item
                == "Systematic issue with 'tool_b' - 4 consecutive failures (steps 4-7)"),
        "opportunities = {opportunities:?}"
    );
}

#[test]
fn test_equal_streaks_prefer_the_larger_total() {
    let steps = vec![
        failed_step(1, "tool_a", "a1", "Error"),
        failed_step(2, "tool_a", "a2", "Error"),
        failed_step(3, "tool_a", "a3", "Error"),
        successful_step(4, "tool_a", "a4"),
        failed_step(5, "tool_a", "a5", "Error"),
        failed_step(6, "tool_b", "b1", "Error"),
        failed_step(7, "tool_b", "b2", "Error"),
        failed_step(8, "tool_b", "b3", "Error"),
    ];
    let episode = create_test_episode(
        "Equal streaks",
        TaskType::Testing,
        steps,
        Some(TaskOutcome::Failure {
            reason: "Equal streaks".to_string(),
            error_details: None,
        }),
    );

    let opportunities = improvement_analyzer::analyze_improvement_opportunities(&episode);
    assert!(
        opportunities.iter().any(|item| item
            .contains("Systematic issue with 'tool_a' - 3 consecutive failures (steps 1-3)")),
        "opportunities = {opportunities:?}"
    );
}

#[test]
fn test_equal_streaks_and_totals_prefer_the_first_tool_name() {
    let steps = vec![
        failed_step(1, "zeta_tool", "z1", "Error"),
        failed_step(2, "zeta_tool", "z2", "Error"),
        failed_step(3, "zeta_tool", "z3", "Error"),
        failed_step(4, "alpha_tool", "a1", "Error"),
        failed_step(5, "alpha_tool", "a2", "Error"),
        failed_step(6, "alpha_tool", "a3", "Error"),
    ];
    let episode = create_test_episode(
        "Full tie",
        TaskType::Testing,
        steps,
        Some(TaskOutcome::Failure {
            reason: "Full tie".to_string(),
            error_details: None,
        }),
    );

    let first = improvement_analyzer::analyze_improvement_opportunities(&episode);
    let second = improvement_analyzer::analyze_improvement_opportunities(&episode);
    assert_eq!(first, second);
    assert!(
        first.iter().any(|item| item
            .contains("Systematic issue with 'alpha_tool' - 3 consecutive failures (steps 4-6)")),
        "opportunities = {first:?}"
    );
}
