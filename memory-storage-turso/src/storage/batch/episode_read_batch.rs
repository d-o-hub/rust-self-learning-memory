//! Batch episode reads (issue #1419).
//!
//! Split out of `query_batch.rs` to keep both files inside the size ceiling;
//! `get_episodes_batch` shares `EPISODE_SELECT_COLUMNS` with the other episode
//! reads and hydrates normalized tags for the whole batch in one lookup.

use super::super::episodes::raw_query::EPISODE_SELECT_COLUMNS;
use super::super::episodes::row_to_episode;
use crate::TursoStorage;
use do_memory_core::{Episode, Error, Result};
use tracing::{debug, info};
use uuid::Uuid;

impl TursoStorage {
    /// Retrieve multiple episodes by IDs efficiently
    ///
    /// Uses a single query with IN clause for efficient batch retrieval.
    ///
    /// # Arguments
    ///
    /// * `ids` - Slice of episode UUIDs to retrieve
    ///
    /// # Returns
    ///
    /// Vector of optional episodes (None if episode not found)
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use do_memory_storage_turso::TursoStorage;
    /// # use uuid::Uuid;
    /// # async fn example() -> anyhow::Result<()> {
    /// let storage = TursoStorage::new("file:test.db", "").await?;
    ///
    /// let ids = vec![Uuid::new_v4(), Uuid::new_v4()];
    /// let episodes = storage.get_episodes_batch(&ids).await?;
    ///
    /// for episode in episodes {
    ///     if let Some(ep) = episode {
    ///         println!("Found episode: {}", ep.episode_id);
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub async fn get_episodes_batch(&self, ids: &[Uuid]) -> Result<Vec<Option<Episode>>> {
        if ids.is_empty() {
            debug!("Empty IDs batch received for episode retrieval");
            return Ok(Vec::new());
        }

        debug!("Retrieving episodes batch: {} items", ids.len());
        self.with_connection(async |conn| {
            // Build the IN clause with placeholders
            let placeholders: Vec<String> = ids.iter().map(|_| "?".to_string()).collect();
            let sql = format!(
                "SELECT {} FROM episodes WHERE episode_id IN ({})",
                EPISODE_SELECT_COLUMNS,
                placeholders.join(", ")
            );

            // Convert UUIDs to strings for the query
            let params: Vec<libsql::Value> = ids
                .iter()
                .map(|id| libsql::Value::Text(id.to_string()))
                .collect();

            let mut rows = conn
                .query(&sql, libsql::params_from_iter(params))
                .await
                .map_err(|e| Error::Storage(format!("Failed to query episodes batch: {}", e)))?;

            // Create a map of episode_id -> Episode for efficient lookup
            let mut episode_map = std::collections::HashMap::new();
            while let Some(row) = rows
                .next()
                .await
                .map_err(|e| Error::Storage(format!("Failed to fetch episode row: {}", e)))?
            {
                let episode = row_to_episode(&row)?;
                episode_map.insert(episode.episode_id, episode);
            }

            // Hydrate normalized tags in one bounded lookup; a decode-only read
            // would report no tags at all (issue #1419).
            let mut found: Vec<Episode> = episode_map.into_values().collect();
            crate::storage::tag_operations::hydrate_episode_tags(conn, &mut found).await?;
            let episode_map: std::collections::HashMap<Uuid, Episode> = found
                .into_iter()
                .map(|episode| (episode.episode_id, episode))
                .collect();

            // Return episodes in the same order as the input IDs
            let result: Vec<Option<Episode>> =
                ids.iter().map(|id| episode_map.get(id).cloned()).collect();

            info!(
                "Retrieved {} of {} requested episodes",
                result.iter().filter(|e| e.is_some()).count(),
                ids.len()
            );
            Ok(result)
        })
        .await
    }
}
