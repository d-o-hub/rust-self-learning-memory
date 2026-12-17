//! Reference cleanup after an episode's own rows are gone (issue #1382).
//!
//! Deleting an episode has two halves. The first removes the rows a tier owns
//! (the episode, its revision, its summary); the second reclaims everything that
//! pointed at it - incident relationships in both directions, episode↔pattern
//! links, its embedding vector, and its spatiotemporal index entry. Before
//! #1382 that second half lived in two places: manual deletion dropped only the
//! in-memory fallbacks, while retention ran a weaker path that deleted the
//! embedding under the wrong key and skipped the index whenever it was contended.
//!
//! [`SelfLearningMemory::clean_episode_references`] is now the only second half.
//! It is idempotent (every removal tolerates an absent row) and reports what it
//! could not reclaim as [`Error::PartialDeletion`], which is retryable: the
//! conversation that removes the rows and the reference sweep that follows are
//! separate steps, so an interrupted deletion leaves the primary row gone and the
//! references listed for the next attempt.

use uuid::Uuid;

use crate::StorageBackend;
use crate::embeddings::EPISODE_NAMESPACE;
use crate::episode::Direction;
use crate::error::{DeletionFailures, Error, Result};

use super::SelfLearningMemory;

/// Step name reported for an incident episode↔episode relationship failure.
const RELATIONSHIPS_STEP: &str = "episode relationships";
/// Step name reported for an episode↔pattern link failure.
const PATTERN_LINKS_STEP: &str = "episode-pattern relationships";
/// Step name reported for an embedding failure.
const EMBEDDING_STEP: &str = "episode embedding";

/// What one reference sweep reclaimed, and what it could not.
pub(super) struct SweptReferences {
    /// Records removed: relationships, pattern links, vectors, index entries.
    pub(super) removed: usize,
    /// Named failures, each paired with the step that raised it.
    pub(super) failures: Vec<(&'static str, String)>,
}

impl SelfLearningMemory {
    /// Reclaim every reference to `episode_id`, then report a retryable failure
    /// if any step could not finish.
    ///
    /// # Errors
    ///
    /// Returns [`Error::PartialDeletion`] listing each failed step when a tier
    /// still holds a reference. Every step is idempotent, so calling again after
    /// the cause is fixed finishes the cleanup.
    pub(super) async fn clean_episode_references(&self, episode_id: Uuid) -> Result<usize> {
        let swept = self.sweep_episode_references(episode_id).await;

        if swept.failures.is_empty() {
            return Ok(swept.removed);
        }

        for (step, message) in &swept.failures {
            tracing::warn!(
                episode_id = %episode_id,
                step,
                error = %message,
                "Failed to reclaim an episode reference"
            );
        }
        Err(Error::PartialDeletion {
            episode_id,
            failures: DeletionFailures::new(swept.failures),
        })
    }

    /// Remove every reference to `episode_id`, collecting failures per step.
    ///
    /// No lock is held across an `.await`: the relationship fallback guard is
    /// released before the tier calls, and the index guard is taken last.
    async fn sweep_episode_references(&self, episode_id: Uuid) -> SweptReferences {
        let mut removed = 0usize;
        let mut failures: Vec<(&'static str, String)> = Vec::new();

        // The in-memory graph. `add_episode_relationship` writes here whenever no
        // tier holds relationships, so without this the neighbours of a deleted
        // episode keep answering with an edge to it.
        {
            let mut relationships = self.relationships_fallback.write().await;
            let before = relationships.len();
            relationships.retain(|_, relationship| {
                relationship.from_episode_id != episode_id
                    && relationship.to_episode_id != episode_id
            });
            removed += before - relationships.len();
        }

        let tiers = self.distinct_storage_tiers();
        for (role, tier) in &tiers {
            if !tier.supports_relationship_persistence() {
                // A tier that cannot store relationships cannot hold a stale one;
                // asking anyway would fabricate a `CapabilityUnavailable` failure.
                continue;
            }

            let (reclaimed, tier_failures) =
                sweep_tier_relationships(tier.as_ref(), episode_id).await;
            removed += reclaimed;
            failures.extend(label_tier_failures(RELATIONSHIPS_STEP, role, tier_failures));

            let (reclaimed, tier_failures) =
                sweep_tier_pattern_links(tier.as_ref(), episode_id).await;
            removed += reclaimed;
            failures.extend(label_tier_failures(PATTERN_LINKS_STEP, role, tier_failures));
        }

        let (reclaimed, embedding_failures) = self.sweep_episode_embedding(episode_id).await;
        removed += reclaimed;
        failures.extend(embedding_failures);

        // The hierarchical index lives in this process. Awaiting the write lock
        // (instead of skipping a contended index on `try_write`) is what keeps a
        // deleted episode out of hierarchical retrieval.
        if let Some(index) = &self.spatiotemporal_index {
            let mut guard = index.write().await;
            if guard.remove(episode_id) {
                removed += 1;
            }
        }

        SweptReferences { removed, failures }
    }

    /// Delete this episode's vectors from every distinct tier.
    ///
    /// Vectors are keyed by the active provider's identity scope
    /// (`emb_v1:<provider>#r<revision>:episode:<id>`), so the bare episode id the
    /// pre-#1382 retention path passed never matched a stored vector. A provider
    /// switch bumps the revision and therefore the prefix, so any key that names
    /// this episode in the episode namespace is a candidate, not just the key of
    /// the currently active scope.
    async fn sweep_episode_embedding(
        &self,
        episode_id: Uuid,
    ) -> (usize, Vec<(&'static str, String)>) {
        let mut removed = 0usize;
        let mut failures: Vec<(&'static str, String)> = Vec::new();

        // Keys that name this episode: the current scope's key, plus whatever the
        // tier itself reports (a previous scope, or a pre-scope write).
        let mut keys = Vec::new();
        if let Some(scope) = self
            .live_semantic_service()
            .await
            .and_then(|service| service.storage_scope())
        {
            keys.push(scope.logical_key(EPISODE_NAMESPACE, &episode_id.to_string()));
        }

        let suffix = format!(":{EPISODE_NAMESPACE}:{episode_id}");
        for (role, tier) in &self.distinct_storage_tiers() {
            match tier.list_embedding_ids().await {
                Ok(ids) => keys.extend(ids.into_iter().filter(|key| key.ends_with(&suffix))),
                // Enumerating embeddings is optional; without it the sweep still
                // removes the keys it can name exactly.
                Err(Error::CapabilityUnavailable { .. }) => {}
                Err(e) => failures.push((EMBEDDING_STEP, format!("{role}: list vectors: {e}"))),
            }
        }
        keys.sort_unstable();
        keys.dedup();

        if keys.is_empty() {
            return (removed, failures);
        }

        for (role, tier) in &self.distinct_storage_tiers() {
            for key in &keys {
                match tier.delete_embedding(key).await {
                    Ok(true) => removed += 1,
                    Ok(false) => {}
                    Err(e) => failures.push((EMBEDDING_STEP, format!("{role}: {e}"))),
                }
            }
        }

        (removed, failures)
    }
}

/// Prefix one tier's step failures with the tier role that raised them.
fn label_tier_failures(
    step: &'static str,
    role: &str,
    failures: Vec<String>,
) -> Vec<(&'static str, String)> {
    failures
        .into_iter()
        .map(|message| (step, format!("{role}: {message}")))
        .collect()
}

/// Remove this episode's episode↔episode relationships from one tier.
///
/// Returns how many rows were removed and one message per failed removal. Every
/// removal is attempted so a single bad row cannot hide the rest.
async fn sweep_tier_relationships(
    tier: &dyn StorageBackend,
    episode_id: Uuid,
) -> (usize, Vec<String>) {
    let mut removed = 0usize;
    let mut failures = Vec::new();

    let relationships = match tier.get_relationships(episode_id, Direction::Both).await {
        Ok(relationships) => relationships,
        Err(e) => return (removed, vec![format!("list relationships failed: {e}")]),
    };

    for relationship in relationships {
        match tier.remove_relationship(relationship.id).await {
            Ok(()) => removed += 1,
            Err(e) => failures.push(format!("relationship {}: {e}", relationship.id)),
        }
    }

    (removed, failures)
}

/// Remove this episode's episode↔pattern links from one tier.
async fn sweep_tier_pattern_links(
    tier: &dyn StorageBackend,
    episode_id: Uuid,
) -> (usize, Vec<String>) {
    let mut removed = 0usize;
    let mut failures = Vec::new();

    let links = match tier.get_episode_pattern_relationships(episode_id).await {
        Ok(links) => links,
        Err(e) => {
            return (
                removed,
                vec![format!("list episode-pattern relationships failed: {e}")],
            );
        }
    };

    for link in links {
        match tier.remove_episode_pattern_relationship(link.id).await {
            Ok(()) => removed += 1,
            Err(e) => failures.push(format!("pattern relationship {}: {e}", link.id)),
        }
    }

    (removed, failures)
}
