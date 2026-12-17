//! Episode storage operations for redb cache

use crate::{
    EPISODE_REVISIONS_TABLE, EPISODES_TABLE, METADATA_TABLE, REVISION_SEQ_KEY, RedbStorage,
    SUMMARIES_TABLE,
};
use chrono::Utc;
use do_memory_core::episode::{CleanupResult, EpisodeRetentionPolicy};
use do_memory_core::{Episode, Error, Result};
use redb::{ReadableDatabase, ReadableTable};
use std::sync::Arc;
use std::time::Instant;
use tracing::{debug, info};
use uuid::Uuid;

/// Allocate a strictly-increasing modification watermark for the cache.
///
/// The value is `max(now_ms, previous + 1)`, so a later write can never sort
/// before an already-scanned cursor and be skipped. redb serialises write
/// transactions, so the read-modify-write is race-free.
pub(crate) fn allocate_revision_seq(
    write_txn: &redb::WriteTransaction,
    now_ms: i64,
) -> Result<i64> {
    let mut metadata = write_txn
        .open_table(METADATA_TABLE)
        .map_err(|e| Error::Storage(format!("Failed to open metadata table: {}", e)))?;

    let stored = metadata
        .get(REVISION_SEQ_KEY)
        .map_err(|e| Error::Storage(format!("Failed to read revision sequence: {}", e)))?
        .and_then(|guard| std::str::from_utf8(guard.value()).ok()?.parse::<i64>().ok())
        .unwrap_or(0);

    let seq = now_ms.max(stored + 1);
    metadata
        .insert(REVISION_SEQ_KEY, seq.to_string().as_bytes())
        .map_err(|e| Error::Storage(format!("Failed to update revision sequence: {}", e)))?;
    Ok(seq)
}

/// Query options for episodes
#[derive(Debug, Clone, Default)]
pub struct RedbQuery {
    pub limit: Option<usize>,
}

impl RedbStorage {
    /// Store an episode in cache
    pub async fn store_episode(&self, episode: &Episode) -> Result<()> {
        debug!("Storing episode in cache: {}", episode.episode_id);
        let db = Arc::clone(&self.db);
        let episode_id = episode.episode_id.to_string();
        let episode_bytes = postcard::to_allocvec(episode)
            .map_err(|e| Error::Storage(format!("Failed to serialize episode: {}", e)))?;

        let byte_size = episode_bytes.len();

        tokio::task::spawn_blocking(move || {
            let write_txn = db
                .begin_write()
                .map_err(|e| Error::Storage(format!("Failed to begin write transaction: {}", e)))?;

            {
                let mut table = write_txn
                    .open_table(EPISODES_TABLE)
                    .map_err(|e| Error::Storage(format!("Failed to open episodes table: {}", e)))?;

                table
                    .insert(episode_id.as_str(), episode_bytes.as_slice())
                    .map_err(|e| Error::Storage(format!("Failed to insert episode: {}", e)))?;
            }

            {
                let seq = allocate_revision_seq(&write_txn, chrono::Utc::now().timestamp_millis())?;
                let mut revisions = write_txn.open_table(EPISODE_REVISIONS_TABLE).map_err(|e| {
                    Error::Storage(format!("Failed to open episode revisions table: {}", e))
                })?;

                revisions.insert(episode_id.as_str(), seq).map_err(|e| {
                    Error::Storage(format!("Failed to record episode revision: {}", e))
                })?;
            }

            write_txn
                .commit()
                .map_err(|e| Error::Storage(format!("Failed to commit transaction: {}", e)))?;

            Ok::<(), Error>(())
        })
        .await
        .map_err(|e| Error::Storage(format!("Task join error: {}", e)))??;

        // Record cache miss (new item being added)
        self.cache
            .record_access(episode.episode_id, false, Some(byte_size))
            .await;

        info!("Successfully cached episode: {}", episode.episode_id);
        Ok(())
    }

    /// Store a batch of episodes in cache in a single write transaction
    pub async fn store_episodes_batch(&self, episodes: &[Episode]) -> Result<()> {
        if episodes.is_empty() {
            return Ok(());
        }

        debug!("Storing {} episodes in cache in a batch", episodes.len());
        let db = Arc::clone(&self.db);

        // Track metadata needed for cache recording
        let mut cache_entries = Vec::with_capacity(episodes.len());
        // Items to move into the blocking task for database insertion
        let mut db_items = Vec::with_capacity(episodes.len());

        for episode in episodes {
            let episode_id = episode.episode_id;
            let episode_id_str = episode_id.to_string();
            let episode_bytes = postcard::to_allocvec(episode).map_err(|e| {
                Error::Storage(format!("Failed to serialize episode {}: {}", episode_id, e))
            })?;
            let byte_size = episode_bytes.len();

            cache_entries.push((episode_id, byte_size));
            db_items.push((episode_id_str, episode_bytes));
        }

        tokio::task::spawn_blocking(move || {
            let write_txn = db
                .begin_write()
                .map_err(|e| Error::Storage(format!("Failed to begin write transaction: {}", e)))?;

            {
                let mut table = write_txn
                    .open_table(EPISODES_TABLE)
                    .map_err(|e| Error::Storage(format!("Failed to open episodes table: {}", e)))?;

                let mut revisions = write_txn.open_table(EPISODE_REVISIONS_TABLE).map_err(|e| {
                    Error::Storage(format!("Failed to open episode revisions table: {}", e))
                })?;

                for (episode_id_str, episode_bytes) in &db_items {
                    table
                        .insert(episode_id_str.as_str(), episode_bytes.as_slice())
                        .map_err(|e| {
                            Error::Storage(format!(
                                "Failed to insert episode {}: {}",
                                episode_id_str, e
                            ))
                        })?;

                    // Allocated per item, not once per chunk: the cache derives
                    // `modified_at` from this sequence, so a shared revision
                    // would make every episode in the batch tie and reorder by
                    // episode id instead of write order.
                    let seq =
                        allocate_revision_seq(&write_txn, chrono::Utc::now().timestamp_millis())?;

                    revisions
                        .insert(episode_id_str.as_str(), seq)
                        .map_err(|e| {
                            Error::Storage(format!(
                                "Failed to record episode revision {}: {}",
                                episode_id_str, e
                            ))
                        })?;
                }
            }

            write_txn
                .commit()
                .map_err(|e| Error::Storage(format!("Failed to commit transaction: {}", e)))?;

            Ok::<(), Error>(())
        })
        .await
        .map_err(|e| Error::Storage(format!("Task join error: {}", e)))??;

        // Record cache tracking for all stored episodes
        for (episode_id, byte_size) in cache_entries {
            self.cache
                .record_access(episode_id, false, Some(byte_size))
                .await;
        }

        info!("Successfully cached batch of {} episodes", episodes.len());
        Ok(())
    }

    /// Retrieve an episode from cache
    pub async fn get_episode(&self, episode_id: Uuid) -> Result<Option<Episode>> {
        debug!("Retrieving episode from cache: {}", episode_id);
        let db = Arc::clone(&self.db);
        let episode_id_str = episode_id.to_string();

        let result = tokio::task::spawn_blocking(move || {
            let read_txn = db
                .begin_read()
                .map_err(|e| Error::Storage(format!("Failed to begin read transaction: {}", e)))?;

            let table = read_txn
                .open_table(EPISODES_TABLE)
                .map_err(|e| Error::Storage(format!("Failed to open episodes table: {}", e)))?;

            match table
                .get(episode_id_str.as_str())
                .map_err(|e| Error::Storage(format!("Failed to get episode: {}", e)))?
            {
                Some(bytes_guard) => {
                    let _bytes = bytes_guard.value();
                    let episode: Episode =
                        postcard::from_bytes(bytes_guard.value()).map_err(|e| {
                            Error::Storage(format!("Failed to deserialize episode: {}", e))
                        })?;
                    Ok::<Option<Episode>, Error>(Some(episode))
                }
                None => Ok::<Option<Episode>, Error>(None),
            }
        })
        .await
        .map_err(|e| Error::Storage(format!("Task join error: {}", e)))??;

        // Record cache access (hit if found, miss if not)
        // Only track hits in the cache - misses should not add entries
        if let Some(episode) = &result {
            let episode_bytes = postcard::to_allocvec(episode)
                .map_err(|e| Error::Storage(format!("Failed to serialize episode: {}", e)))?;
            self.cache
                .record_access(episode_id, true, Some(episode_bytes.len()))
                .await;
        }

        Ok(result)
    }

    /// Get all episodes from cache (with optional limit)
    pub async fn get_all_episodes(&self, query: &RedbQuery) -> Result<Vec<Episode>> {
        debug!("Retrieving all episodes from cache");
        let db = Arc::clone(&self.db);
        let limit = query.limit;

        tokio::task::spawn_blocking(move || {
            let read_txn = db
                .begin_read()
                .map_err(|e| Error::Storage(format!("Failed to begin read transaction: {}", e)))?;

            let table = read_txn
                .open_table(EPISODES_TABLE)
                .map_err(|e| Error::Storage(format!("Failed to open episodes table: {}", e)))?;

            let mut episodes = Vec::new();
            let iter = table
                .iter()
                .map_err(|e| Error::Storage(format!("Failed to iterate episodes: {}", e)))?;

            for (count, result) in iter.enumerate() {
                if let Some(max) = limit {
                    if count >= max {
                        break;
                    }
                }

                let (_, bytes_guard) = result
                    .map_err(|e| Error::Storage(format!("Failed to read episode entry: {}", e)))?;

                let episode: Episode = postcard::from_bytes(bytes_guard.value())
                    .map_err(|e| Error::Storage(format!("Failed to deserialize episode: {}", e)))?;

                episodes.push(episode);
            }

            Ok(episodes)
        })
        .await
        .map_err(|e| Error::Storage(format!("Task join error: {}", e)))?
    }

    /// Delete an episode from cache
    ///
    /// The episode row, its revision, its summary, every relationship where it is
    /// an endpoint, its episode↔pattern links and its vectors are removed in ONE
    /// write transaction (issue #1382). Either all of them go or none does, so the
    /// cache can never serve an edge or a vector whose episode is gone.
    ///
    /// # Errors
    ///
    /// Returns the cache's own error when a table cannot be opened, read or
    /// written. A failed removal is reported instead of being dropped: the
    /// episode's rows may then be gone while a reference survives, and replaying
    /// the deletion finishes the cleanup.
    pub async fn delete_episode(&self, episode_id: Uuid) -> Result<()> {
        debug!("Deleting episode from cache: {}", episode_id);
        let db = Arc::clone(&self.db);
        let episode_id_str = episode_id.to_string();

        tokio::task::spawn_blocking(move || {
            let write_txn = db
                .begin_write()
                .map_err(|e| Error::Storage(format!("Failed to begin write transaction: {}", e)))?;

            {
                let mut table = write_txn
                    .open_table(EPISODES_TABLE)
                    .map_err(|e| Error::Storage(format!("Failed to open episodes table: {}", e)))?;

                table
                    .remove(episode_id_str.as_str())
                    .map_err(|e| Error::Storage(format!("Failed to delete episode: {}", e)))?;
            }

            {
                let mut revisions = write_txn.open_table(EPISODE_REVISIONS_TABLE).map_err(|e| {
                    Error::Storage(format!("Failed to open episode revisions table: {}", e))
                })?;

                revisions.remove(episode_id_str.as_str()).map_err(|e| {
                    Error::Storage(format!("Failed to remove episode revision: {}", e))
                })?;
            }

            {
                let mut summaries = write_txn.open_table(SUMMARIES_TABLE).map_err(|e| {
                    Error::Storage(format!("Failed to open summaries table: {}", e))
                })?;
                summaries.remove(episode_id_str.as_str()).map_err(|e| {
                    Error::Storage(format!("Failed to remove episode summary: {}", e))
                })?;
            }

            // Relationships, pattern links and vectors live in tables keyed by
            // their own id, so nothing cascades: they are removed here, in the
            // same transaction as the episode row.
            crate::episode_references::remove_episode_references(&write_txn, episode_id)?;

            write_txn
                .commit()
                .map_err(|e| Error::Storage(format!("Failed to commit transaction: {}", e)))?;

            Ok::<(), Error>(())
        })
        .await
        .map_err(|e| Error::Storage(format!("Task join error: {}", e)))??;

        // Remove from cache tracking
        self.cache.remove(episode_id).await;

        info!("Deleted episode from cache: {}", episode_id);
        Ok(())
    }

    /// Count episodes that `policy` would delete without mutating storage.
    pub async fn count_cleanup_candidates(&self, policy: &EpisodeRetentionPolicy) -> Result<usize> {
        let episodes = self.get_all_episodes(&RedbQuery::default()).await?;
        policy.count_candidates(&episodes, Utc::now())
    }

    /// Clean up expired or low-value episodes according to `policy` (WG-075).
    ///
    /// `delete_episode` already reclaims the episode's relationships, pattern
    /// links, vectors and summary in one transaction, so retention no longer
    /// repeats a partial version of that cleanup (issue #1382): an incomplete
    /// delete is reported and retried instead of being counted.
    pub async fn cleanup_episodes(&self, policy: &EpisodeRetentionPolicy) -> Result<CleanupResult> {
        let started = Instant::now();
        let episodes = self.get_all_episodes(&RedbQuery::default()).await?;
        let (mut result, to_delete) = policy.plan_cleanup(&episodes, Utc::now())?;

        for id in to_delete {
            match self.delete_episode(id).await {
                Ok(()) => result.add_deleted(id),
                Err(e) => result.add_error(format!("{id}: {e}")),
            }
        }

        result.duration_ms = started.elapsed().as_millis() as u64;
        Ok(result)
    }
}
