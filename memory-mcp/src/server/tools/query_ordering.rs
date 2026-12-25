//! Strict matching and ordering of `query_memory` results (issue #1453).
//!
//! The retrieval provider returns a candidate pool; the page a client asked for
//! is selected here, by literal matching and the requested ordering, and only
//! then truncated. Keeping the selection out of the handler keeps both paths
//! (with and without provenance) identical and `core.rs` within its size budget.

use do_memory_core::{Episode, TaskOutcome};
use std::sync::Arc;

/// Success score for outcome ordering (higher is better).
#[must_use]
pub(super) fn outcome_score(episode: &Episode) -> u8 {
    match &episode.outcome {
        Some(TaskOutcome::Success { .. }) => 3,
        Some(TaskOutcome::PartialSuccess { .. }) => 2,
        Some(TaskOutcome::Failure { .. }) => 1,
        Some(TaskOutcome::Abstained { .. }) => 1, // Between failure and partial in core; clamped to u8 scale
        None => 0,
    }
}

/// Keep only the candidates that literally contain `query`.
///
/// Matching is case-insensitive and covers the task description, every step
/// action, its parameters and its recorded result.
#[must_use]
pub(super) fn matching_episodes(episodes: Vec<Arc<Episode>>, query: &str) -> Vec<Episode> {
    let query_lc = query.to_lowercase();
    episodes
        .into_iter()
        .filter(|arc_ep| {
            let ep = arc_ep.as_ref();
            if ep.task_description.to_lowercase().contains(&query_lc) {
                return true;
            }
            ep.steps.iter().any(|step| {
                step.action.to_lowercase().contains(&query_lc)
                    || step
                        .parameters()
                        .to_string()
                        .to_lowercase()
                        .contains(&query_lc)
                    || step.result.as_ref().is_some_and(|result| {
                        serde_json::to_string(result)
                            .unwrap_or_default()
                            .to_lowercase()
                            .contains(&query_lc)
                    })
            })
        })
        .map(|arc_ep| arc_ep.as_ref().clone())
        .collect()
}

/// Apply the requested stable ordering to the matched candidates.
///
/// `relevance` keeps the retrieval order; every other order is total, so the
/// same query yields the same page regardless of the provider's ranking.
pub(super) fn sort_episodes(episodes: &mut [Episode], sort: &str) {
    match sort {
        "newest" => {
            episodes.sort_by(|a, b| {
                b.start_time
                    .cmp(&a.start_time)
                    .then_with(|| a.episode_id.cmp(&b.episode_id))
            });
        }
        "oldest" => {
            episodes.sort_by(|a, b| {
                a.start_time
                    .cmp(&b.start_time)
                    .then_with(|| a.episode_id.cmp(&b.episode_id))
            });
        }
        "duration" => {
            episodes.sort_by(|a, b| {
                let dur_a = a.end_time.map(|e| e - a.start_time);
                let dur_b = b.end_time.map(|e| e - b.start_time);
                dur_b
                    .cmp(&dur_a)
                    .then_with(|| a.episode_id.cmp(&b.episode_id))
            });
        }
        "success" => {
            episodes.sort_by(|a, b| {
                outcome_score(b)
                    .cmp(&outcome_score(a))
                    .then_with(|| a.episode_id.cmp(&b.episode_id))
            });
        }
        _ => {} // "relevance" - keep retrieval order
    }
}
