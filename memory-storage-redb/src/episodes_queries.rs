//! Episode query operations for redb cache

use crate::{EPISODE_REVISIONS_TABLE, EPISODES_TABLE, RedbStorage};
use chrono::{DateTime, Utc};
use do_memory_core::{Episode, Error, Result, apply_query_limit};
use redb::{ReadableDatabase, ReadableTable, TableError};
use std::collections::HashMap;
use std::sync::Arc;
use tracing::{debug, info};
use uuid::Uuid;

/// Read the `episode id -> revision (ms since epoch)` watermarks in one visit.
///
/// The revisions table may be absent in a cache written by an older binary;
/// treat that as "no watermark recorded", which keeps the read additive: the
/// caller falls back to the episode's own `start_time`.
fn read_episode_revisions(read_txn: &redb::ReadTransaction) -> Result<HashMap<String, i64>> {
    let mut revisions: HashMap<String, i64> = HashMap::new();
    match read_txn.open_table(EPISODE_REVISIONS_TABLE) {
        Ok(table) => {
            for entry in table.iter().map_err(|e| {
                Error::Storage(format!("Failed to iterate episode revisions: {}", e))
            })? {
                let (key, value) = entry.map_err(|e| {
                    Error::Storage(format!("Failed to read episode revision: {}", e))
                })?;
                revisions.insert(key.value().to_string(), value.value());
            }
        }
        Err(TableError::TableDoesNotExist(_)) => {}
        Err(e) => {
            return Err(Error::Storage(format!(
                "Failed to open episode revisions table: {}",
                e
            )));
        }
    }
    Ok(revisions)
}

/// The `modified_at` of the row stored under `key`.
///
/// It comes from the revision side table; a row cached before that table
/// existed falls back to its own `start_time`.
fn modified_at_of(key: &str, episode: &Episode, revisions: &HashMap<String, i64>) -> DateTime<Utc> {
    revisions
        .get(key)
        .and_then(|ms| DateTime::from_timestamp_millis(*ms))
        .unwrap_or(episode.start_time)
}

impl RedbStorage {
    /// Query episodes modified since a given timestamp
    ///
    /// Returns all episodes where start_time >= the given timestamp.
    /// This is used for incremental synchronization.
    ///
    /// Note: This scans all episodes in the cache and filters by timestamp,
    /// which may be slow for large datasets. Consider using Turso for
    /// efficient timestamp-based queries.
    ///
    /// # Arguments
    ///
    /// * `since` - Timestamp to query from
    /// * `limit` - Maximum number of episodes to return (default: 100, max: 1000)
    pub async fn query_episodes_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        // Apply limit with defaults and bounds
        let effective_limit = apply_query_limit(limit);
        debug!(
            "Querying episodes since {} from cache (limit: {})",
            since, effective_limit
        );
        let db = Arc::clone(&self.db);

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

            for result in iter {
                // Check if we've hit the limit
                if episodes.len() >= effective_limit {
                    break;
                }

                let (_, bytes_guard) = result
                    .map_err(|e| Error::Storage(format!("Failed to read episode entry: {}", e)))?;

                let episode: Episode = postcard::from_bytes(bytes_guard.value())
                    .map_err(|e| Error::Storage(format!("Failed to deserialize episode: {}", e)))?;

                // Filter by timestamp
                if episode.start_time >= since {
                    episodes.push(episode);
                }
            }

            // Sort by start_time descending (most recent first)
            episodes.sort_by_key(|b| std::cmp::Reverse(b.start_time));

            // Apply limit after sorting (in case we collected more than limit during filtering)
            episodes.truncate(effective_limit);

            info!(
                "Found {} episodes since {} in cache (limit: {})",
                episodes.len(),
                since,
                effective_limit
            );
            Ok(episodes)
        })
        .await
        .map_err(|e| Error::Storage(format!("Task join error: {}", e)))?
    }

    /// Query episodes modified at or after a watermark using keyset pagination.
    ///
    /// Orders by `(modified_at, episode_id)` ascending. `modified_at` comes
    /// from the `episode_revisions` side table; rows cached before that table
    /// existed fall back to `start_time`. When `cursor` is supplied the result
    /// resumes strictly after that tuple, so episodes sharing a timestamp are
    /// neither skipped nor duplicated.
    ///
    /// # Arguments
    ///
    /// * `since` - Inclusive modification watermark
    /// * `cursor` - Last `(modified_at, episode_id)` of the previous page
    /// * `limit` - Maximum number of episodes to return (default: 100, max: 1000)
    pub async fn query_episodes_modified_since(
        &self,
        since: DateTime<Utc>,
        cursor: Option<(DateTime<Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<(Episode, DateTime<Utc>)>> {
        // Apply limit with defaults and bounds
        let effective_limit = apply_query_limit(limit);
        debug!(
            "Querying episodes modified since {} from cache (limit: {}, cursor: {:?})",
            since, effective_limit, cursor
        );
        let db = Arc::clone(&self.db);

        tokio::task::spawn_blocking(move || {
            let read_txn = db
                .begin_read()
                .map_err(|e| Error::Storage(format!("Failed to begin read transaction: {}", e)))?;

            // The revisions table may be absent in a cache written by an older
            // binary; read_episode_revisions treats that as "no watermark
            // recorded", which keeps the read additive.
            let revisions = read_episode_revisions(&read_txn)?;

            let episodes_table = read_txn
                .open_table(EPISODES_TABLE)
                .map_err(|e| Error::Storage(format!("Failed to open episodes table: {}", e)))?;

            let mut episodes: Vec<(Episode, DateTime<Utc>)> = Vec::new();
            for result in episodes_table
                .iter()
                .map_err(|e| Error::Storage(format!("Failed to iterate episodes: {}", e)))?
            {
                let (key, bytes_guard) = result
                    .map_err(|e| Error::Storage(format!("Failed to read episode entry: {}", e)))?;

                let episode: Episode = postcard::from_bytes(bytes_guard.value())
                    .map_err(|e| Error::Storage(format!("Failed to deserialize episode: {}", e)))?;
                #[cfg(test)]
                crate::count_episode_decode();

                let modified_at = modified_at_of(key.value(), &episode, &revisions);

                if modified_at < since {
                    continue;
                }
                if let Some((cursor_at, cursor_id)) = cursor {
                    if (modified_at, episode.episode_id) <= (cursor_at, cursor_id) {
                        continue;
                    }
                }

                episodes.push((episode, modified_at));
            }

            episodes.sort_by_key(|a| (a.1, a.0.episode_id));
            episodes.truncate(effective_limit);

            info!(
                "Found {} episodes modified since {} in cache (limit: {})",
                episodes.len(),
                since,
                effective_limit
            );
            Ok(episodes)
        })
        .await
        .map_err(|e| Error::Storage(format!("Task join error: {}", e)))?
    }

    /// Read every cached episode in one pass, ordered ascending by
    /// `(modified_at, episode_id)`.
    ///
    /// One read transaction, one visit per table: the revision watermarks are
    /// collected, then each episode row is decoded exactly once and paired with
    /// its watermark (a row without a revision entry falls back to
    /// `start_time`, exactly like [`Self::query_episodes_modified_since`]).
    ///
    /// This is the read a whole-store copy needs. Paging a store of `n`
    /// episodes re-reads and re-decodes the whole table once per page, so a
    /// 100k-episode cache paid ~10.1M decodes for a backup that needs 100k
    /// (issue #1386).
    ///
    /// Rows are never skipped: a row that cannot be read or decoded fails the
    /// scan, because an archive missing an episode is worse than no archive.
    ///
    /// # Errors
    ///
    /// Returns error if the read transaction, a table, or a row cannot be read,
    /// or if a row cannot be decoded.
    pub async fn scan_all_episodes(&self) -> Result<Vec<Episode>> {
        debug!("Scanning every cached episode in one pass");
        let db = Arc::clone(&self.db);

        tokio::task::spawn_blocking(move || {
            let read_txn = db
                .begin_read()
                .map_err(|e| Error::Storage(format!("Failed to begin read transaction: {}", e)))?;

            let revisions = read_episode_revisions(&read_txn)?;

            let episodes_table = read_txn
                .open_table(EPISODES_TABLE)
                .map_err(|e| Error::Storage(format!("Failed to open episodes table: {}", e)))?;

            let mut scanned: Vec<(Episode, DateTime<Utc>)> = Vec::new();
            for result in episodes_table
                .iter()
                .map_err(|e| Error::Storage(format!("Failed to iterate episodes: {}", e)))?
            {
                let (key, bytes_guard) = result
                    .map_err(|e| Error::Storage(format!("Failed to read episode entry: {}", e)))?;

                let episode: Episode = postcard::from_bytes(bytes_guard.value())
                    .map_err(|e| Error::Storage(format!("Failed to deserialize episode: {}", e)))?;
                #[cfg(test)]
                crate::count_episode_decode();

                let modified_at = modified_at_of(key.value(), &episode, &revisions);
                scanned.push((episode, modified_at));
            }

            scanned.sort_by_key(|a| (a.1, a.0.episode_id));
            let episodes: Vec<Episode> = scanned
                .into_iter()
                .map(|(episode, _modified_at)| episode)
                .collect();

            info!("Scanned {} episodes in one pass", episodes.len());
            Ok(episodes)
        })
        .await
        .map_err(|e| Error::Storage(format!("Task join error: {}", e)))?
    }

    /// Query episodes by metadata key-value pair
    ///
    /// This method searches through all episodes and returns those whose metadata
    /// contains the specified key-value pair. This is less efficient than
    /// timestamp-based queries but necessary for metadata-based searches.
    ///
    /// # Arguments
    ///
    /// * `key` - Metadata key to search for
    /// * `value` - Metadata value to match
    /// * `limit` - Maximum number of episodes to return (default: 100, max: 1000)
    ///
    /// # Returns
    ///
    /// Vector of episodes matching the metadata criteria
    pub async fn query_episodes_by_metadata(
        &self,
        key: &str,
        value: &str,
        limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        // Apply limit with defaults and bounds
        let effective_limit = apply_query_limit(limit);
        debug!(
            "Querying episodes by metadata: {} = {} (limit: {})",
            key, value, effective_limit
        );
        let db = Arc::clone(&self.db);
        let key_str = key.to_string();
        let value_str = value.to_string();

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

            for result in iter {
                // Check if we've hit the limit
                if episodes.len() >= effective_limit {
                    break;
                }

                let (_, bytes_guard) = result
                    .map_err(|e| Error::Storage(format!("Failed to read episode entry: {}", e)))?;

                let episode: Episode = postcard::from_bytes(bytes_guard.value())
                    .map_err(|e| Error::Storage(format!("Failed to deserialize episode: {}", e)))?;

                // Check if metadata contains the key-value pair
                if let Some(metadata_value) = episode.metadata.get(key_str.as_str()) {
                    if metadata_value == value_str.as_str() {
                        episodes.push(episode);
                    }
                }
            }

            // Sort by start_time descending (most recent first)
            episodes.sort_by_key(|b| std::cmp::Reverse(b.start_time));

            // Apply limit after sorting
            episodes.truncate(effective_limit);

            info!(
                "Found {} episodes with metadata {} = {} in cache (limit: {})",
                episodes.len(),
                key_str,
                value_str,
                effective_limit
            );
            Ok(episodes)
        })
        .await
        .map_err(|e| Error::Storage(format!("Task join error: {}", e)))?
    }
}

#[cfg(test)]
#[path = "episodes_queries_tests.rs"]
mod episodes_queries_tests;
