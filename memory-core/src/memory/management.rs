//! Episode management operations
//!
//! This module provides episode lifecycle management operations including
//! deletion and archival functionality.

use crate::error::{Error, Result};
use chrono::Utc;
use std::sync::Arc;
use tracing::{debug, info, warn};
use uuid::Uuid;

use super::SelfLearningMemory;

impl SelfLearningMemory {
    /// Delete a pattern permanently from every storage backend.
    ///
    /// Removes the pattern from the durable backend, the cache layer (when it is
    /// a distinct backend), and the in-memory fallback, then invalidates the
    /// derived ranking weights so no learned boost outlives the record.
    ///
    /// Historical episodes that still list the pattern ID in
    /// [`Episode::patterns`](crate::Episode) are left untouched; lookups such as
    /// [`Self::get_episode_patterns`] omit dangling IDs.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] if a backend fails to delete. Deletion is
    /// idempotent, so the caller can retry a failed attempt.
    pub async fn delete_pattern(&self, pattern_id: crate::episode::PatternId) -> Result<()> {
        debug!("Deleting pattern: {}", pattern_id);

        if let Some(turso) = &self.turso_storage {
            turso.delete_pattern(pattern_id).await?;
        }

        if let Some(cache) = &self.cache_storage {
            let same_backend = self
                .turso_storage
                .as_ref()
                .is_some_and(|turso| Arc::ptr_eq(turso, cache));
            if !same_backend {
                cache.delete_pattern(pattern_id).await?;
            }
        }

        {
            let mut patterns = self.patterns_fallback.write().await;
            patterns.remove(&pattern_id);
        }

        self.ranking_index
            .write()
            .await
            .replace_with(super::attribution::RankingIndex::default());
        self.ranking_loaded
            .store(false, std::sync::atomic::Ordering::Release);

        info!("Successfully deleted pattern: {}", pattern_id);
        Ok(())
    }

    /// Archive an episode by marking it as archived.
    ///
    /// This sets the `archived_at` timestamp in both the episode's metadata
    /// and the database, allowing episodes to be preserved rather than deleted.
    ///
    /// # Arguments
    ///
    /// * `episode_id` - UUID of the episode to archive
    ///
    /// # Returns
    ///
    /// `Ok(())` if archival succeeds, or an error if the operation fails.
    ///
    /// # Errors
    ///
    /// Returns `Error::NotFound` if the episode doesn't exist.
    /// Returns `Error::Storage` if the update fails in any storage backend.
    pub async fn archive_episode(&self, episode_id: Uuid) -> Result<()> {
        debug!("Archiving episode: {}", episode_id);

        // Get the episode first
        let episode = self.get_episode(episode_id).await?;

        // Set archived_at timestamp in metadata
        let archived_timestamp = Utc::now().timestamp();
        let mut episode = episode;
        episode
            .metadata
            .insert("archived_at".to_string(), archived_timestamp.to_string());

        // Update in-memory and every distinct backend tier; a tier that refused
        // the write is reported instead of being logged away (issue #1422).
        self.persist_episode(&episode, "archive").await?;

        info!("Successfully archived episode: {}", episode_id);
        Ok(())
    }

    /// Restore an archived episode by clearing the archived status.
    ///
    /// This removes the `archived_at` timestamp, making the episode
    /// active again for retrieval and analysis.
    ///
    /// # Arguments
    ///
    /// * `episode_id` - UUID of the episode to restore
    ///
    /// # Returns
    ///
    /// `Ok(())` if restoration succeeds, or an error if the operation fails.
    ///
    /// # Errors
    ///
    /// Returns `Error::NotFound` if the episode doesn't exist.
    /// Returns `Error::Storage` if the episode is not archived or update fails.
    pub async fn restore_episode(&self, episode_id: Uuid) -> Result<()> {
        debug!("Restoring episode: {}", episode_id);

        // Get the episode first
        let episode = self.get_episode(episode_id).await?;

        // Verify it's archived
        if !episode.metadata.contains_key("archived_at") {
            return Err(Error::Storage("Episode is not archived".to_string()));
        }

        // Remove archived_at from metadata
        let mut episode = episode;
        episode.metadata.remove("archived_at");

        self.persist_episode(&episode, "restore").await?;

        info!("Successfully restored episode: {}", episode_id);
        Ok(())
    }

    /// Update episode fields
    ///
    /// Updates specified fields of an episode. Only provided fields are updated.
    ///
    /// # Arguments
    ///
    /// * `episode_id` - Episode to update
    /// * `description` - Optional new task description
    /// * `metadata` - Optional metadata to merge with existing metadata
    ///
    /// # Returns
    ///
    /// `Ok(())` if update succeeds
    ///
    /// # Errors
    ///
    /// Returns `Error::NotFound` if episode doesn't exist
    /// Returns `Error::Storage` if update fails
    pub async fn update_episode(
        &self,
        episode_id: Uuid,
        description: Option<String>,
        metadata: Option<std::collections::HashMap<String, String>>,
    ) -> Result<()> {
        debug!("Updating episode: {}", episode_id);

        // Get the episode
        let mut episode = self.get_episode(episode_id).await?;

        // Track if any changes were made
        let mut changes_made = false;

        // Update description if provided
        if let Some(new_description) = description {
            if episode.task_description != new_description {
                episode.task_description = new_description;
                changes_made = true;
                debug!("Updated task description for episode: {}", episode_id);
            }
        }

        // Merge metadata if provided
        if let Some(new_metadata) = metadata {
            if !new_metadata.is_empty() {
                episode.metadata.extend(new_metadata);
                changes_made = true;
                debug!("Updated metadata for episode: {}", episode_id);
            }
        }

        if !changes_made {
            // A retried edit after a partially persisted one must re-apply the
            // write: the in-memory copy already holds the new value, so the
            // comparison above cannot see the tier that still disagrees
            // (issue #1422).
            if self.pending_repairs.read().await.contains(&episode_id) {
                debug!(
                    "Repairing the incompletely persisted edit of episode: {}",
                    episode_id
                );
                self.update_episode_in_storage(&episode).await?;
                info!("Repaired episode: {}", episode_id);
                return Ok(());
            }
            debug!("No changes to apply for episode: {}", episode_id);
            return Ok(());
        }

        // Update in all storage backends
        self.update_episode_in_storage(&episode).await?;

        info!("Successfully updated episode: {}", episode_id);
        Ok(())
    }

    /// Helper to update episode in all storage backends.
    ///
    /// Every distinct tier is written once (an aliased handle is not written
    /// twice), warm query results are invalidated once the change is visible
    /// (issue #1421), and a tier that refused the write is reported as
    /// [`Error::PartialWrite`] rather than logged away (issue #1422).
    pub(super) async fn update_episode_in_storage(&self, episode: &crate::Episode) -> Result<()> {
        self.persist_episode(episode, "update").await
    }

    /// Write the episode to every distinct tier, publishing the in-memory copy
    /// only once every tier accepted it.
    ///
    /// The pattern-link path uses this ordering because a published copy whose
    /// links did not persist would be a dangling reference after reopen
    /// (issue #1438). A distinct durable tier is written like the completion
    /// write itself (issue #967): accepted by the background queue when that is
    /// enabled, so a remote failure surfaces from `flush_durable_writes`.
    pub(super) async fn persist_episode_consistent(
        &self,
        episode: &crate::Episode,
        operation: &'static str,
    ) -> Result<()> {
        let mut failures = Vec::new();
        for (role, tier) in self.distinct_storage_tiers() {
            // An aliased handle (`storage`) is also the local tier, so it is
            // always written synchronously.
            let result = if role == "durable" {
                self.store_episode_durable(episode).await
            } else {
                tier.store_episode(episode).await
            };
            if let Err(e) = result {
                warn!(
                    backend = role,
                    episode_id = %episode.episode_id,
                    error = %e,
                    "Failed to persist episode"
                );
                failures.push((role, e.to_string()));
            }
        }

        if !failures.is_empty() {
            return Err(Error::PartialWrite {
                episode_id: episode.episode_id,
                operation,
                failures: crate::error::DeletionFailures::new(failures),
            });
        }

        {
            let mut episodes = self.episodes_fallback.write().await;
            episodes.insert(episode.episode_id, Arc::new(episode.clone()));
        }
        self.query_cache.invalidate_all();
        self.pending_repairs
            .write()
            .await
            .remove(&episode.episode_id);
        Ok(())
    }

    /// Write one episode to memory and every distinct backend tier.
    ///
    /// The in-memory copy is published first, so a partial write is visible to
    /// the rest of the process; the id is then remembered as needing repair so a
    /// retried edit re-applies the write instead of short-circuiting as a no-op.
    async fn persist_episode(
        &self,
        episode: &crate::Episode,
        operation: &'static str,
    ) -> Result<()> {
        let episode_id = episode.episode_id;

        {
            let mut episodes = self.episodes_fallback.write().await;
            episodes.insert(episode_id, Arc::new(episode.clone()));
        }

        let mut failures = Vec::new();
        for (role, tier) in self.distinct_storage_tiers() {
            if let Err(e) = tier.store_episode(episode).await {
                warn!(
                    backend = role,
                    episode_id = %episode_id,
                    error = %e,
                    "Failed to persist episode"
                );
                failures.push((role, e.to_string()));
            }
        }

        // The change is visible for this process, so warm results must not
        // outlive it - including a partially applied one (issue #1421).
        self.query_cache.invalidate_all();

        if failures.is_empty() {
            self.pending_repairs.write().await.remove(&episode_id);
            return Ok(());
        }

        self.pending_repairs.write().await.insert(episode_id);
        Err(Error::PartialWrite {
            episode_id,
            operation,
            failures: crate::error::DeletionFailures::new(failures),
        })
    }

    /// Update an episode directly with the episode struct.
    ///
    /// This is used internally for operations like adding checkpoints.
    /// Updates all storage backends.
    ///
    /// # Arguments
    ///
    /// * `episode` - The episode to update (will be stored with its episode_id)
    ///
    /// # Returns
    ///
    /// `Ok(())` if update succeeds
    ///
    /// # Errors
    ///
    /// Returns `Error::Storage` if update fails
    pub async fn update_episode_full(&self, episode: &crate::Episode) -> Result<()> {
        self.update_episode_in_storage(episode).await
    }

    /// Get all heuristics from memory.
    ///
    /// Returns all stored heuristics for use in handoff packs and recommendations.
    ///
    /// # Returns
    ///
    /// Vector of all heuristics
    pub async fn get_all_heuristics(&self) -> Result<Vec<crate::patterns::Heuristic>> {
        let heuristics = self.heuristics_fallback.read().await;
        Ok(heuristics.values().cloned().collect())
    }

    /// Search for patterns using multi-signal ranking.
    ///
    /// This is a simplified pattern search interface for checkpoint operations.
    ///
    /// # Arguments
    ///
    /// * `query` - Natural language query
    /// * `context` - Task context for filtering
    /// * `config` - Search configuration
    ///
    /// # Returns
    ///
    /// Vector of pattern search results ranked by relevance
    pub async fn search_patterns(
        &self,
        query: &str,
        context: &crate::types::TaskContext,
        config: super::pattern_search::SearchConfig,
    ) -> Result<Vec<super::pattern_search::PatternSearchResult>> {
        // Snapshot the live provider before the embedding awaits so the
        // management search path uses the runtime-activated provider rather
        // than the construction-time field (issue #1074).
        let semantic_service = self.live_semantic_service().await;
        let patterns = self.get_all_patterns().await?;
        super::pattern_search::search_patterns_semantic(
            query,
            patterns,
            context,
            semantic_service.as_ref(),
            config,
            10, // default limit
        )
        .await
    }

    /// Count episodes that `policy` would delete across configured storage and in-memory state.
    pub async fn count_cleanup_candidates(
        &self,
        policy: &crate::episode::EpisodeRetentionPolicy,
    ) -> Result<usize> {
        let episodes = self.get_all_episodes().await?;
        policy.count_candidates(&episodes, chrono::Utc::now())
    }

    /// Clean up episodes according to `policy` across durable storage, cache, and in-memory state (WG-075).
    pub async fn cleanup_episodes(
        &self,
        policy: &crate::episode::EpisodeRetentionPolicy,
    ) -> Result<crate::episode::CleanupResult> {
        let started = std::time::Instant::now();
        let episodes = self.get_all_episodes().await?;
        let (mut result, to_delete) = policy.plan_cleanup(&episodes, chrono::Utc::now())?;

        for id in to_delete {
            self.remove_cleaned_episode(id, &mut result).await;
        }

        result.duration_ms = started.elapsed().as_millis() as u64;
        Ok(result)
    }

    /// One retention delete, routed through the same path as a manual deletion.
    ///
    /// Retention used to run its own weaker cleanup after `delete_episode`: it
    /// deleted the embedding under a bare id key (which never matched a stored
    /// vector), discarded both embedding errors, and skipped the spatiotemporal
    /// index whenever `try_write` lost the race. `delete_episode` now owns the
    /// whole deletion, so retention reports its outcome instead of repeating part
    /// of it (issue #1382). Because an interrupted cleanup leaves the episode's own
    /// rows already gone, the reported error names the id to retry: a later pass
    /// cannot rediscover a candidate whose row no longer exists.
    async fn remove_cleaned_episode(&self, id: Uuid, result: &mut crate::episode::CleanupResult) {
        match self.delete_episode(id).await {
            Ok(()) => result.add_deleted(id),
            Err(e) => result.add_error(format!("{id}: {e}")),
        }
    }
}
