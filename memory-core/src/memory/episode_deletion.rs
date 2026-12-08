//! Episode deletion across distinct storage tiers (issue #1328).
//!
//! Kept separate from [`super::management`] so the deletion contract - which
//! spans the in-memory fallback and every configured backend - stays within the
//! repository's per-file size ceiling.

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
    /// Returns [`Error::PartialDeletion`] when at least one backend still holds the
    /// episode, listing every backend that failed. The call is safe to retry.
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
            return Err(Error::NotFound(episode_id));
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
        if !failures.is_empty() {
            // In-memory state stays untouched: at least one tier still serves this
            // episode, so dropping the copy would hide the record until the next read
            // resurrects it from the tier that failed.
            return Err(Error::PartialDeletion {
                episode_id,
                failures: crate::error::DeletionFailures::new(failures),
            });
        }

        // Drop in-memory state only after every backend agreed.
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

        info!("Successfully deleted episode: {}", episode_id);
        Ok(())
    }

    /// Episode storage tiers, collapsing handles that alias one backend.
    ///
    /// The role names the tier in [`Error::PartialDeletion`]: `durable`, `cache`,
    /// or `storage` when a single handle fills both slots.
    fn distinct_storage_tiers(&self) -> Vec<(&'static str, &Arc<dyn crate::StorageBackend>)> {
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
