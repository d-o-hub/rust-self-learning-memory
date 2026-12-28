//! Replay one ordered page of episode changes into a destination cache.

use chrono::{DateTime, Utc};
use tokio::time::timeout;
use tracing::{debug, error};
use uuid::Uuid;

use super::synchronizer::SYNC_EPISODE_TIMEOUT;
use super::types::SyncStats;
use super::{EpisodeSyncChange, StorageSynchronizer};
use crate::Episode;

impl<T, R> StorageSynchronizer<T, R>
where
    T: crate::storage::StorageBackend + crate::storage::SyncWatermarkBackend + 'static,
    R: crate::storage::StorageBackend + 'static,
{
    /// Apply a whole page in stream order, returning required write failures.
    pub(super) async fn replay_page(
        &self,
        page: &[EpisodeSyncChange],
        batch_size: usize,
        correlation_id: Uuid,
        stats: &mut SyncStats,
    ) -> usize {
        let mut upserts = Vec::new();
        let mut page_errors = 0usize;

        for change in page {
            match change {
                EpisodeSyncChange::Upsert {
                    episode,
                    modified_at,
                } => upserts.push((episode.as_ref().clone(), *modified_at)),
                EpisodeSyncChange::Delete { episode_id, .. } => {
                    page_errors += self
                        .replay_upserts(&upserts, batch_size, correlation_id, stats)
                        .await;
                    upserts.clear();
                    if page_errors > 0 {
                        return page_errors;
                    }
                    if !self
                        .replay_deletion(*episode_id, correlation_id, stats)
                        .await
                    {
                        return page_errors + 1;
                    }
                }
            }
        }

        page_errors
            + self
                .replay_upserts(&upserts, batch_size, correlation_id, stats)
                .await
    }

    async fn replay_upserts(
        &self,
        upserts: &[(Episode, DateTime<Utc>)],
        batch_size: usize,
        correlation_id: Uuid,
        stats: &mut SyncStats,
    ) -> usize {
        let mut page_errors = 0usize;
        for chunk in upserts.chunks(batch_size) {
            let episodes_chunk: Vec<_> = chunk.iter().map(|(episode, _)| episode.clone()).collect();
            let batch_store_res = timeout(
                SYNC_EPISODE_TIMEOUT,
                self.redb.store_episodes_batch(&episodes_chunk),
            )
            .await;
            let needs_fallback = match batch_store_res {
                Ok(Ok(())) => {
                    stats.episodes_synced += chunk.len();
                    false
                }
                Ok(Err(e)) => {
                    debug!(
                        correlation_id = %correlation_id,
                        "Batch store failed ({}), falling back to per-item sync for chunk of size {}",
                        e,
                        chunk.len()
                    );
                    true
                }
                Err(_) => {
                    debug!(
                        correlation_id = %correlation_id,
                        "Batch store timed out after {:?}, falling back to per-item sync for chunk of size {}",
                        SYNC_EPISODE_TIMEOUT,
                        chunk.len()
                    );
                    true
                }
            };

            if needs_fallback {
                self.sync_chunk_fallback(chunk, correlation_id, stats, &mut page_errors)
                    .await;
            }
            for (episode, _) in chunk {
                self.sync_episode_summary_if_supported(episode.episode_id, correlation_id)
                    .await;
            }
        }
        page_errors
    }

    async fn replay_deletion(
        &self,
        episode_id: Uuid,
        correlation_id: Uuid,
        stats: &mut SyncStats,
    ) -> bool {
        match timeout(SYNC_EPISODE_TIMEOUT, self.redb.delete_episode(episode_id)).await {
            Ok(Ok(())) => {
                stats.episodes_deleted += 1;
                true
            }
            Ok(Err(e)) => {
                error!(
                    correlation_id = %correlation_id,
                    "Failed to replay deletion of episode {}: {}",
                    episode_id,
                    e
                );
                stats.errors += 1;
                false
            }
            Err(_) => {
                error!(
                    correlation_id = %correlation_id,
                    "Timeout replaying deletion of episode {} after {:?}",
                    episode_id,
                    SYNC_EPISODE_TIMEOUT
                );
                stats.errors += 1;
                false
            }
        }
    }

    async fn sync_chunk_fallback(
        &self,
        chunk: &[(Episode, DateTime<Utc>)],
        correlation_id: Uuid,
        stats: &mut SyncStats,
        page_errors: &mut usize,
    ) {
        for (episode, _) in chunk {
            let episode_id = episode.episode_id;
            match timeout(SYNC_EPISODE_TIMEOUT, self.redb.store_episode(episode)).await {
                Ok(Ok(())) => stats.episodes_synced += 1,
                Ok(Err(e)) => {
                    error!(
                        correlation_id = %correlation_id,
                        "Failed to sync episode {}: {}",
                        episode_id,
                        e
                    );
                    stats.errors += 1;
                    *page_errors += 1;
                }
                Err(_) => {
                    error!(
                        correlation_id = %correlation_id,
                        "Timeout syncing episode {} after {:?}",
                        episode_id,
                        SYNC_EPISODE_TIMEOUT
                    );
                    stats.errors += 1;
                    *page_errors += 1;
                }
            }
        }
    }
}
