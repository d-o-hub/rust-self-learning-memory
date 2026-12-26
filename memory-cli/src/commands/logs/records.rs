//! Storage selection behind the log commands (issues #1440, #1441).
//!
//! The commands used to query one backend each with one hardcoded window, so
//! they disagreed about what was stored and none honoured `--since`. Selection
//! now goes through the shared exhaustive episode enumeration and the same two
//! criteria (window, filter) for every subcommand.

use chrono::{DateTime, Utc};
use do_memory_core::{Episode, ExecutionResult, SelfLearningMemory};
use uuid::Uuid;

use super::range::{RecordFilter, TimeRange};
use super::types::LogEntry;

/// Longest error signature kept when classifying repeated failures.
const SIGNATURE_LIMIT: usize = 60;

/// One execution step selected for a log command.
#[derive(Debug, Clone)]
pub struct LogRecord {
    pub episode_id: Uuid,
    pub episode_start: DateTime<Utc>,
    pub step_number: usize,
    pub timestamp: DateTime<Utc>,
    pub tool: String,
    pub action: String,
    pub result: Option<ExecutionResult>,
    pub latency_ms: u64,
}

impl LogRecord {
    /// `Some(true)`/`Some(false)` only for a recorded result.
    #[must_use]
    pub fn success(&self) -> Option<bool> {
        self.result.as_ref().map(ExecutionResult::is_success)
    }

    /// Severity label for the entry, derived from the recorded result.
    #[must_use]
    pub fn level(&self) -> &'static str {
        match &self.result {
            Some(ExecutionResult::Success { .. }) => "info",
            Some(ExecutionResult::Error { .. } | ExecutionResult::Timeout) => "error",
            None => "unknown",
        }
    }

    /// Text the step observed: the output, the error message or the timeout marker.
    #[must_use]
    pub fn observation(&self) -> Option<String> {
        match &self.result {
            Some(ExecutionResult::Success { output }) => Some(output.clone()),
            Some(ExecutionResult::Error { message }) => Some(message.clone()),
            Some(ExecutionResult::Timeout) => Some("timeout".to_string()),
            None => None,
        }
    }

    /// Classification of a failed step, so repeats of the same failure group.
    #[must_use]
    pub fn error_type(&self) -> Option<String> {
        match &self.result {
            Some(ExecutionResult::Error { message }) => Some(message_signature(message)),
            Some(ExecutionResult::Timeout) => Some("timeout".to_string()),
            _ => None,
        }
    }

    /// The recorded error message, if the step reported one.
    #[must_use]
    pub fn error_message(&self) -> Option<&str> {
        match &self.result {
            Some(ExecutionResult::Error { message }) => Some(message.as_str()),
            _ => None,
        }
    }

    /// Project the record onto the documented search payload.
    #[must_use]
    pub fn as_entry(&self) -> LogEntry {
        LogEntry {
            episode_id: self.episode_id.to_string(),
            timestamp: self.timestamp.to_rfc3339(),
            level: self.level().to_string(),
            tool: Some(self.tool.clone()),
            action: Some(self.action.clone()),
            success: self.success(),
            latency_ms: Some(self.latency_ms),
            observation: self.observation(),
        }
    }

    /// Hour bucket the step belongs to, `YYYY-MM-DDTHH:00Z` so the text sorts
    /// chronologically as well as lexicographically.
    #[must_use]
    pub fn hour_bucket(&self) -> String {
        hour_bucket(self.timestamp)
    }
}

/// The episodes and step records one log command reads.
#[derive(Debug, Default)]
pub struct Selection {
    /// Episodes inside the window that the filter selects, in `(start, id)` order.
    pub episodes: Vec<Episode>,
    /// Every step of those episodes the filter keeps.
    pub records: Vec<LogRecord>,
}

/// Select the episodes and steps a log command reports on.
///
/// # Errors
///
/// A storage read failure is an error, never an empty successful report.
pub async fn select(
    memory: &SelfLearningMemory,
    range: &TimeRange,
    filter: RecordFilter,
    now: DateTime<Utc>,
) -> anyhow::Result<Selection> {
    let start = range.start(now);
    let mut stored = memory
        .get_all_episodes()
        .await
        .map_err(|error| anyhow::anyhow!("Failed to read stored episodes: {error}"))?;
    stored.retain(|episode| episode.start_time >= start);
    stored.sort_by(|a, b| {
        a.start_time
            .cmp(&b.start_time)
            .then_with(|| a.episode_id.cmp(&b.episode_id))
    });

    let mut selection = Selection::default();
    for episode in stored {
        if !episode_selected(&episode, filter) {
            continue;
        }
        selection.records.extend(episode_records(&episode, filter));
        selection.episodes.push(episode);
    }

    Ok(selection)
}

/// Whether the filter selects at least one of the episode's steps.
fn episode_selected(episode: &Episode, filter: RecordFilter) -> bool {
    filter == RecordFilter::All
        || episode
            .steps
            .iter()
            .any(|step| filter.keeps(step.result.as_ref()))
}

/// The kept step records of one episode, in step order.
fn episode_records(episode: &Episode, filter: RecordFilter) -> Vec<LogRecord> {
    episode
        .steps
        .iter()
        .filter(|step| filter.keeps(step.result.as_ref()))
        .map(|step| LogRecord {
            episode_id: episode.episode_id,
            episode_start: episode.start_time,
            step_number: step.step_number,
            timestamp: step.timestamp,
            tool: step.tool.clone(),
            action: step.action.clone(),
            result: step.result.clone(),
            latency_ms: step.latency_ms,
        })
        .collect()
}

/// `YYYY-MM-DDTHH:00Z` for the hour containing `instant`.
#[must_use]
pub fn hour_bucket(instant: DateTime<Utc>) -> String {
    instant.format("%Y-%m-%dT%H:00Z").to_string()
}

/// Group repeats of the same failure: lowercased, whitespace-collapsed, with
/// digit runs replaced by `#` and the result truncated to [`SIGNATURE_LIMIT`].
fn message_signature(message: &str) -> String {
    let mut signature = String::with_capacity(SIGNATURE_LIMIT);
    let mut written = 0;
    let mut last_was_space = false;
    let mut in_digits = false;

    for character in message.chars().flat_map(char::to_lowercase) {
        if character.is_ascii_digit() {
            if !in_digits {
                signature.push('#');
                written += 1;
                in_digits = true;
            }
        } else {
            in_digits = false;
            if character.is_whitespace() {
                if !last_was_space && written > 0 {
                    signature.push(' ');
                    written += 1;
                }
                last_was_space = true;
            } else {
                last_was_space = false;
                signature.push(character);
                written += 1;
            }
        }

        if written >= SIGNATURE_LIMIT {
            break;
        }
    }

    signature.trim_end().to_string()
}

#[cfg(test)]
#[path = "records_tests.rs"]
mod tests;
