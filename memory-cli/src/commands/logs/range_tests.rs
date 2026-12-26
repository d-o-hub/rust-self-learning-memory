//! Tests for `--since` and `--filter` parsing (issue #1441).

use super::{RecordFilter, TimeRange};
use chrono::{Duration, TimeZone, Utc};
use do_memory_core::ExecutionResult;

fn now() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0)
        .single()
        .expect("fixed instant")
}

#[test]
fn windows_straddle_their_boundaries() {
    let now = now();
    for (spec, expected) in [
        ("1h", Duration::hours(1)),
        ("24h", Duration::hours(24)),
        ("7d", Duration::days(7)),
        ("90m", Duration::minutes(90)),
        ("30s", Duration::seconds(30)),
        ("2w", Duration::weeks(2)),
    ] {
        let range = TimeRange::parse(spec).expect("valid window");
        assert_eq!(range.spec(), spec);
        assert_eq!(range.start(now), now - expected, "spec {spec}");
    }
}

#[test]
fn distinct_windows_select_different_starts() {
    let now = now();
    let hour = TimeRange::parse("1h").expect("1h").start(now);
    let day = TimeRange::parse("24h").expect("24h").start(now);
    let week = TimeRange::parse("7d").expect("7d").start(now);

    assert!(hour > day, "{hour} must start after {day}");
    assert!(day > week, "{day} must start after {week}");
}

#[test]
fn malformed_windows_are_rejected() {
    for spec in [
        "",
        "h",
        "24",
        "24x",
        "1.5h",
        "-1h",
        "abc",
        "99999999999999999d",
    ] {
        assert!(
            TimeRange::parse(spec).is_err(),
            "'{spec}' must not parse into a window"
        );
    }
}

#[test]
fn whitespace_and_case_are_tolerated() {
    let range = TimeRange::parse("  12H  ").expect("12H parses");
    assert_eq!(range.spec(), "12H");
    assert_eq!(range.start(now()), now() - Duration::hours(12));
}

#[test]
fn filter_values_are_parsed_or_rejected() {
    assert_eq!(
        RecordFilter::parse(None).expect("absent"),
        RecordFilter::All
    );
    assert_eq!(
        RecordFilter::parse(Some("  ")).expect("blank"),
        RecordFilter::All
    );
    assert_eq!(
        RecordFilter::parse(Some("ERROR")).expect("error"),
        RecordFilter::Errors
    );
    assert_eq!(
        RecordFilter::parse(Some("success")).expect("success"),
        RecordFilter::Successes
    );
    assert_eq!(
        RecordFilter::parse(Some("timeout")).expect("timeout"),
        RecordFilter::Timeouts
    );

    let rejected = RecordFilter::parse(Some("warnings")).expect_err("unsupported filter");
    assert!(
        rejected.to_string().contains("warnings"),
        "error names the offending value: {rejected}"
    );
}

#[test]
fn error_filter_keeps_explicit_errors_and_timeouts() {
    let success = ExecutionResult::Success {
        output: "ok".to_string(),
    };
    let error = ExecutionResult::Error {
        message: "boom".to_string(),
    };
    let timeout = ExecutionResult::Timeout;

    assert!(RecordFilter::All.keeps(None));
    assert!(!RecordFilter::Errors.keeps(Some(&success)));
    assert!(RecordFilter::Errors.keeps(Some(&error)));
    assert!(RecordFilter::Errors.keeps(Some(&timeout)));
    assert!(!RecordFilter::Errors.keeps(None));

    assert!(RecordFilter::Successes.keeps(Some(&success)));
    assert!(!RecordFilter::Successes.keeps(Some(&error)));
    assert!(!RecordFilter::Successes.keeps(None));

    assert!(RecordFilter::Timeouts.keeps(Some(&timeout)));
    assert!(!RecordFilter::Timeouts.keeps(Some(&error)));
}
