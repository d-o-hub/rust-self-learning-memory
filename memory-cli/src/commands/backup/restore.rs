//! The restore plan: every record resolved against the destination before the
//! first write.
//!
//! A restore is one decision followed by one execution: the archive is read and
//! validated, then every episode *and* every pattern is looked up in the
//! destination. A record the destination already holds is a conflict — kept
//! unless `--force`, because `store_episode` and `store_pattern` insert by ID
//! and would otherwise replace it. A lookup that fails is neither a conflict
//! nor a confirmation of absence, so the whole restore aborts before the first
//! write (issue #1379).
//!
//! The lookups are the backends' own read-only `get_episode` / `get_pattern`
//! calls. They deliberately bypass `SelfLearningMemory::get_episode`, which
//! backfills the cache on a durable hit: a preview must not write, and a
//! conflict check must not repair the store it is inspecting.

use anyhow::bail;
use do_memory_core::{Episode, Pattern, PatternId};
use uuid::Uuid;

use super::export::Destination;

/// What a restore will write, and what it keeps.
#[derive(Debug, Default)]
pub struct RestorePlan {
    /// Episodes the destination does not hold, or that `--force` replaces.
    pub episodes: Vec<Episode>,
    /// Patterns the destination does not hold, or that `--force` replaces.
    pub patterns: Vec<Pattern>,
    /// Episode conflicts kept in the destination.
    pub episodes_skipped: usize,
    /// Pattern conflicts kept in the destination.
    pub patterns_skipped: usize,
}

impl RestorePlan {
    /// Episodes to write: every archive record but the conflicts.
    #[must_use]
    pub fn episodes_planned(&self) -> usize {
        self.episodes.len()
    }

    /// Patterns to write: every archive record but the conflicts.
    #[must_use]
    pub fn patterns_planned(&self) -> usize {
        self.patterns.len()
    }
}

/// Resolve every record in the archive against `destinations`.
///
/// The pass is complete before anything is written, so a failure on the last
/// record leaves the destination untouched — not half-restored.
pub async fn preflight(
    destinations: &[Destination],
    episodes: Vec<Episode>,
    patterns: Vec<Pattern>,
    force: bool,
) -> anyhow::Result<RestorePlan> {
    let mut plan = RestorePlan::default();

    // `--force` plans conflicts too, but the lookup still runs: a destination
    // that cannot answer must abort the restore, not be overwritten blind.
    for episode in episodes {
        let conflicting = episode_present(destinations, episode.episode_id).await?;
        if conflicting && !force {
            plan.episodes_skipped += 1;
        } else {
            plan.episodes.push(episode);
        }
    }

    for pattern in patterns {
        let conflicting = pattern_present(destinations, pattern.id()).await?;
        if conflicting && !force {
            plan.patterns_skipped += 1;
        } else {
            plan.patterns.push(pattern);
        }
    }

    Ok(plan)
}

/// Whether any destination already holds `id`.
async fn episode_present(destinations: &[Destination], id: Uuid) -> anyhow::Result<bool> {
    for destination in destinations {
        match destination.backend.get_episode(id).await {
            Ok(Some(_)) => return Ok(true),
            Ok(None) => {}
            Err(error) => bail!(
                "could not read episode {id} from the {} backend, so the restore wrote \
                 nothing: {error}",
                destination.name
            ),
        }
    }
    Ok(false)
}

/// Whether any destination already holds `id`.
async fn pattern_present(destinations: &[Destination], id: PatternId) -> anyhow::Result<bool> {
    for destination in destinations {
        match destination.backend.get_pattern(id).await {
            Ok(Some(_)) => return Ok(true),
            Ok(None) => {}
            Err(error) => bail!(
                "could not read pattern {id} from the {} backend, so the restore wrote \
                 nothing: {error}",
                destination.name
            ),
        }
    }
    Ok(false)
}
