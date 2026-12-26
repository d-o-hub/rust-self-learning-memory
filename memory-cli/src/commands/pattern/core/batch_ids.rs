//! Strict `--ids` and `--success-rate` handling for the batch pattern commands
//! (issue #1435).
//!
//! Every batch subcommand used to reduce its id list with `filter_map`, so a
//! typo silently shortened the list and the command still exited zero. Validation
//! and the rate rewrite live here so they can be tested without storage.

use anyhow::{Result, bail};
use do_memory_core::{Pattern, episode::PatternId};
use uuid::Uuid;

/// Parse a comma-separated id list, rejecting every entry that is not a UUID.
///
/// Duplicates collapse to their first position so a repeated id is one mutation.
///
/// # Errors
///
/// Names every offending token when the list holds a non-UUID entry, and rejects
/// a list that names no pattern at all.
pub(super) fn parse_ids(raw: &str) -> Result<Vec<PatternId>> {
    if raw.trim().is_empty() {
        bail!("--ids must name at least one pattern UUID");
    }

    let mut ids = Vec::new();
    let mut invalid = Vec::new();
    for token in raw.split(',') {
        let trimmed = token.trim();
        match trimmed.parse::<Uuid>() {
            Ok(id) => {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            Err(_) => invalid.push(format!("'{trimmed}'")),
        }
    }

    if !invalid.is_empty() {
        bail!(
            "These --ids entries are not pattern UUIDs: {}",
            invalid.join(", ")
        );
    }

    Ok(ids)
}

/// Reject a rate that cannot describe a share of the stored attempts.
///
/// # Errors
///
/// A non-finite or out-of-range rate is refused before any row is read or
/// written, so the counts it would corrupt are never computed.
pub(super) fn validate_rate(rate: f32) -> Result<()> {
    if !rate.is_finite() {
        bail!("--success-rate must be a finite number between 0 and 1, got {rate}");
    }
    if !(0.0..=1.0).contains(&rate) {
        bail!("--success-rate must be between 0 and 1, got {rate}");
    }
    Ok(())
}

/// Rewrite a `DecisionPoint`'s outcome counts to hold `rate`.
///
/// Returns `false` for every other variant, which carries no outcome counts to
/// rewrite: the caller reports those ids instead of counting them as updated.
pub(super) fn apply_rate(pattern: &mut Pattern, rate: f32) -> bool {
    match pattern {
        Pattern::DecisionPoint { outcome_stats, .. } => {
            let total = outcome_stats.total_count;
            let successes = ((rate * total as f32).round() as usize).min(total);
            outcome_stats.success_count = successes;
            outcome_stats.failure_count = total - successes;
            true
        }
        _ => false,
    }
}

#[cfg(test)]
#[path = "batch_ids_tests.rs"]
mod tests;
