//! Episode lookup across the in-memory fallback and the configured tiers.
//!
//! Kept separate from [`super::episode`] so the read contract — tier order, the
//! "a failed read is not a miss" rule (issue #1380), and the cache write-back —
//! stays within the repository's per-file size ceiling.

use crate::episode::Episode;
use crate::error::{Error, Result};
use std::sync::Arc;
use tracing::warn;
use uuid::Uuid;

use super::SelfLearningMemory;

impl SelfLearningMemory {
    /// Get an episode by ID
    ///
    /// # Arguments
    ///
    /// * `episode_id` - ID of the episode to retrieve
    ///
    /// # Returns
    ///
    /// The episode if found
    ///
    /// # Errors
    ///
    /// Returns `Error::NotFound` only when every configured tier confirmed the
    /// episode is absent. A tier that could not answer keeps the read undecided:
    /// if no tier served the record, the first failing tier in read order
    /// (`cache`, then `durable`) supplies the returned error. An outage is
    /// therefore never reported as a missing episode (issue #1380).
    pub async fn get_episode(&self, episode_id: Uuid) -> Result<Episode> {
        // 1) Try in-memory cache first
        if let Some(episode) = self.get_from_fallback(episode_id).await {
            return Ok(episode);
        }

        // A failed read is not a miss: the record may still be served by a later
        // tier, and absence can only be confirmed once every tier has answered.
        let mut unread: Option<Error> = None;

        // 2) Try cache storage (redb) next
        match self.get_from_cache(episode_id).await {
            Ok(Some(episode)) => return Ok(episode),
            Ok(None) => {}
            Err(e) => {
                warn!(
                    episode_id = %episode_id,
                    tier = "cache",
                    error = %e,
                    "Episode read failed"
                );
                unread = Some(e);
            }
        }

        // 3) Try durable storage (Turso)
        match self.get_from_durable(episode_id).await {
            Ok(Some(episode)) => {
                // Reconcile/backfill cache on find (WG-204: Write-through reconciliation)
                self.reconcile_episode(episode_id, &episode).await;
                return Ok(episode);
            }
            Ok(None) => {}
            Err(e) => {
                warn!(
                    episode_id = %episode_id,
                    tier = "durable",
                    error = %e,
                    "Episode read failed"
                );
                unread.get_or_insert(e);
            }
        }

        match unread {
            Some(error) => Err(error),
            None => Err(Error::NotFound(episode_id)),
        }
    }

    /// Try to get an episode from the in-memory fallback cache
    async fn get_from_fallback(&self, episode_id: Uuid) -> Option<Episode> {
        let episodes = self.episodes_fallback.read().await;
        episodes.get(&episode_id).map(|ep| (**ep).clone())
    }

    /// Try to get an episode from the cache storage (redb)
    ///
    /// `Ok(None)` means this tier confirmed the episode is absent; `Err` means it
    /// could not answer, so the read stays undecided for the remaining tiers.
    async fn get_from_cache(&self, episode_id: Uuid) -> Result<Option<Episode>> {
        let Some(cache) = self.cache_storage.as_ref() else {
            return Ok(None);
        };
        let episode = cache.get_episode(episode_id).await?;
        if let Some(episode) = &episode {
            let mut fallback = self.episodes_fallback.write().await;
            fallback.insert(episode_id, Arc::new(episode.clone()));
        }
        Ok(episode)
    }

    /// Try to get an episode from the durable storage (Turso)
    ///
    /// Same contract as [`Self::get_from_cache`]: `Err` is a failed read, never a
    /// missing episode.
    async fn get_from_durable(&self, episode_id: Uuid) -> Result<Option<Episode>> {
        let Some(durable) = self.turso_storage.as_ref() else {
            return Ok(None);
        };
        let episode = durable.get_episode(episode_id).await?;
        if let Some(episode) = &episode {
            let mut fallback = self.episodes_fallback.write().await;
            fallback.insert(episode_id, Arc::new(episode.clone()));
        }
        Ok(episode)
    }

    /// Reconcile/backfill the redb cache if an episode was found in durable storage.
    /// Write-through semantics ensure the cache is populated before returning.
    async fn reconcile_episode(&self, episode_id: Uuid, episode: &Episode) {
        if let Some(cache) = &self.cache_storage {
            if let Err(e) = cache.store_episode(episode).await {
                warn!(
                    episode_id = %episode_id,
                    error = %e,
                    "Failed to backfill redb cache during reconciliation"
                );
            }
        }
    }
}
