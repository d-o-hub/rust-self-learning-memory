//! Storage synchronizer for coordinating Turso and redb

use crate::{Error, MAX_QUERY_LIMIT, Result};
use chrono::{DateTime, Utc};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;
use tokio::time::timeout;
use tracing::{debug, error, info};
use uuid::Uuid;

use super::checkpoint::{SyncDestination, SyncMode, select_start_watermark};
use super::types::{SyncState, SyncStats};

// ============================================================================
// Timeout Constants
// ============================================================================

/// Timeout for sync episode operations (30 seconds)
const SYNC_EPISODE_TIMEOUT: Duration = Duration::from_secs(30);

/// Timeout for sync all episodes operations (60 seconds)
const SYNC_ALL_TIMEOUT: Duration = Duration::from_secs(60);

/// Storage synchronizer for coordinating Turso and redb
pub struct StorageSynchronizer<T, R> {
    /// Source storage (typically Turso - durable)
    pub turso: Arc<T>,
    /// Cache storage (typically redb - fast)
    pub redb: Arc<R>,
    sync_state: Arc<RwLock<SyncState>>,
    /// Maximum number of episodes fetched per incremental-sync page.
    ///
    /// Clamped to [`MAX_QUERY_LIMIT`] so a single page can never exceed the
    /// storage-layer bound.
    page_size: usize,
    /// Maximum number of episodes written in a single batch call.
    batch_size: usize,
    /// Destination cache whose checkpoint this synchronizer records.
    ///
    /// Progress is persisted per destination (issue #1331), so two caches fed
    /// by the same source keep independent checkpoints.
    destination: SyncDestination,
}

impl<T, R> StorageSynchronizer<T, R> {
    /// Create a new storage synchronizer
    pub fn new(turso: Arc<T>, redb: Arc<R>) -> Self {
        Self {
            turso,
            redb,
            sync_state: Arc::new(RwLock::new(SyncState::default())),
            page_size: MAX_QUERY_LIMIT,
            batch_size: super::types::SyncConfig::default().batch_size,
            destination: SyncDestination::legacy(),
        }
    }

    /// Set the per-page bound used by incremental syncs.
    ///
    /// The value is clamped to `1..=`[`MAX_QUERY_LIMIT`]; the default is
    /// `MAX_QUERY_LIMIT`. Smaller pages are useful for tests and for limiting
    /// the working set on memory-constrained hosts.
    #[must_use]
    pub fn with_page_size(mut self, page_size: usize) -> Self {
        self.page_size = page_size.clamp(1, MAX_QUERY_LIMIT);
        self
    }

    /// Set the batch chunk size used for store operations.
    ///
    /// The value is clamped to `1..=`[`MAX_QUERY_LIMIT`].
    #[must_use]
    pub fn with_batch_size(mut self, batch_size: usize) -> Self {
        self.batch_size = batch_size.clamp(1, MAX_QUERY_LIMIT);
        self
    }

    /// Record progress for a specific destination cache (issue #1331).
    ///
    /// Throwaway `StorageSynchronizer`s built for the same source must be told
    /// which cache they write to, otherwise they share
    /// [`SyncDestination::legacy`]'s checkpoint: a fresh cache would inherit the
    /// other cache's timestamp and skip every older row.
    ///
    /// Use a stable id per cache (its file path, or a cache generation) and a
    /// [`SyncMode::Rebuild`] run when replacing a damaged or expired cache.
    #[must_use]
    pub fn with_destination(mut self, destination: SyncDestination) -> Self {
        self.destination = destination;
        self
    }

    /// Get the current synchronization state
    pub async fn get_sync_state(&self) -> SyncState {
        self.sync_state.read().await.clone()
    }

    /// Record a fully-synced page so the next run resumes from its end.
    async fn advance_watermark(&self, watermark: DateTime<Utc>) {
        self.sync_state.write().await.modified_watermark = Some(watermark);
    }

    /// Update sync state after a successful sync
    async fn update_sync_state(&self, episodes_synced: usize, errors: usize) {
        let mut state = self.sync_state.write().await;
        state.last_sync = Some(chrono::Utc::now());
        state.sync_count += 1;
        if errors > 0 {
            state.last_error = Some(format!(
                "Synced {episodes_synced} episodes with {errors} errors"
            ));
        } else {
            state.last_error = None;
        }
    }
}

// Concrete implementations using the StorageBackend trait

impl<T, R> StorageSynchronizer<T, R>
where
    T: crate::storage::StorageBackend + crate::storage::SyncWatermarkBackend + 'static,
    R: crate::storage::StorageBackend + 'static,
{
    /// Resolve the watermark this run starts from.
    ///
    /// An incremental run prefers this process's progress, then the durable
    /// checkpoint of *this destination* (which survives restarts), then the
    /// caller's `since`. A rebuild ignores both checkpoints so a replacement
    /// cache starts from the requested baseline.
    async fn resolve_start_watermark(
        &self,
        since: DateTime<Utc>,
        mode: SyncMode,
    ) -> Result<DateTime<Utc>> {
        if mode.is_rebuild() {
            // Persist the baseline before the first page: an interrupted rebuild
            // must leave a checkpoint describing what was actually rescanned,
            // never the stale one from the cache this one replaces.
            self.persist_watermark(since).await?;
            return Ok(since);
        }

        let in_memory = self.sync_state.read().await.modified_watermark;
        let durable = match timeout(
            SYNC_ALL_TIMEOUT,
            self.turso.load_sync_watermark(&self.destination),
        )
        .await
        {
            Ok(Ok(watermark)) => watermark,
            Ok(Err(e)) => return Err(Error::Storage(format!("Error loading sync watermark: {e}"))),
            Err(_) => {
                return Err(Error::Storage(format!(
                    "Timeout loading sync watermark after {SYNC_ALL_TIMEOUT:?}"
                )));
            }
        };

        Ok(select_start_watermark(mode, in_memory, durable, since))
    }

    /// Fallback method to sync a chunk item by item when a batch operation fails.
    async fn sync_chunk_fallback(
        &self,
        chunk: &[(crate::Episode, DateTime<Utc>)],
        correlation_id: Uuid,
        stats: &mut SyncStats,
        page_errors: &mut usize,
    ) {
        for (episode, _modified_at) in chunk {
            let episode_id = episode.episode_id;
            match timeout(SYNC_EPISODE_TIMEOUT, self.redb.store_episode(episode)).await {
                Ok(Ok(())) => stats.episodes_synced += 1,
                Ok(Err(err)) => {
                    error!(
                        correlation_id = %correlation_id,
                        "Failed to sync episode {}: {}",
                        episode_id,
                        err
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

    /// Durably persist a fully-synced page, then advance the in-memory
    /// watermark. Persisting first means a storage failure leaves the prior
    /// watermark intact and the page is retried on the next run.
    async fn persist_watermark(&self, watermark: DateTime<Utc>) -> Result<()> {
        let saved = self.turso.save_sync_watermark(&self.destination, watermark);
        match timeout(SYNC_ALL_TIMEOUT, saved).await {
            Ok(Ok(())) => {
                self.advance_watermark(watermark).await;
                Ok(())
            }
            Ok(Err(e)) => Err(Error::Storage(format!(
                "Error persisting sync watermark: {e}"
            ))),
            Err(_) => Err(Error::Storage(format!(
                "Timeout persisting sync watermark after {SYNC_ALL_TIMEOUT:?}"
            ))),
        }
    }

    /// Sync a single episode from Turso (source) to redb (cache)
    ///
    /// Fetches the episode from the source storage and stores it in the cache storage.
    ///
    /// # Arguments
    ///
    /// * `episode_id` - UUID of the episode to sync
    ///
    /// # Errors
    ///
    /// Returns error if episode not found or storage operation fails
    pub async fn sync_episode_to_cache(&self, episode_id: Uuid) -> Result<()> {
        let correlation_id = Uuid::new_v4();

        info!(correlation_id = %correlation_id, "Syncing episode {} to cache", episode_id);

        // Fetch from Turso (source of truth) with timeout
        // timeout returns Result<Result<Option<Episode>, Error>, Elapsed>
        let episode = match timeout(SYNC_EPISODE_TIMEOUT, self.turso.get_episode(episode_id)).await
        {
            Ok(Ok(Some(episode))) => episode,
            Ok(Ok(None)) => {
                return Err(Error::Storage(format!(
                    "Episode {episode_id} not found in source storage"
                )));
            }
            Ok(Err(e)) => return Err(Error::Storage(format!("Error fetching episode: {e}"))),
            Err(_) => {
                return Err(Error::Storage(format!(
                    "Timeout fetching episode {episode_id} after {SYNC_EPISODE_TIMEOUT:?}"
                )));
            }
        };

        // Store in redb cache with timeout
        match timeout(SYNC_EPISODE_TIMEOUT, self.redb.store_episode(&episode)).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(Error::Storage(format!("Error storing episode: {e}"))),
            Err(_) => {
                return Err(Error::Storage(format!(
                    "Timeout storing episode {episode_id} after {SYNC_EPISODE_TIMEOUT:?}"
                )));
            }
        }

        self.sync_episode_summary_if_supported(episode_id, correlation_id)
            .await;

        info!(correlation_id = %correlation_id, "Successfully synced episode {} to cache", episode_id);
        Ok(())
    }

    /// Best-effort mirror of an episode's semantic summary from durable storage to cache.
    async fn sync_episode_summary_if_supported(&self, episode_id: Uuid, correlation_id: Uuid) {
        if !(self.turso.supports_episode_summaries() && self.redb.supports_episode_summaries()) {
            return;
        }
        let Ok(Ok(Some(summary))) = timeout(
            SYNC_EPISODE_TIMEOUT,
            self.turso.get_episode_summary(episode_id),
        )
        .await
        else {
            return;
        };
        if let Err(e) = timeout(
            SYNC_EPISODE_TIMEOUT,
            self.redb.store_episode_summary(&summary),
        )
        .await
        {
            debug!(
                correlation_id = %correlation_id,
                episode_id = %episode_id,
                "Timed out syncing episode summary to cache: {e}"
            );
        }
    }

    /// Sync all episodes modified since the recorded watermark.
    ///
    /// # Arguments
    ///
    /// * `since` - Initial watermark, used only when this destination has no
    ///   checkpoint yet. Once a checkpoint exists, syncing resumes from it so
    ///   no modification is skipped.
    ///
    /// # Errors
    ///
    /// Returns error if a page query fails or times out.
    pub async fn sync_all_recent_episodes(&self, since: DateTime<Utc>) -> Result<SyncStats> {
        self.sync_all_recent_episodes_with_mode(since, SyncMode::Incremental)
            .await
    }

    /// Rebuild this destination's cache from the requested baseline.
    ///
    /// Equivalent to [`Self::sync_all_recent_episodes_with_mode`] with
    /// [`SyncMode::Rebuild`]: the destination's checkpoints are ignored, so an
    /// empty or damaged cache is refilled from `since` instead of inheriting
    /// progress it never made. Shorthand for the operator-facing
    /// "replacement cache" path.
    ///
    /// # Errors
    ///
    /// Returns error if a page query fails or times out.
    pub async fn rebuild_cache(&self, since: DateTime<Utc>) -> Result<SyncStats> {
        self.sync_all_recent_episodes_with_mode(since, SyncMode::Rebuild)
            .await
    }

    /// Sync all episodes modified since the mode's starting watermark.
    ///
    /// Pages through the source with a bounded keyset scan ordered by
    /// `(modified_at, episode_id)`. The checkpoint of this synchronizer's
    /// [`SyncDestination`](crate::sync::SyncDestination) advances only after a
    /// whole page is written successfully: a query error returns with the prior
    /// checkpoint intact, and a per-episode store error stops the loop before
    /// the failed page so a later run retries it.
    ///
    /// # Arguments
    ///
    /// * `since` - Baseline watermark, used when this destination has no
    ///   checkpoint yet, and always for [`SyncMode::Rebuild`].
    /// * `mode` - Whether to resume from the destination's checkpoints or to
    ///   rescan from `since`.
    ///
    /// # Returns
    ///
    /// Statistics about the sync operation (episodes synced, errors)
    ///
    /// # Errors
    ///
    /// Returns error if a page query fails or times out.
    pub async fn sync_all_recent_episodes_with_mode(
        &self,
        since: DateTime<Utc>,
        mode: SyncMode,
    ) -> Result<SyncStats> {
        let correlation_id = Uuid::new_v4();
        let page_size = self.page_size;
        let batch_size = self.batch_size;

        // Resume from this destination's checkpoint when it has one; `since` is
        // only the entry point for a bootstrap or an explicit rebuild.
        let mut watermark = self.resolve_start_watermark(since, mode).await?;
        let mut cursor: Option<(DateTime<Utc>, Uuid)> = None;
        let mut stats = SyncStats::default();

        info!(
            correlation_id = %correlation_id,
            destination = %self.destination,
            "Syncing episodes modified since {}",
            watermark
        );

        loop {
            let mut page = match timeout(
                SYNC_ALL_TIMEOUT,
                self.turso
                    .query_episodes_modified_since(watermark, cursor, Some(page_size)),
            )
            .await
            {
                Ok(Ok(page)) => page,
                Ok(Err(e)) => {
                    return Err(Error::Storage(format!("Error querying episodes: {e}")));
                }
                Err(_) => {
                    return Err(Error::Storage(format!(
                        "Timeout querying episodes after {SYNC_ALL_TIMEOUT:?}"
                    )));
                }
            };

            // Defensive normalisation: drop anything at or before the cursor and
            // order by the keyset so the page bound and the new watermark are
            // computed on the same, unambiguous order.
            if let Some((cursor_at, cursor_id)) = cursor {
                page.retain(|(episode, modified_at)| {
                    (*modified_at, episode.episode_id) > (cursor_at, cursor_id)
                });
            }
            page.sort_by_key(|a| (a.1, a.0.episode_id));

            let Some(next_cursor) = page
                .last()
                .map(|(episode, modified_at)| (*modified_at, episode.episode_id))
            else {
                break;
            };

            let page_len = page.len();
            let mut page_errors = 0usize;

            // Chunk page into batches for efficient write transaction usage
            for chunk in page.chunks(batch_size) {
                let episodes_chunk: Vec<_> = chunk.iter().map(|(ep, _)| ep.clone()).collect();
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
                            e, chunk.len()
                        );
                        true
                    }
                    Err(_) => {
                        debug!(
                            correlation_id = %correlation_id,
                            "Batch store timed out after {:?}, falling back to per-item sync for chunk of size {}",
                            SYNC_EPISODE_TIMEOUT, chunk.len()
                        );
                        true
                    }
                };

                if needs_fallback {
                    self.sync_chunk_fallback(chunk, correlation_id, &mut stats, &mut page_errors)
                        .await;
                }
                for (ep, _) in chunk {
                    self.sync_episode_summary_if_supported(ep.episode_id, correlation_id)
                        .await;
                }
            }

            if page_errors > 0 {
                // Do not advance past a page that was not fully written: the
                // next run resumes from the previous watermark and retries it.
                error!(
                    correlation_id = %correlation_id,
                    "Page from {} had {} errors; watermark stays at {}",
                    watermark, page_errors, watermark
                );
                break;
            }

            watermark = next_cursor.0;
            cursor = Some(next_cursor);
            self.persist_watermark(next_cursor.0).await?;

            if page_len < page_size {
                break;
            }
        }

        // Update sync state
        self.update_sync_state(stats.episodes_synced, stats.errors)
            .await;

        info!(
            correlation_id = %correlation_id,
            "Sync complete: {} episodes synced, {} errors, watermark at {}",
            stats.episodes_synced, stats.errors, watermark
        );

        Ok(stats)
    }
}
