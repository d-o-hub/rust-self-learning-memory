//! Tests for batch id and rate validation (issue #1435).

use super::{apply_rate, parse_ids, validate_rate};
use do_memory_core::types::OutcomeStats;
use do_memory_core::{Pattern, PatternEffectiveness, TaskContext, episode::PatternId};
use uuid::Uuid;

fn decision_point(total: usize) -> Pattern {
    Pattern::DecisionPoint {
        id: PatternId::new_v4(),
        condition: "condition".to_string(),
        action: "action".to_string(),
        outcome_stats: OutcomeStats {
            success_count: 0,
            failure_count: total,
            total_count: total,
            avg_duration_secs: 0.0,
        },
        context: TaskContext::default(),
        effectiveness: PatternEffectiveness::default(),
    }
}

fn pattern_ids(list: &[&str]) -> Vec<PatternId> {
    list.iter()
        .map(|id| id.parse().expect("fixture uuid"))
        .collect()
}

#[test]
fn valid_lists_keep_their_order_and_collapse_duplicates() {
    let first = Uuid::nil().to_string();
    let second = Uuid::from_u128(1).to_string();
    let raw = format!(" {first} , {second} ,{first} ");

    let ids = parse_ids(&raw).expect("valid list");

    assert_eq!(ids, pattern_ids(&[&first, &second]));
}

#[test]
fn a_fully_invalid_list_is_an_error_naming_the_tokens() {
    let error = parse_ids("not-a-uuid").expect_err("invalid list");
    assert!(error.to_string().contains("not-a-uuid"), "{error}");
}

#[test]
fn a_mixed_list_names_only_the_offending_entries() {
    let valid = Uuid::from_u128(7).to_string();
    let error = parse_ids(&format!("{valid},oops")).expect_err("mixed list");

    assert!(error.to_string().contains("'oops'"), "{error}");
    assert!(!error.to_string().contains(&valid), "{error}");
}

#[test]
fn an_empty_list_is_refused() {
    assert!(parse_ids("").is_err());
    assert!(parse_ids("   ").is_err());
    assert!(parse_ids(",").is_err());
}

#[test]
fn rates_outside_the_unit_interval_are_refused() {
    for rate in [0.0_f32, 0.25, 1.0] {
        validate_rate(rate).expect("in range");
    }
    for rate in [2.0_f32, -0.1, f32::NAN, f32::INFINITY] {
        assert!(validate_rate(rate).is_err(), "{rate} must be refused");
    }
}

#[test]
fn the_applied_rate_keeps_the_counts_consistent() {
    for (rate, expected_successes) in [(0.0_f32, 0usize), (0.5, 5), (1.0, 10)] {
        let mut pattern = decision_point(10);
        assert!(apply_rate(&mut pattern, rate));

        let Pattern::DecisionPoint { outcome_stats, .. } = &pattern else {
            panic!("decision point expected");
        };
        assert_eq!(outcome_stats.success_count, expected_successes, "{rate}");
        assert_eq!(
            outcome_stats.success_count + outcome_stats.failure_count,
            outcome_stats.total_count
        );
    }
}

#[test]
fn an_unsupported_variant_reports_that_it_was_not_updated() {
    let mut pattern = Pattern::ToolSequence {
        id: PatternId::new_v4(),
        tools: vec!["a".to_string()],
        context: TaskContext::default(),
        success_rate: 0.5,
        avg_latency: chrono::Duration::milliseconds(1),
        occurrence_count: 1,
        effectiveness: PatternEffectiveness::default(),
    };

    assert!(!apply_rate(&mut pattern, 0.5));
}
