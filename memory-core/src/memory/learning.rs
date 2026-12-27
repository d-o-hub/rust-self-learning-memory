//! Episode completion and pattern learning

use crate::error::{Error, Result};
use crate::patterns::Pattern;
use crate::types::TaskOutcome;
use tracing::{debug, info, instrument, warn};
use uuid::Uuid;

use super::SelfLearningMemory;

impl SelfLearningMemory {
    /// Extract patterns and heuristics for an episode and persist them.
    ///
    /// Nothing is staged under a fallback-map guard: the records are written to
    /// the backends first, then published in short merge-only critical sections,
    /// so a map reader never waits behind a storage round trip (issue #1439) and
    /// a concurrent insertion survives (the sections insert, never replace).
    ///
    /// # Errors
    ///
    /// Returns [`Error::IncompleteExtraction`] naming every record that did not
    /// persist, and publishes no link or map entry for it (issue #1438).
    pub(super) async fn extract_patterns_sync(&self, episode_id: Uuid) -> Result<()> {
        // Get the episode Arc and clone it to work with Episode directly
        let episode_arc = {
            let episodes = self.episodes_fallback.read().await;
            episodes
                .get(&episode_id)
                .cloned()
                .ok_or(Error::NotFound(episode_id))?
        };
        let mut episode = (*episode_arc).clone();

        // Extract patterns
        let extracted_patterns = self.pattern_extractor.extract(&episode);

        debug!(
            pattern_count = extracted_patterns.len(),
            "Extracted patterns synchronously"
        );

        let mut failures: Vec<String> = Vec::new();
        let mut published_patterns = Vec::new();
        let mut pattern_ids = Vec::new();

        for pattern in extracted_patterns {
            let pattern_id = pattern.id();
            let tier_failures = self.store_pattern_everywhere(&pattern).await;
            if tier_failures.is_empty() {
                pattern_ids.push(pattern_id);
                published_patterns.push((pattern_id, pattern));
            } else {
                failures.push(format!(
                    "pattern {pattern_id}: {}",
                    describe_tier_failures(&tier_failures)
                ));
            }
        }

        // Publish the patterns that persisted, merging into the live map.
        if !published_patterns.is_empty() {
            let mut patterns = self.patterns_fallback.write().await;
            for (pattern_id, pattern) in published_patterns {
                patterns.insert(pattern_id, pattern);
            }
        }

        episode.patterns = pattern_ids;

        // Extract heuristics
        match self.heuristic_extractor.extract(&episode).await {
            Ok(extracted_heuristics) => {
                debug!(
                    heuristic_count = extracted_heuristics.len(),
                    "Extracted heuristics synchronously"
                );

                let mut published_heuristics = Vec::new();
                let mut heuristic_ids = Vec::new();

                for heuristic in extracted_heuristics {
                    let heuristic_id = heuristic.heuristic_id;
                    let tier_failures = self.store_heuristic_everywhere(&heuristic).await;
                    if tier_failures.is_empty() {
                        heuristic_ids.push(heuristic_id);
                        published_heuristics.push((heuristic_id, heuristic));
                    } else {
                        failures.push(format!(
                            "heuristic {heuristic_id}: {}",
                            describe_tier_failures(&tier_failures)
                        ));
                    }
                }

                if !published_heuristics.is_empty() {
                    let mut heuristics_map = self.heuristics_fallback.write().await;
                    for (heuristic_id, heuristic) in published_heuristics {
                        heuristics_map.insert(heuristic_id, heuristic);
                    }
                }

                episode.heuristics = heuristic_ids;
            }
            Err(e) => {
                warn!("Failed to extract heuristics: {}", e);
                episode.heuristics = Vec::new();
            }
        }

        // Persist the episode's new links before publishing the copy: a link
        // that did not reach every tier must not be readable after reopen
        // (issue #1438). Routed like the completion write itself (#967).
        if let Err(e) = self
            .persist_episode_consistent(&episode, "pattern-link")
            .await
        {
            failures.push(format!("episode {episode_id} pattern links: {e}"));
        }

        if failures.is_empty() {
            return Ok(());
        }

        Err(Error::IncompleteExtraction {
            episode_id,
            failures,
        })
    }

    /// Store one pattern in every distinct tier, returning the tiers that failed.
    async fn store_pattern_everywhere(&self, pattern: &Pattern) -> Vec<(&'static str, String)> {
        let mut failures = Vec::new();
        for (role, tier) in self.distinct_storage_tiers() {
            if let Err(e) = tier.store_pattern(pattern).await {
                warn!(backend = role, pattern_id = %pattern.id(), error = %e, "Failed to store pattern");
                failures.push((role, e.to_string()));
            }
        }
        failures
    }

    /// Store one heuristic in every distinct tier, returning the tiers that failed.
    async fn store_heuristic_everywhere(
        &self,
        heuristic: &crate::patterns::Heuristic,
    ) -> Vec<(&'static str, String)> {
        let mut failures = Vec::new();
        for (role, tier) in self.distinct_storage_tiers() {
            if let Err(e) = tier.store_heuristic(heuristic).await {
                warn!(
                    backend = role,
                    heuristic_id = %heuristic.heuristic_id,
                    error = %e,
                    "Failed to store heuristic"
                );
                failures.push((role, e.to_string()));
            }
        }
        failures
    }

    /// Store patterns (for use by async extraction workers)
    ///
    /// Links patterns to an episode. This is public so the queue workers
    /// can call it after extracting patterns asynchronously.
    ///
    /// # Arguments
    ///
    /// * `episode_id` - Episode these patterns came from
    /// * `patterns` - Patterns to store
    ///
    /// # Errors
    ///
    /// Returns error if episode not found
    pub async fn store_patterns(
        &self,
        episode_id: Uuid,
        extracted_patterns: Vec<Pattern>,
    ) -> Result<()> {
        // Get the episode Arc and clone it to work with Episode directly
        let episode_arc = {
            let episodes = self.episodes_fallback.read().await;
            episodes
                .get(&episode_id)
                .cloned()
                .ok_or(Error::NotFound(episode_id))?
        };
        let mut episode = (*episode_arc).clone(); // Deref Arc<Episode> to Episode, then clone

        // Stage outside any guard: no fallback-map lock is held across a
        // storage await (issue #1439).
        let mut failures: Vec<String> = Vec::new();
        let mut published_patterns = Vec::new();
        let mut pattern_ids = Vec::new();

        for pattern in extracted_patterns {
            let pattern_id = pattern.id();
            let tier_failures = self.store_pattern_everywhere(&pattern).await;
            if tier_failures.is_empty() {
                pattern_ids.push(pattern_id);
                published_patterns.push((pattern_id, pattern));
            } else {
                failures.push(format!(
                    "pattern {pattern_id}: {}",
                    describe_tier_failures(&tier_failures)
                ));
            }
        }

        if !published_patterns.is_empty() {
            let mut patterns = self.patterns_fallback.write().await;
            for (pattern_id, pattern) in published_patterns {
                patterns.insert(pattern_id, pattern);
            }
        }

        episode.patterns = pattern_ids;

        // Persist the links before publishing the copy (issue #1438).
        if let Err(e) = self
            .persist_episode_consistent(&episode, "pattern-link")
            .await
        {
            failures.push(format!("episode {episode_id} pattern links: {e}"));
        }

        if failures.is_empty() {
            return Ok(());
        }

        Err(Error::IncompleteExtraction {
            episode_id,
            failures,
        })
    }

    /// Re-run pattern extraction for an already-completed episode (ADR-076 §5).
    ///
    /// This is the public entry-point used by the `pattern extract` CLI command.
    /// It validates that the episode exists and is in a completed state, then
    /// delegates to the same extractor pipeline that `complete_episode` uses.
    ///
    /// # Arguments
    ///
    /// * `episode_id` - ID of the episode to re-extract patterns for
    ///
    /// # Returns
    ///
    /// The total number of patterns now linked to the episode after extraction.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotFound`] if the episode does not exist.
    /// Returns [`Error::ValidationFailed`] if the episode is not yet completed.
    pub async fn re_extract_patterns(&self, episode_id: Uuid) -> Result<usize> {
        // Validate: episode must exist and be complete.
        let episode_arc = {
            let episodes = self.episodes_fallback.read().await;
            episodes
                .get(&episode_id)
                .cloned()
                .ok_or(Error::NotFound(episode_id))?
        };

        if !episode_arc.is_complete() {
            return Err(Error::ValidationFailed(format!(
                "Episode {episode_id} is not in Completed state; \
                 re-extraction requires a completed episode"
            )));
        }

        self.extract_patterns_sync(episode_id).await?;

        // Return total patterns linked after extraction (extract_patterns_sync replaces all).
        let linked_after = {
            let episodes = self.episodes_fallback.read().await;
            episodes
                .get(&episode_id)
                .map(|ep| ep.patterns.len())
                .unwrap_or(0)
        };

        Ok(linked_after)
    }

    /// Get queue statistics (if async extraction enabled)
    ///
    /// Returns statistics about the pattern extraction queue,
    /// or None if async extraction is not enabled.
    pub async fn get_queue_stats(&self) -> Option<crate::learning::queue::QueueStats> {
        if let Some(queue) = &self.pattern_queue {
            Some(queue.get_stats().await)
        } else {
            None
        }
    }

    /// Update heuristic confidence based on new episode outcome
    ///
    /// Updates a heuristic's confidence score by incorporating evidence from
    /// a new episode. The heuristic is retrieved from storage, updated with
    /// the new evidence, and persisted back to all storage backends.
    ///
    /// # Algorithm
    ///
    /// 1. Retrieve heuristic from in-memory fallback (or storage if needed)
    /// 2. Call `heuristic.update_evidence(episode_id, is_success)`
    /// 3. Recalculate confidence: `success_rate` × √`sample_size`
    /// 4. Store updated heuristic to both Turso and redb
    /// 5. Update in-memory fallback
    ///
    /// # Arguments
    ///
    /// * `heuristic_id` - ID of the heuristic to update
    /// * `episode_id` - ID of the episode providing new evidence
    /// * `outcome` - Outcome of the episode
    ///
    /// # Returns
    ///
    /// `Ok(())` on success, or an error if the heuristic doesn't exist.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotFound`] if the heuristic ID doesn't exist.
    ///
    /// # Examples
    ///
    /// ```
    /// use do_memory_core::{SelfLearningMemory, TaskOutcome};
    /// use uuid::Uuid;
    ///
    /// # async fn example() -> anyhow::Result<()> {
    /// let memory = SelfLearningMemory::new();
    ///
    /// let heuristic_id = Uuid::new_v4(); // From previous heuristic extraction
    /// let episode_id = Uuid::new_v4();   // From current episode
    ///
    /// // Update with successful outcome
    /// memory.update_heuristic_confidence(
    ///     heuristic_id,
    ///     episode_id,
    ///     TaskOutcome::Success {
    ///         verdict: "Applied heuristic successfully".to_string(),
    ///         artifacts: vec![],
    ///     },
    /// ).await?;
    /// # Ok(())
    /// # }
    /// ```
    #[instrument(skip(self, outcome), fields(heuristic_id = %heuristic_id, episode_id = %episode_id))]
    pub async fn update_heuristic_confidence(
        &self,
        heuristic_id: Uuid,
        episode_id: Uuid,
        outcome: TaskOutcome,
    ) -> Result<()> {
        let mut heuristics = self.heuristics_fallback.write().await;

        let heuristic = heuristics
            .get_mut(&heuristic_id)
            .ok_or(Error::NotFound(heuristic_id))?;

        // Determine if the outcome was successful
        let is_success = matches!(
            outcome,
            TaskOutcome::Success { .. } | TaskOutcome::PartialSuccess { .. }
        );

        debug!(
            heuristic_id = %heuristic_id,
            episode_id = %episode_id,
            is_success = is_success,
            old_confidence = heuristic.confidence,
            old_success_rate = heuristic.evidence.success_rate,
            old_sample_size = heuristic.evidence.sample_size,
            "Updating heuristic confidence"
        );

        // Update evidence
        heuristic.update_evidence(episode_id, is_success);

        // Recalculate confidence: success_rate × √sample_size
        let new_confidence =
            heuristic.evidence.success_rate * (heuristic.evidence.sample_size as f32).sqrt();
        heuristic.confidence = new_confidence;

        info!(
            heuristic_id = %heuristic_id,
            new_confidence = new_confidence,
            new_success_rate = heuristic.evidence.success_rate,
            new_sample_size = heuristic.evidence.sample_size,
            "Updated heuristic confidence"
        );

        // Store updated heuristic in backends
        if let Some(cache) = &self.cache_storage {
            if let Err(e) = cache.store_heuristic(heuristic).await {
                warn!("Failed to store updated heuristic in cache: {}", e);
            }
        }

        if let Some(turso) = &self.turso_storage {
            if let Err(e) = turso.store_heuristic(heuristic).await {
                warn!("Failed to store updated heuristic in Turso: {}", e);
            }
        }

        Ok(())
    }
}

/// Render `(tier, error)` pairs as one readable line.
fn describe_tier_failures(failures: &[(&'static str, String)]) -> String {
    failures
        .iter()
        .map(|(role, error)| format!("{role} tier: {error}"))
        .collect::<Vec<_>>()
        .join(", ")
}
