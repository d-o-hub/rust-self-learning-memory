//! `--since` and `--filter` parsing for the log commands (issue #1441).
//!
//! Every log subcommand advertises a `--since` window and two of them accept a
//! `--filter`, so both are parsed here once and rejected loudly: a criterion the
//! command cannot honour must fail the run instead of widening it.

use anyhow::anyhow;
use chrono::{DateTime, Duration, Utc};
use do_memory_core::ExecutionResult;

/// A parsed `--since` window, keeping the operator's own spelling for output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeRange {
    spec: String,
    window: Duration,
}

impl TimeRange {
    /// Parse `--since` as `<count><unit>`, with `s`, `m`, `h`, `d` and `w` units.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty value, a missing or unknown unit, a
    /// non-numeric count, a negative count or a window that overflows.
    pub fn parse(spec: &str) -> anyhow::Result<Self> {
        let trimmed = spec.trim();
        let (unit_index, unit) = trimmed
            .char_indices()
            .next_back()
            .ok_or_else(|| anyhow!("--since must not be empty"))?;
        let count: i64 = trimmed[..unit_index].trim().parse().map_err(|_| {
            anyhow!("--since '{spec}' is not a <count><unit> window such as 1h, 24h or 7d")
        })?;
        if count < 0 {
            return Err(anyhow!("--since '{spec}' must not be negative"));
        }

        let unit_seconds: i64 = match unit.to_ascii_lowercase() {
            's' => 1,
            'm' => 60,
            'h' => 60 * 60,
            'd' => 24 * 60 * 60,
            'w' => 7 * 24 * 60 * 60,
            other => {
                return Err(anyhow!(
                    "--since '{spec}' uses an unknown unit '{other}'; use s, m, h, d or w"
                ));
            }
        };

        let seconds = count.checked_mul(unit_seconds).ok_or_else(|| {
            anyhow!("--since '{spec}' is too large to represent as a time window")
        })?;
        let window = Duration::try_seconds(seconds).ok_or_else(|| {
            anyhow!("--since '{spec}' is too large to represent as a time window")
        })?;

        Ok(Self {
            spec: trimmed.to_string(),
            window,
        })
    }

    /// The operator's own `--since` spelling, echoed into the report.
    #[must_use]
    pub fn spec(&self) -> &str {
        &self.spec
    }

    /// Start of the window, inclusive, measured back from `now`.
    #[must_use]
    pub fn start(&self, now: DateTime<Utc>) -> DateTime<Utc> {
        now - self.window
    }
}

/// Which observed step results a `--filter` keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecordFilter {
    /// Every stored step, recorded result or not.
    #[default]
    All,
    /// Failed steps: an explicit error or a timeout.
    Errors,
    /// Steps that recorded a successful result.
    Successes,
    /// Steps that recorded a timeout.
    Timeouts,
}

impl RecordFilter {
    /// Parse the `--filter` flag; absent or empty means [`RecordFilter::All`].
    ///
    /// # Errors
    ///
    /// Returns an error naming an unsupported value rather than silently
    /// ignoring it and reporting an unfiltered selection.
    pub fn parse(spec: Option<&str>) -> anyhow::Result<Self> {
        let Some(raw) = spec.map(str::trim).filter(|raw| !raw.is_empty()) else {
            return Ok(Self::All);
        };

        match raw.to_ascii_lowercase().as_str() {
            "all" => Ok(Self::All),
            "error" | "errors" => Ok(Self::Errors),
            "success" | "successes" => Ok(Self::Successes),
            "timeout" | "timeouts" => Ok(Self::Timeouts),
            other => Err(anyhow!(
                "--filter '{other}' is not supported; use all, error, success or timeout"
            )),
        }
    }

    /// Whether this filter keeps a step with the given recorded result.
    #[must_use]
    pub fn keeps(self, result: Option<&ExecutionResult>) -> bool {
        match self {
            Self::All => true,
            Self::Errors => matches!(
                result,
                Some(ExecutionResult::Error { .. } | ExecutionResult::Timeout)
            ),
            Self::Successes => matches!(result, Some(ExecutionResult::Success { .. })),
            Self::Timeouts => matches!(result, Some(ExecutionResult::Timeout)),
        }
    }
}

#[cfg(test)]
#[path = "range_tests.rs"]
mod tests;
