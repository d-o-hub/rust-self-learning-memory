//! Tests for log selection and record projection (issues #1440, #1441).

use super::{episode_records, episode_selected, hour_bucket, message_signature};
use crate::commands::logs::RecordFilter;
use chrono::{TimeZone, Utc};
use do_memory_core::{Episode, ExecutionResult, ExecutionStep};
use do_memory_test_utils::create_test_episode;

fn at(day: u32, hour: u32) -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, day, hour, 0, 0)
        .single()
        .expect("fixed instant")
}

/// An episode with the steps `(tool, result, latency_ms)` at consecutive minutes.
fn episode(steps: &[(&str, Option<ExecutionResult>, u64)]) -> Episode {
    let mut episode = create_test_episode("selection fixture");
    episode.start_time = at(22, 10);
    for (index, (tool, result, latency)) in steps.iter().enumerate() {
        let mut step = ExecutionStep::new(index + 1, (*tool).to_string(), format!("call {tool}"));
        step.result = result.clone();
        step.latency_ms = *latency;
        episode.add_step(step);
    }
    episode
}

fn success() -> Option<ExecutionResult> {
    Some(ExecutionResult::Success {
        output: "ok".to_string(),
    })
}

fn failure(message: &str) -> Option<ExecutionResult> {
    Some(ExecutionResult::Error {
        message: message.to_string(),
    })
}

#[test]
fn all_keeps_episodes_without_steps_and_every_step() {
    let empty = episode(&[]);
    let populated = episode(&[("http", success(), 5)]);

    assert!(episode_selected(&empty, RecordFilter::All));
    assert!(episode_selected(&populated, RecordFilter::All));
    assert_eq!(episode_records(&empty, RecordFilter::All).len(), 0);
    assert_eq!(episode_records(&populated, RecordFilter::All).len(), 1);
}

#[test]
fn a_filter_selects_only_episodes_with_a_matching_step() {
    let clean = episode(&[("http", success(), 5)]);
    let failing = episode(&[("http", success(), 5), ("db", failure("boom"), 7)]);

    assert!(!episode_selected(&clean, RecordFilter::Errors));
    assert!(episode_selected(&failing, RecordFilter::Errors));
    assert_eq!(episode_records(&failing, RecordFilter::Errors).len(), 1);
    assert_eq!(episode_records(&failing, RecordFilter::Successes).len(), 1);
    assert!(!episode_selected(&failing, RecordFilter::Timeouts));
}

#[test]
fn records_carry_the_episode_and_step_identity() {
    let subject = episode(&[("http", success(), 12)]);
    let records = episode_records(&subject, RecordFilter::All);

    assert_eq!(records.len(), 1);
    assert_eq!(records[0].episode_id, subject.episode_id);
    assert_eq!(records[0].episode_start, subject.start_time);
    assert_eq!(records[0].step_number, 1);
    assert_eq!(records[0].tool, "http");
    assert_eq!(records[0].latency_ms, 12);
    assert_eq!(records[0].success(), Some(true));
    assert_eq!(records[0].level(), "info");
}

#[test]
fn unrecorded_steps_have_no_success_and_no_error_class() {
    let subject = episode(&[("http", None, 3)]);
    let record = &episode_records(&subject, RecordFilter::All)[0];

    assert_eq!(record.success(), None);
    assert_eq!(record.error_type(), None);
    assert_eq!(record.level(), "unknown");
    assert_eq!(record.observation(), None);
}

#[test]
fn repeated_failures_share_one_signature() {
    let dissimilar = message_signature("Connection refused to 10.0.0.1:5432");
    assert_eq!(
        dissimilar,
        message_signature("connection   refused to 10.0.0.9:5432")
    );
    assert_eq!(message_signature("Boom"), "boom");
    assert!(!message_signature("boom").contains('#'));
}

#[test]
fn error_records_expose_the_signature_and_message() {
    let subject = episode(&[("db", failure("Connection refused to 10.0.0.1:5432"), 4)]);
    let record = &episode_records(&subject, RecordFilter::All)[0];

    assert_eq!(record.level(), "error");
    assert_eq!(record.success(), Some(false));
    assert_eq!(
        record.error_type().as_deref(),
        Some("connection refused to #.#.#.#:#")
    );
    assert_eq!(
        record.error_message(),
        Some("Connection refused to 10.0.0.1:5432")
    );
}

#[test]
fn hour_buckets_are_stable_and_ordered() {
    assert_eq!(hour_bucket(at(22, 10)), "2026-12-22T10:00Z");
    assert_eq!(hour_bucket(at(22, 11)), "2026-12-22T11:00Z");
    assert!(hour_bucket(at(22, 9)) < hour_bucket(at(22, 10)));
}
