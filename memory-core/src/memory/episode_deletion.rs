//! Episode deletion across distinct storage tiers (issue #1328).
//!
//! Kept separate from [`super::management`] so the deletion contract - which
//! spans the in-memory fallback and every configured backend - stays within the
//! repository's per-file size ceiling. The reference sweep that finishes a
//! deletion lives in [`super::episode_cleanup`] and is shared with retention
//! (issue #1382).

use crate::error::{Error, Result};
use std::sync::Arc;
use tracing::{debug, info, warn};
use uuid::Uuid;

use super::SelfLearningMemory;

impl SelfLearningMemory {
    /// Delete an episode permanently from all storage backends.
    ///
    /// This operation removes an episode from:
    /// - In-memory cache
    /// - Cache storage (redb)
    /// - Durable storage (Turso)
    ///
    /// and then reclaims everything that referenced it: incident relationships in
    /// both directions, episode↔pattern links, the episode embedding, and the
    /// spatiotemporal index entry (issue #1382).
    ///
    /// **Warning**: This operation cannot be undone. The episode and all associated
    /// data will be permanently deleted.
    ///
    /// # Arguments
    ///
    /// * `episode_id` - UUID of the episode to delete
    ///
    /// # Returns
    ///
    /// `Ok(())` if deletion succeeds, or an error if the operation fails.
    ///
    /// # Errors
    ///
    /// Returns `Error::NotFound` if the episode doesn't exist in any storage backend.
    /// Returns the backend's own error if reading the episode fails.
    /// Waits for the durable writes already queued for this episode before it
    /// touches the tiers, and tombstones the id so a stale re-enqueue is rejected
    /// (issue #1417); the tombstone is lifted when a tier fails to delete.
    ///
    /// Returns [`Error::PartialDeletion`] when at least one backend still holds the
    /// episode, or when a reference could not be reclaimed after the episode's own
    /// rows were gone, listing every failed step. The call is safe to retry: a
    /// retry of an interrupted run finishes the remaining references, and reports
    /// `NotFound` only when there was nothing left to reclaim.
    ///
    /// # Examples
    ///
    /// ```
    /// use do_memory_core::{SelfLearningMemory, TaskContext, TaskType};
    ///
    /// # async fn example() -> anyhow::Result<()> {
    /// let memory = SelfLearningMemory::new();
    ///
    /// // Create an episode
    /// let episode_id = memory.start_episode(
    ///     "Test task".to_string(),
    ///     TaskContext::default(),
    ///     TaskType::Testing,
    /// ).await;
    ///
    /// // Delete it
    /// memory.delete_episode(episode_id).await?;
    ///
    /// // Verify it's gone
    /// assert!(memory.get_episode(episode_id).await.is_err());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn delete_episode(&self, episode_id: Uuid) -> Result<()> {
        debug!("Deleting episode: {}", episode_id);

        // Distinct tiers only: a cache-only or redb-only configuration hands the
        // same handle to both slots, and deleting twice would report one transient
        // failure as two (issue #1328).
        let tiers = self.distinct_storage_tiers();

        // Probe before deleting: a backend failure is not an unknown episode, and
        // an unknown episode must not consume a delete call on any tier.
        let mut exists = {
            let episodes = self.episodes_fallback.read().await;
            episodes.contains_key(&episode_id)
        };
        if !exists {
            for (role, tier) in &tiers {
                match tier.get_episode(episode_id).await {
                    Ok(Some(_)) => {
                        exists = true;
                        break;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        warn!(
                            backend = role,
                            episode_id = %episode_id,
                            error = %e,
                            "Storage probe before deletion failed"
                        );
                        return Err(e);
                    }
                }
            }
        }

        if !exists {
            // The rows are gone, but a previous attempt may have stopped before
            // reclaiming the references (issue #1382). Finishing that sweep *is*
            // the retry, so it reports `NotFound` only when it had nothing to do.
            self.forget_in_memory_episode(episode_id).await;
            if self.clean_episode_references(episode_id).await? == 0 {
                return Err(Error::NotFound(episode_id));
            }
            info!(
                "Completed the interrupted cleanup of deleted episode: {}",
                episode_id
            );
            return Ok(());
        }

        // Order this deletion after the durable writes already queued for this
        // id (issue #1417): completion returns once a write is *enqueued*, so a
        // delete that ran first would be undone by the pending upsert. The
        // barrier also tombstones the id, so a stale re-enqueue for it is
        // rejected instead of resurrecting the row. Other ids keep draining.
        if let Some(queue) = &self.durable_write_queue {
            queue.begin_deletion(episode_id).await;
        }

        // Every distinct tier must agree before the deletion counts as done: a tier
        // that still holds the episode would serve it again on the next read.
        let mut failures = Vec::new();
        for (role, tier) in &tiers {
            if let Err(e) = tier.delete_episode(episode_id).await {
                warn!(
                    backend = role,
                    episode_id = %episode_id,
                    error = %e,
                    "Failed to delete episode from storage backend"
                );
                failures.push((*role, e.to_string()));
            }
        }
        // A tier already dropped the row, so a warm snapshot must not serve it:
        // invalidate before reporting either outcome (issue #1421).
        self.query_cache.invalidate_all();

        if !failures.is_empty() {
            // The episode still exists in a tier, so lift the tombstone: a later
            // completion for it must be persisted normally (issue #1417).
            if let Some(queue) = &self.durable_write_queue {
                queue.abort_deletion(episode_id).await;
            }
            // In-memory state stays untouched: at least one tier still serves this
            // episode, so dropping the copy would hide the record until the next read
            // resurrects it from the tier that failed.
            return Err(Error::PartialDeletion {
                episode_id,
                failures: crate::error::DeletionFailures::new(failures),
            });
        }

        // Drop in-memory state only after every backend agreed.
        self.forget_in_memory_episode(episode_id).await;

        // ONE cleanup path, shared with retention (issue #1382). A failure here is
        // reported after the episode's own rows are gone, which the retry branch
        // above recognises.
        self.clean_episode_references(episode_id).await?;

        info!("Successfully deleted episode: {}", episode_id);
        Ok(())
    }

    /// Drop this episode's process-local caches.
    ///
    /// Idempotent, so both the completed path and an interrupted-deletion retry
    /// can call it before the reference sweep.
    async fn forget_in_memory_episode(&self, episode_id: Uuid) {
        {
            let mut episodes = self.episodes_fallback.write().await;
            episodes.remove(&episode_id);
        }
        {
            let mut summaries = self.summaries_fallback.write().await;
            summaries.remove(&episode_id);
        }
        {
            let mut buffers = self.step_buffers.write().await;
            buffers.remove(&episode_id);
        }
    }

    /// Episode storage tiers, collapsing handles that alias one backend.
    ///
    /// The role names the tier in [`Error::PartialDeletion`]: `durable`, `cache`,
    /// or `storage` when a single handle fills both slots.
    pub(super) fn distinct_storage_tiers(
        &self,
    ) -> Vec<(&'static str, &Arc<dyn crate::StorageBackend>)> {
        match (self.turso_storage.as_ref(), self.cache_storage.as_ref()) {
            (Some(durable), Some(cache)) if Arc::ptr_eq(durable, cache) => {
                vec![("storage", durable)]
            }
            (Some(durable), Some(cache)) => vec![("durable", durable), ("cache", cache)],
            (Some(durable), None) => vec![("durable", durable)],
            (None, Some(cache)) => vec![("cache", cache)],
            (None, None) => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SelfLearningMemory;
    use crate::storage::TestStubBackend;
    use crate::types::MemoryConfig;
    use std::sync::Arc;

    /// Tier roles for a memory with the requested slots filled.
    ///
    /// `with_storage` fills both slots, so a single-slot configuration is built
    /// by clearing the slot afterwards - the shape a caller would get from a
    /// durable-only or cache-only wiring.
    fn roles(durable: bool, cache: bool, aliased: bool) -> Vec<&'static str> {
        let first: Arc<dyn crate::StorageBackend> = Arc::new(TestStubBackend);
        let second: Arc<dyn crate::StorageBackend> = if aliased {
            Arc::clone(&first)
        } else {
            Arc::new(TestStubBackend)
        };
        let mut memory = SelfLearningMemory::with_storage(MemoryConfig::default(), first, second);
        if !durable {
            memory.turso_storage = None;
        }
        if !cache {
            memory.cache_storage = None;
        }
        memory
            .distinct_storage_tiers()
            .into_iter()
            .map(|(role, _)| role)
            .collect()
    }

    #[test]
    fn aliased_slots_report_one_storage_tier() {
        // A redb-only deployment fills both slots with one handle: deleting once
        // must not report one transient failure as two (issue #1328).
        assert_eq!(roles(true, true, true), vec!["storage"]);
    }

    #[test]
    fn distinct_slots_report_both_tiers() {
        assert_eq!(roles(true, true, false), vec!["durable", "cache"]);
    }

    #[test]
    fn a_single_configured_slot_keeps_its_own_role() {
        assert_eq!(roles(true, false, false), vec!["durable"]);
        assert_eq!(roles(false, true, false), vec!["cache"]);
        assert_eq!(roles(false, false, false), Vec::<&'static str>::new());
    }
}
