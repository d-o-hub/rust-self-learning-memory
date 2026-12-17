//! A cleanup failure after the episode's own rows are gone is retryable (#1382).
//!
//! Deleting an episode has two halves: removing the rows a tier owns, then
//! reclaiming everything that referenced it (relationships in both directions,
//! episode↔pattern links, the embedding, the index entry). The second half runs
//! after the first has already committed, so it cannot be rolled back - which is
//! why its failure must be reported as an actionable, retryable error and why a
//! retry has to finish the job instead of reporting "episode not found".
//!
//! The scripted tier below fails exactly one relationship removal, which is the
//! narrowest possible window for that interleaving.

#![allow(clippy::expect_used)]

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use do_memory_core::episode::retention::RetentionCriterion;
use do_memory_core::episode::{
    Direction, EpisodePatternRelationship, EpisodeRelationship, EpisodeRetentionPolicy,
    RelationshipMetadata, RelationshipType,
};
use do_memory_core::storage::{StorageBackend, StorageBackendCapabilities};
use do_memory_core::{
    Episode, Error, Heuristic, MemoryConfig, Pattern, PatternId, Result, SelfLearningMemory,
    TaskContext, TaskType,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Mutex;
use uuid::Uuid;

/// A tier whose relationship cleanup can fail a scripted number of times.
///
/// It advertises relationship persistence so the sweep actually asks it, holds
/// its episode and relationship rows in memory, and counts relationship removals
/// so the test can show the retry did the remaining work.
#[derive(Default)]
struct ScriptedTier {
    episodes: Mutex<HashMap<Uuid, Episode>>,
    relationships: Mutex<HashMap<Uuid, EpisodeRelationship>>,
    pattern_links: Mutex<HashMap<Uuid, EpisodePatternRelationship>>,
    /// Remaining `remove_relationship` calls that fail before touching a row.
    fail_removals: Mutex<usize>,
    removals: AtomicUsize,
}

impl ScriptedTier {
    fn new() -> Self {
        Self::default()
    }

    async fn seed_episode(&self, episode: Episode) {
        self.episodes
            .lock()
            .await
            .insert(episode.episode_id, episode);
    }

    async fn seed_relationship(&self, relationship: EpisodeRelationship) {
        self.relationships
            .lock()
            .await
            .insert(relationship.id, relationship);
    }

    /// Make the next `count` relationship removals fail.
    async fn fail_next_removals(&self, count: usize) {
        *self.fail_removals.lock().await = count;
    }

    fn removals(&self) -> usize {
        self.removals.load(Ordering::SeqCst)
    }

    async fn relationship_count(&self) -> usize {
        self.relationships.lock().await.len()
    }
}

impl StorageBackendCapabilities for ScriptedTier {
    fn supports_relationship_persistence(&self) -> bool {
        true
    }
}

#[async_trait]
impl StorageBackend for ScriptedTier {
    async fn store_episode(&self, episode: &Episode) -> Result<()> {
        self.seed_episode(episode.clone()).await;
        Ok(())
    }

    async fn get_episode(&self, id: Uuid) -> Result<Option<Episode>> {
        Ok(self.episodes.lock().await.get(&id).cloned())
    }

    async fn delete_episode(&self, id: Uuid) -> Result<()> {
        self.episodes.lock().await.remove(&id);
        Ok(())
    }

    async fn query_episodes_since(
        &self,
        _since: DateTime<Utc>,
        limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        let mut episodes: Vec<Episode> = self.episodes.lock().await.values().cloned().collect();
        episodes.sort_by_key(|episode| (episode.start_time, episode.episode_id));
        if let Some(limit) = limit {
            episodes.truncate(limit);
        }
        Ok(episodes)
    }

    async fn query_episodes_by_metadata(
        &self,
        _key: &str,
        _value: &str,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        Ok(Vec::new())
    }

    // Embeddings and non-relationship domains are not part of this fixture: they
    // answer `CapabilityUnavailable` so an unexpected call fails visibly instead
    // of reporting a fabricated success (ADR-081).

    async fn store_embedding(&self, _id: &str, _embedding: Vec<f32>) -> Result<()> {
        Err(Error::capability_unavailable("store_embedding"))
    }

    async fn get_embedding(&self, _id: &str) -> Result<Option<Vec<f32>>> {
        Err(Error::capability_unavailable("get_embedding"))
    }

    async fn delete_embedding(&self, _id: &str) -> Result<bool> {
        Err(Error::capability_unavailable("delete_embedding"))
    }

    async fn store_embeddings_batch(&self, _embeddings: Vec<(String, Vec<f32>)>) -> Result<()> {
        Err(Error::capability_unavailable("store_embeddings_batch"))
    }

    async fn get_embeddings_batch(&self, _ids: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        Err(Error::capability_unavailable("get_embeddings_batch"))
    }

    async fn store_pattern(&self, _pattern: &Pattern) -> Result<()> {
        Err(Error::capability_unavailable("store_pattern"))
    }

    async fn get_pattern(&self, _id: PatternId) -> Result<Option<Pattern>> {
        Err(Error::capability_unavailable("get_pattern"))
    }

    async fn store_heuristic(&self, _heuristic: &Heuristic) -> Result<()> {
        Err(Error::capability_unavailable("store_heuristic"))
    }

    async fn get_heuristic(&self, _id: Uuid) -> Result<Option<Heuristic>> {
        Err(Error::capability_unavailable("get_heuristic"))
    }

    async fn store_relationship(&self, relationship: &EpisodeRelationship) -> Result<()> {
        self.seed_relationship(relationship.clone()).await;
        Ok(())
    }

    async fn remove_relationship(&self, relationship_id: Uuid) -> Result<()> {
        let mut remaining = self.fail_removals.lock().await;
        if *remaining > 0 {
            *remaining -= 1;
            return Err(Error::Storage(
                "scripted relationship cleanup failure".to_string(),
            ));
        }
        drop(remaining);

        self.removals.fetch_add(1, Ordering::SeqCst);
        self.relationships.lock().await.remove(&relationship_id);
        Ok(())
    }

    async fn get_relationships(
        &self,
        episode_id: Uuid,
        direction: Direction,
    ) -> Result<Vec<EpisodeRelationship>> {
        Ok(self
            .relationships
            .lock()
            .await
            .values()
            .filter(|relationship| match direction {
                Direction::Outgoing => relationship.from_episode_id == episode_id,
                Direction::Incoming => relationship.to_episode_id == episode_id,
                Direction::Both => {
                    relationship.from_episode_id == episode_id
                        || relationship.to_episode_id == episode_id
                }
            })
            .cloned()
            .collect())
    }

    async fn get_all_relationships(&self) -> Result<Vec<EpisodeRelationship>> {
        Ok(self.relationships.lock().await.values().cloned().collect())
    }

    async fn store_episode_pattern_relationship(
        &self,
        relationship: &EpisodePatternRelationship,
    ) -> Result<()> {
        self.pattern_links
            .lock()
            .await
            .insert(relationship.id, relationship.clone());
        Ok(())
    }

    async fn get_episode_pattern_relationships(
        &self,
        episode_id: Uuid,
    ) -> Result<Vec<EpisodePatternRelationship>> {
        Ok(self
            .pattern_links
            .lock()
            .await
            .values()
            .filter(|link| link.episode_id == episode_id)
            .cloned()
            .collect())
    }

    async fn remove_episode_pattern_relationship(&self, relationship_id: Uuid) -> Result<()> {
        self.pattern_links.lock().await.remove(&relationship_id);
        Ok(())
    }
}

/// An episode that sat in memory long enough to be retention-eligible.
fn aged_episode(days: i64) -> Episode {
    let mut episode = Episode::new(
        "episode under cleanup".to_string(),
        TaskContext::default(),
        TaskType::Testing,
    );
    episode.start_time = Utc::now() - Duration::days(days);
    episode
}

/// Memory over one tier that fills both slots (the redb-only shape).
fn memory_over(tier: &Arc<ScriptedTier>) -> SelfLearningMemory {
    SelfLearningMemory::with_storage(MemoryConfig::default(), tier.clone(), tier.clone())
}

/// Seed A → B and B → A on the tier and return `(a, b)`.
///
/// `b_age_days` sets how old the surviving endpoint is: retention only deletes a
/// candidate, so a recent B keeps a retention pass focused on A.
async fn seeded_pair(tier: &Arc<ScriptedTier>, b_age_days: i64) -> (Uuid, Uuid) {
    let (a, b) = (aged_episode(2), aged_episode(b_age_days));
    tier.seed_episode(a.clone()).await;
    tier.seed_episode(b.clone()).await;

    for relationship in [
        EpisodeRelationship::new(
            a.episode_id,
            b.episode_id,
            RelationshipType::DependsOn,
            RelationshipMetadata::default(),
        ),
        EpisodeRelationship::new(
            b.episode_id,
            a.episode_id,
            RelationshipType::References,
            RelationshipMetadata::default(),
        ),
    ] {
        tier.store_relationship(&relationship).await.expect("seed");
    }

    (a.episode_id, b.episode_id)
}

/// Steps named by a reported [`Error::PartialDeletion`].
fn failed_steps(error: &Error) -> Vec<(&'static str, String)> {
    match error {
        Error::PartialDeletion { failures, .. } => failures
            .iter()
            .map(|(step, message)| (step, message.to_string()))
            .collect(),
        _ => Vec::new(),
    }
}

#[tokio::test]
async fn a_failed_relationship_cleanup_is_reported_and_the_retry_finishes_it() {
    let tier = Arc::new(ScriptedTier::new());
    let (a, b) = seeded_pair(&tier, 2).await;
    let memory = memory_over(&tier);

    tier.fail_next_removals(1).await;

    let error = memory
        .delete_episode(a)
        .await
        .expect_err("a cleanup failure must not be reported as a completed delete");

    let steps = failed_steps(&error);
    assert_eq!(steps.len(), 1, "one step failed, got {steps:?}");
    let (step, message) = &steps[0];
    assert_eq!(
        *step, "episode relationships",
        "the error names the step that holds a stale reference"
    );
    assert!(
        message.contains("scripted relationship cleanup failure"),
        "the backend's own message survives, got {message}"
    );
    assert!(
        message.starts_with("storage: "),
        "the error names the tier the caller must repair, got {message}"
    );
    assert!(
        error.is_recoverable(),
        "a partial deletion is retryable, so callers may act on it"
    );

    // The episode's own row is gone - the failure happened after it committed -
    // so the retry cannot find the episode and must still finish the sweep.
    assert!(
        tier.get_episode(a).await.expect("read").is_none(),
        "the primary delete committed before the cleanup failed"
    );
    // The sweep attempts every edge, so a single scripted failure leaves exactly
    // the edge whose removal failed for the retry to reclaim.
    assert_eq!(
        tier.relationship_count().await,
        1,
        "a stale edge survives for the retry to reclaim"
    );

    memory
        .delete_episode(a)
        .await
        .expect("the retry finishes the interrupted cleanup");

    assert_eq!(
        tier.relationship_count().await,
        0,
        "every edge touching the deleted episode is gone"
    );
    assert_eq!(tier.removals(), 2, "each edge was removed exactly once");
    assert!(
        memory.get_episode(a).await.is_err(),
        "the deleted episode stays deleted"
    );
    assert!(
        memory.get_episode(b).await.is_ok(),
        "the surviving endpoint is untouched"
    );

    // A third call has nothing left to do and says so.
    let error = memory
        .delete_episode(a)
        .await
        .expect_err("a finished deletion is not repeated");
    assert!(
        matches!(error, Error::NotFound(missing) if missing == a),
        "got {error}"
    );
}

/// Retention runs the same cleanup path, so it reports the same failure.
#[tokio::test]
async fn retention_reports_the_cleanup_failure_and_does_not_count_the_delete() {
    let tier = Arc::new(ScriptedTier::new());
    // Only A is old enough to be a retention candidate, so the pass under test
    // has exactly one episode to delete.
    let (a, _) = seeded_pair(&tier, 0).await;
    let memory = memory_over(&tier);
    let policy = EpisodeRetentionPolicy {
        criterion: RetentionCriterion::AgeBased,
        max_age_days: 1,
        cleanup_batch_size: 10,
        max_episodes: 10,
        ..EpisodeRetentionPolicy::default()
    };

    tier.fail_next_removals(1).await;
    let result = memory
        .cleanup_episodes(&policy)
        .await
        .expect("retention reports per-episode errors instead of failing");

    assert_eq!(result.deleted, 0, "an incomplete delete is not a delete");
    assert_eq!(result.deleted_ids, Vec::<Uuid>::new());
    assert!(
        result
            .errors
            .iter()
            .any(|message| message.contains("incomplete deletion")
                && message.contains("episode relationships")),
        "retention must expose the failed cleanup step, got {:?}",
        result.errors
    );

    // The retry handle is the id the error names: A's row committed before the
    // cleanup failed, so no later retention pass can rediscover it as a candidate
    // - the reported id is what lets an operator (or the CLI) finish the job.
    let message = result.errors.first().expect("the failure is reported");
    assert!(
        message.starts_with(&a.to_string()),
        "the report names the episode to retry, got {message}"
    );

    memory
        .delete_episode(a)
        .await
        .expect("retrying that id finishes the cleanup through the same helper");
    assert_eq!(tier.relationship_count().await, 0);
}
