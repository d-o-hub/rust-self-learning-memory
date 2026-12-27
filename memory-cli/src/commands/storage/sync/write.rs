//! Destination writes and linked-record mirroring for storage sync.

use std::sync::Arc;

use do_memory_core::{Episode, EpisodeSyncChange, StorageBackend};

use super::{LinkedCounts, SyncReport};

/// Write one page of episodes, falling back from batch to per-item writes.
pub(super) async fn write_episodes(
    destination: &Arc<dyn StorageBackend>,
    episodes: &[Episode],
    progress: &dyn Fn(&str),
) -> Result<usize, (usize, String)> {
    if episodes.is_empty() {
        return Ok(0);
    }
    match destination.store_episodes_batch(episodes).await {
        Ok(()) => return Ok(episodes.len()),
        Err(batch_error) => {
            progress(&format!(
                "batch write of {} episodes failed ({batch_error}); retrying one at a time",
                episodes.len()
            ));
        }
    }

    let mut written = 0;
    for episode in episodes {
        if let Err(e) = destination.store_episode(episode).await {
            return Err((
                written,
                format!(
                    "episode {} failed to write to the cache: {e}",
                    episode.episode_id
                ),
            ));
        }
        written += 1;
    }
    Ok(written)
}

/// Replay one page in stream order, batching only consecutive upserts.
pub(super) async fn replay_page(
    source: &Arc<dyn StorageBackend>,
    destination: &Arc<dyn StorageBackend>,
    page: &[EpisodeSyncChange],
    report: &mut SyncReport,
    progress: &dyn Fn(&str),
) -> bool {
    let episode_count = page
        .iter()
        .filter(|change| matches!(change, EpisodeSyncChange::Upsert { .. }))
        .count();
    progress(&format!(
        "Page {}: writing {} episodes and {} deletions",
        report.pages_scanned + 1,
        episode_count,
        page.len() - episode_count
    ));

    let mut episodes = Vec::new();
    for change in page {
        match change {
            EpisodeSyncChange::Upsert { episode, .. } => {
                episodes.push(episode.as_ref().clone());
            }
            EpisodeSyncChange::Delete { episode_id, .. } => {
                if !flush_upserts(source, destination, &mut episodes, report, progress).await {
                    return false;
                }
                progress(&format!("Deleting episode {episode_id} from the cache"));
                if let Err(e) = destination.delete_episode(*episode_id).await {
                    report.fail(format!(
                        "episode {episode_id} failed to delete from the cache: {e}; re-run `storage sync` to retry"
                    ));
                    return false;
                }
                report.episodes_deleted += 1;
            }
        }
    }

    flush_upserts(source, destination, &mut episodes, report, progress).await
}

async fn flush_upserts(
    source: &Arc<dyn StorageBackend>,
    destination: &Arc<dyn StorageBackend>,
    episodes: &mut Vec<Episode>,
    report: &mut SyncReport,
    progress: &dyn Fn(&str),
) -> bool {
    if episodes.is_empty() {
        return true;
    }
    match write_episodes(destination, episodes, progress).await {
        Ok(written) => report.episodes_synced += written,
        Err((written, failure)) => {
            report.episodes_synced += written;
            report.fail(format!(
                "{failure}; re-run `storage sync` to resume from {}",
                report
                    .watermark
                    .map_or_else(|| "the beginning".to_string(), |w| w.to_rfc3339())
            ));
            return false;
        }
    }

    let mut linked = LinkedCounts::default();
    for episode in episodes.iter() {
        mirror_linked_records(source, destination, episode, &mut linked, progress).await;
    }
    report.patterns_synced += linked.patterns;
    report.heuristics_synced += linked.heuristics;
    report.summaries_synced += linked.summaries;
    report.warnings += linked.warnings;
    episodes.clear();
    true
}

/// Mirror an episode's linked patterns, heuristics, and summary to the cache.
pub(super) async fn mirror_linked_records(
    source: &Arc<dyn StorageBackend>,
    destination: &Arc<dyn StorageBackend>,
    episode: &Episode,
    linked: &mut LinkedCounts,
    progress: &dyn Fn(&str),
) {
    for pattern_id in &episode.patterns {
        match source.get_pattern(*pattern_id).await {
            Ok(Some(pattern)) => match destination.store_pattern(&pattern).await {
                Ok(()) => linked.patterns += 1,
                Err(e) => {
                    linked.warnings += 1;
                    progress(&format!(
                        "warning: pattern {pattern_id} was not cached: {e}"
                    ));
                }
            },
            Ok(None) => {}
            Err(e) => {
                linked.warnings += 1;
                progress(&format!(
                    "warning: pattern {pattern_id} could not be read from the source: {e}"
                ));
            }
        }
    }

    for heuristic_id in &episode.heuristics {
        match source.get_heuristic(*heuristic_id).await {
            Ok(Some(heuristic)) => match destination.store_heuristic(&heuristic).await {
                Ok(()) => linked.heuristics += 1,
                Err(e) => {
                    linked.warnings += 1;
                    progress(&format!(
                        "warning: heuristic {heuristic_id} was not cached: {e}"
                    ));
                }
            },
            Ok(None) => {}
            Err(e) => {
                linked.warnings += 1;
                progress(&format!(
                    "warning: heuristic {heuristic_id} could not be read from the source: {e}"
                ));
            }
        }
    }

    if !(source.supports_episode_summaries() && destination.supports_episode_summaries()) {
        return;
    }
    match source.get_episode_summary(episode.episode_id).await {
        Ok(Some(summary)) => match destination.store_episode_summary(&summary).await {
            Ok(()) => linked.summaries += 1,
            Err(e) => {
                linked.warnings += 1;
                progress(&format!(
                    "warning: summary for {} was not cached: {}",
                    episode.episode_id, e
                ));
            }
        },
        Ok(None) => {}
        Err(e) => {
            linked.warnings += 1;
            progress(&format!(
                "warning: summary for {} could not be read from the source: {}",
                episode.episode_id, e
            ));
        }
    }
}
