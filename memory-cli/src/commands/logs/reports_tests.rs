//! Tests for the log report builders (issues #1440, #1442).

use super::{build_analysis, build_search, build_stats};
use crate::commands::logs::LogRecord;
use crate::commands::logs::Selection;
use chrono::{DateTime, TimeZone, Utc};
use do_memory_core::ExecutionResult;
use do_memory_test_utils::create_test_episode;
use uuid::Uuid;

fn at(hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 22, hour, minute, 0)
        .single()
        .expect("fixed instant")
}

/// An episode whose start time is fixed so hour buckets are predictable.
fn episode_at(start: DateTime<Utc>) -> do_memory_core::Episode {
    let mut episode = create_test_episode("log fixture");
    episode.start_time = start;
    episode
}

fn record(
    episode_id: Uuid,
    timestamp: DateTime<Utc>,
    tool: &str,
    result: Option<ExecutionResult>,
    latency_ms: u64,
) -> LogRecord {
    LogRecord {
        episode_id,
        episode_start: timestamp,
        step_number: 1,
        timestamp,
        tool: tool.to_string(),
        action: format!("call {tool}"),
        result,
        latency_ms,
    }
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

fn timeout() -> Option<ExecutionResult> {
    Some(ExecutionResult::Timeout)
}

/// Two episodes across two hours: two identical errors, one timeout and one
/// step that never recorded a result.
fn fixture() -> Selection {
    let first = episode_at(at(10, 0));
    let second = episode_at(at(11, 5));
    let records = vec![
        record(first.episode_id, at(10, 1), "http", success(), 10),
        record(
            first.episode_id,
            at(10, 2),
            "http",
            failure("connection refused"),
            20,
        ),
        record(first.episode_id, at(10, 3), "db", timeout(), 30),
        record(first.episode_id, at(10, 4), "db", None, 40),
        record(
            second.episode_id,
            at(11, 6),
            "http",
            failure("connection refused"),
            50,
        ),
    ];
    Selection {
        episodes: vec![first, second],
        records,
    }
}

#[test]
fn analysis_reports_tools_errors_and_hourly_trends() {
    let analysis = build_analysis("24h", &fixture());

    assert_eq!(analysis.time_range, "24h");
    assert_eq!(analysis.total_episodes, 2);
    assert_eq!(analysis.total_steps, 5);
    assert!((analysis.average_steps_per_episode - 2.5).abs() < 1e-9);

    assert_eq!(analysis.top_tools.len(), 2);
    assert_eq!(analysis.top_tools[0].tool, "http");
    assert_eq!(analysis.top_tools[0].usage_count, 3);
    assert!((analysis.top_tools[0].success_rate - 1.0 / 3.0).abs() < 1e-6);
    assert!((analysis.top_tools[0].average_latency_ms - 80.0 / 3.0).abs() < 1e-9);
    assert_eq!(analysis.top_tools[1].tool, "db");
    assert_eq!(analysis.top_tools[1].usage_count, 2);
    assert!((analysis.top_tools[1].success_rate - 0.0).abs() < 1e-9);
    assert!((analysis.top_tools[1].average_latency_ms - 35.0).abs() < 1e-9);

    assert_eq!(analysis.error_patterns.len(), 2);
    assert_eq!(analysis.error_patterns[0].error_type, "connection refused");
    assert_eq!(analysis.error_patterns[0].occurrences, 2);
    assert_eq!(analysis.error_patterns[0].affected_episodes, 2);
    assert_eq!(
        analysis.error_patterns[0].common_messages,
        vec!["connection refused".to_string()]
    );
    assert_eq!(analysis.error_patterns[1].error_type, "timeout");
    assert_eq!(analysis.error_patterns[1].occurrences, 1);
    assert_eq!(analysis.error_patterns[1].affected_episodes, 1);

    assert_eq!(analysis.performance_trends.len(), 2);
    assert_eq!(
        analysis.performance_trends[0].time_bucket,
        "2026-12-22T10:00Z"
    );
    assert_eq!(analysis.performance_trends[0].episode_count, 1);
    assert_eq!(
        analysis.performance_trends[1].time_bucket,
        "2026-12-22T11:00Z"
    );
    assert_eq!(analysis.performance_trends[1].episode_count, 1);

    assert!((analysis.success_rate - 0.25).abs() < 1e-6);
}

#[test]
fn unrecorded_results_are_never_errors() {
    let analysis = build_analysis("24h", &fixture());
    let stats = build_stats("24h", &fixture());

    assert_eq!(
        stats.error_count, 3,
        "two errors and one timeout; the unrecorded step is not a failure"
    );
    assert_eq!(
        analysis
            .error_patterns
            .iter()
            .map(|pattern| pattern.occurrences)
            .sum::<usize>(),
        3,
        "the unrecorded step appears in no error class"
    );
}

#[test]
fn stats_average_latency_is_the_mean_of_observed_steps() {
    let selection = Selection {
        episodes: vec![episode_at(at(10, 0))],
        records: vec![
            record(Uuid::nil(), at(10, 1), "http", success(), 10),
            record(Uuid::nil(), at(10, 2), "http", success(), 30),
        ],
    };

    let stats = build_stats("1h", &selection);

    assert_eq!(stats.total_episodes, 1);
    assert_eq!(stats.total_steps, 2);
    assert_eq!(stats.unique_tools, 1);
    assert!((stats.average_latency_ms - 20.0).abs() < 1e-9);
    assert_eq!(stats.error_count, 0);
    assert_eq!(
        stats.episodes_by_hour.get("2026-12-22T10:00Z").copied(),
        Some(1)
    );
}

#[test]
fn empty_selection_reports_zeroes_and_no_fabricated_rows() {
    let selection = Selection::default();

    let analysis = build_analysis("7d", &selection);
    assert_eq!(analysis.total_episodes, 0);
    assert_eq!(analysis.total_steps, 0);
    assert_eq!(analysis.average_steps_per_episode, 0.0);
    assert_eq!(analysis.success_rate, 0.0);
    assert!(analysis.top_tools.is_empty());
    assert!(analysis.error_patterns.is_empty());
    assert!(analysis.performance_trends.is_empty());

    let stats = build_stats("7d", &selection);
    assert_eq!(stats.total_steps, 0);
    assert_eq!(stats.unique_tools, 0);
    assert_eq!(stats.average_latency_ms, 0.0);
    assert_eq!(stats.error_count, 0);
    assert!(stats.episodes_by_hour.is_empty());

    let search = build_search("7d", "authentication", &selection, 50);
    assert_eq!(search.total_matches, 0);
    assert!(search.results.is_empty());
}

#[test]
fn search_counts_matches_before_the_limit() {
    let newer_id = Uuid::parse_str("00000000-0000-0000-0000-00000000000b").expect("uuid");
    let older_id = Uuid::parse_str("00000000-0000-0000-0000-00000000000a").expect("uuid");
    let selection = Selection {
        episodes: vec![episode_at(at(10, 0))],
        records: vec![
            record(older_id, at(10, 10), "auth", success(), 1),
            record(newer_id, at(10, 20), "auth", success(), 2),
            record(Uuid::nil(), at(10, 30), "db", success(), 3),
        ],
    };

    let search = build_search("24h", "authentication", &selection, 1);
    assert_eq!(search.total_matches, 0, "no entry mentions authentication");

    let mut selection = selection;
    selection.records[0].action = "authentication check".to_string();
    selection.records[1].action = "authentication retry".to_string();
    let search = build_search("24h", "authentication", &selection, 1);

    assert_eq!(search.total_matches, 2);
    assert_eq!(search.results.len(), 1);
    assert_eq!(search.results[0].episode_id, newer_id.to_string());
    assert_eq!(search.time_range, "24h");
}

#[test]
fn search_matches_tool_action_and_observation_case_insensitively() {
    let selection = Selection {
        episodes: vec![episode_at(at(10, 0))],
        records: vec![
            record(Uuid::nil(), at(10, 1), "TimeoutTool", success(), 1),
            record(Uuid::nil(), at(10, 2), "db", failure("Connection RESET"), 2),
            record(Uuid::nil(), at(10, 3), "db", success(), 3),
        ],
    };

    assert_eq!(
        build_search("24h", "timeouttool", &selection, 10).total_matches,
        1
    );
    assert_eq!(
        build_search("24h", "connection", &selection, 10).total_matches,
        1
    );
    assert_eq!(build_search("24h", "db", &selection, 10).total_matches, 2);
    assert_eq!(
        build_search("24h", "db connection", &selection, 10).total_matches,
        1,
        "every term must match the same record"
    );
}

#[test]
fn search_entries_expose_the_documented_fields() {
    let selection = Selection {
        episodes: vec![episode_at(at(10, 0))],
        records: vec![record(Uuid::nil(), at(10, 1), "db", timeout(), 7)],
    };

    let search = build_search("1h", "timeout", &selection, 10);
    let entry = &search.results[0];

    assert_eq!(entry.level, "error");
    assert_eq!(entry.success, Some(false));
    assert_eq!(entry.latency_ms, Some(7));
    assert_eq!(entry.tool.as_deref(), Some("db"));
    assert_eq!(entry.action.as_deref(), Some("call db"));
    assert_eq!(entry.observation.as_deref(), Some("timeout"));
    assert_eq!(entry.timestamp, at(10, 1).to_rfc3339());
}
