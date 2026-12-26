//! Report construction for the log commands (issues #1440, #1442).
//!
//! Every field of the documented payloads is derived from the records actually
//! observed: tool counts, per-tool latency, repeated error classes, hourly
//! trends and statistics. A step without a recorded result is neither a success
//! nor an error, so it never reaches a rate or an error count.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use uuid::Uuid;

use super::records::{LogRecord, Selection, hour_bucket};
use super::types::{
    ErrorPattern, LogAnalysis, LogSearchResult, LogStats, PerformanceTrend, ToolUsage,
};

/// Distinct messages listed per error class.
const COMMON_MESSAGE_LIMIT: usize = 5;

/// Per-tool aggregates accumulated in one pass.
#[derive(Default)]
struct ToolTotals {
    uses: usize,
    successes: usize,
    observed: usize,
    latency_ms: u64,
}

/// Per-error-class aggregates accumulated in one pass.
#[derive(Default)]
struct ErrorTotals {
    occurrences: usize,
    episodes: BTreeSet<Uuid>,
    messages: BTreeMap<String, usize>,
}

/// Per-hour aggregates accumulated in one pass.
#[derive(Default)]
struct HourTotals {
    latency_ms: u64,
    steps: usize,
    observed: usize,
    successes: usize,
    episodes: HashSet<Uuid>,
}

/// Build the `logs analyze` report.
#[must_use]
pub fn build_analysis(time_range: &str, selection: &Selection) -> LogAnalysis {
    let mut tools: BTreeMap<String, ToolTotals> = BTreeMap::new();
    let mut errors: BTreeMap<String, ErrorTotals> = BTreeMap::new();
    let mut hours: BTreeMap<String, HourTotals> = BTreeMap::new();

    for record in &selection.records {
        let totals = tools.entry(record.tool.clone()).or_default();
        totals.uses += 1;
        totals.latency_ms += record.latency_ms;
        if let Some(success) = record.success() {
            totals.observed += 1;
            if success {
                totals.successes += 1;
            }
        }

        if let Some(error_type) = record.error_type() {
            let totals = errors.entry(error_type).or_default();
            totals.occurrences += 1;
            totals.episodes.insert(record.episode_id);
            if let Some(message) = record.error_message() {
                *totals.messages.entry(message.to_string()).or_default() += 1;
            }
        }

        let totals = hours.entry(record.hour_bucket()).or_default();
        totals.steps += 1;
        totals.latency_ms += record.latency_ms;
        totals.episodes.insert(record.episode_id);
        if let Some(success) = record.success() {
            totals.observed += 1;
            if success {
                totals.successes += 1;
            }
        }
    }

    LogAnalysis {
        time_range: time_range.to_string(),
        total_episodes: selection.episodes.len(),
        total_steps: selection.records.len(),
        average_steps_per_episode: ratio(selection.records.len(), selection.episodes.len()),
        success_rate: success_rate(&selection.records),
        top_tools: tool_usage(tools),
        error_patterns: error_patterns(errors),
        performance_trends: performance_trends(hours),
    }
}

/// Build the `logs stats` report.
#[must_use]
pub fn build_stats(time_range: &str, selection: &Selection) -> LogStats {
    let mut episodes_by_hour: BTreeMap<String, usize> = BTreeMap::new();
    for episode in &selection.episodes {
        *episodes_by_hour
            .entry(hour_bucket(episode.start_time))
            .or_default() += 1;
    }

    let unique_tools: BTreeSet<&str> = selection
        .records
        .iter()
        .map(|record| record.tool.as_str())
        .collect();

    LogStats {
        time_range: time_range.to_string(),
        total_episodes: selection.episodes.len(),
        total_steps: selection.records.len(),
        unique_tools: unique_tools.len(),
        success_rate: success_rate(&selection.records),
        average_latency_ms: mean_latency(&selection.records),
        error_count: selection
            .records
            .iter()
            .filter(|record| record.success() == Some(false))
            .count(),
        episodes_by_hour: episodes_by_hour.into_iter().collect::<HashMap<_, _>>(),
    }
}

/// Build the `logs search` report over the selected records.
///
/// Matching is case-insensitive and requires every whitespace-separated term to
/// appear somewhere in the step's tool, action or observed result. Entries are
/// newest first, and `total_matches` counts the full matching set before
/// `limit`.
#[must_use]
pub fn build_search(
    time_range: &str,
    query: &str,
    selection: &Selection,
    limit: usize,
) -> LogSearchResult {
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|term| term.to_lowercase())
        .collect();

    let mut matching: Vec<&LogRecord> = selection
        .records
        .iter()
        .filter(|record| terms.iter().all(|term| record_matches(record, term)))
        .collect();
    matching.sort_by(|a, b| {
        b.timestamp
            .cmp(&a.timestamp)
            .then_with(|| b.episode_id.cmp(&a.episode_id))
            .then_with(|| b.step_number.cmp(&a.step_number))
    });

    let total_matches = matching.len();
    LogSearchResult {
        query: query.to_string(),
        total_matches,
        results: matching
            .into_iter()
            .take(limit)
            .map(LogRecord::as_entry)
            .collect(),
        time_range: time_range.to_string(),
    }
}

/// Whether one lowercased term appears in the record's searchable text.
fn record_matches(record: &LogRecord, term: &str) -> bool {
    let haystack = format!(
        "{} {} {}",
        record.tool,
        record.action,
        record.observation().unwrap_or_default()
    );
    haystack.to_lowercase().contains(term)
}

/// Share of recorded successes among the steps that recorded a result.
fn success_rate(records: &[LogRecord]) -> f32 {
    let observed = records.iter().filter(|r| r.success().is_some()).count();
    if observed == 0 {
        return 0.0;
    }
    let successes = records.iter().filter(|r| r.success() == Some(true)).count();
    ratio(successes, observed) as f32
}

/// Mean observed step latency, `0.0` when no step was selected.
fn mean_latency(records: &[LogRecord]) -> f64 {
    if records.is_empty() {
        return 0.0;
    }
    let total: u64 = records.iter().map(|record| record.latency_ms).sum();
    total as f64 / records.len() as f64
}

/// Integer division kept in floating point without dividing by zero.
fn ratio(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 / whole as f64
    }
}

/// Per-tool rows, most used first and alphabetical for equal counts.
fn tool_usage(tools: BTreeMap<String, ToolTotals>) -> Vec<ToolUsage> {
    let mut rows: Vec<ToolUsage> = tools
        .into_iter()
        .map(|(tool, totals)| ToolUsage {
            tool,
            usage_count: totals.uses,
            success_rate: if totals.observed == 0 {
                0.0
            } else {
                ratio(totals.successes, totals.observed) as f32
            },
            average_latency_ms: if totals.uses == 0 {
                0.0
            } else {
                totals.latency_ms as f64 / totals.uses as f64
            },
        })
        .collect();
    rows.sort_by(|a, b| {
        b.usage_count
            .cmp(&a.usage_count)
            .then_with(|| a.tool.cmp(&b.tool))
    });
    rows
}

/// Repeated error classes, most frequent first.
fn error_patterns(errors: BTreeMap<String, ErrorTotals>) -> Vec<ErrorPattern> {
    let mut rows: Vec<ErrorPattern> = errors
        .into_iter()
        .map(|(error_type, totals)| {
            let mut messages: Vec<(String, usize)> = totals.messages.into_iter().collect();
            messages.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            ErrorPattern {
                error_type,
                occurrences: totals.occurrences,
                affected_episodes: totals.episodes.len(),
                common_messages: messages
                    .into_iter()
                    .take(COMMON_MESSAGE_LIMIT)
                    .map(|(message, _)| message)
                    .collect(),
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        b.occurrences
            .cmp(&a.occurrences)
            .then_with(|| a.error_type.cmp(&b.error_type))
    });
    rows
}

/// Hourly trends in chronological order.
fn performance_trends(hours: BTreeMap<String, HourTotals>) -> Vec<PerformanceTrend> {
    hours
        .into_iter()
        .map(|(time_bucket, totals)| PerformanceTrend {
            time_bucket,
            average_latency_ms: if totals.steps == 0 {
                0.0
            } else {
                totals.latency_ms as f64 / totals.steps as f64
            },
            success_rate: if totals.observed == 0 {
                0.0
            } else {
                ratio(totals.successes, totals.observed) as f32
            },
            episode_count: totals.episodes.len(),
        })
        .collect()
}

#[cfg(test)]
#[path = "reports_tests.rs"]
mod tests;
