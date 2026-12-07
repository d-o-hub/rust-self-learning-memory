//! Partial episode deletion across distinct storage tiers (issue #1328).
//!
//! Pins the acceptance criteria that a deletion reaching only one tier is
//! reported as incomplete (never counted as a completed delete by retention),
//! stays retryable, and cannot be resurrected by a warm read or a fresh process
//! once every tier has dropped the episode.

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use do_memory_core::episode::EpisodeRetentionPolicy;
use do_memory_core::episode::retention::RetentionCriterion;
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

/// Episode store that can fail a scripted number of upcoming calls, so a
/// transient backend failure is reproducible without a real redb/Turso outage.
struct ScriptedBackend {
    episodes: Mutex<HashMap<Uuid, Episode>>,
    delete_calls: AtomicUsize,
    /// Upcoming `delete_episode` calls that return an error before writing.
    fail_deletes: AtomicUsize,
    /// Upcoming `get_episode` calls that return an error.
    fail_gets: AtomicUsize,
}

impl ScriptedBackend {
    fn new() -> Self {
        Self {
            episodes: Mutex::new(HashMap::new()),
            delete_calls: AtomicUsize::new(0),
            fail_deletes: AtomicUsize::new(0),
            fail_gets: AtomicUsize::new(0),
        }
    }

    async fn seed(&self, episode: Episode) {
        self.episodes
            .lock()
            .await
            .insert(episode.episode_id, episode);
    }

    fn fail_next_delete(&self) {
        self.fail_deletes.fetch_add(1, Ordering::SeqCst);
    }

    fn fail_next_get(&self) {
        self.fail_gets.fetch_add(1, Ordering::SeqCst);
    }

    fn delete_calls(&self) -> usize {
        self.delete_calls.load(Ordering::SeqCst)
    }

    async fn holds(&self, id: Uuid) -> bool {
        self.episodes.lock().await.contains_key(&id)
    }
}

impl StorageBackendCapabilities for ScriptedBackend {}

#[async_trait]
impl StorageBackend for ScriptedBackend {
    async fn store_episode(&self, episode: &Episode) -> Result<()> {
        self.episodes
            .lock()
            .await
            .insert(episode.episode_id, episode.clone());
        Ok(())
    }

    async fn get_episode(&self, id: Uuid) -> Result<Option<Episode>> {
        if self
            .fail_gets
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            return Err(Error::Storage("scripted read failure".to_string()));
        }
        Ok(self.episodes.lock().await.get(&id).cloned())
    }

    async fn delete_episode(&self, id: Uuid) -> Result<()> {
        self.delete_calls.fetch_add(1, Ordering::SeqCst);
        if self
            .fail_deletes
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            return Err(Error::Storage("scripted delete failure".to_string()));
        }
        self.episodes.lock().await.remove(&id);
        Ok(())
    }

    async fn delete_embedding(&self, _id: &str) -> Result<bool> {
        // Retention clears embeddings after a completed delete; the counter path
        // must stay inert so the failure under test stays the only one.
        Ok(false)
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

    async fn store_pattern(&self, _pattern: &Pattern) -> Result<()> {
        unimplemented!("scripted backend stores episodes only")
    }

    async fn get_pattern(&self, _id: PatternId) -> Result<Option<Pattern>> {
        unimplemented!("scripted backend stores episodes only")
    }

    async fn store_heuristic(&self, _heuristic: &Heuristic) -> Result<()> {
        unimplemented!("scripted backend stores episodes only")
    }

    async fn get_heuristic(&self, _id: Uuid) -> Result<Option<Heuristic>> {
        unimplemented!("scripted backend stores episodes only")
    }

    async fn query_episodes_by_metadata(
        &self,
        _key: &str,
        _value: &str,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        unimplemented!("scripted backend supports the retention scan only")
    }

    async fn store_embedding(&self, _id: &str, _embedding: Vec<f32>) -> Result<()> {
        unimplemented!("scripted backend stores episodes only")
    }

    async fn get_embedding(&self, _id: &str) -> Result<Option<Vec<f32>>> {
        unimplemented!("scripted backend stores episodes only")
    }

    async fn store_embeddings_batch(&self, _embeddings: Vec<(String, Vec<f32>)>) -> Result<()> {
        unimplemented!("scripted backend stores episodes only")
    }

    async fn get_embeddings_batch(&self, _ids: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        unimplemented!("scripted backend stores episodes only")
    }
}

fn episode_started_days_ago(days: i64) -> Episode {
    let mut episode = Episode::new(
        "episode under deletion".to_string(),
        TaskContext::default(),
        TaskType::Testing,
    );
    episode.start_time = Utc::now() - Duration::days(days);
    episode
}

fn memory_over(durable: &Arc<ScriptedBackend>, cache: &Arc<ScriptedBackend>) -> SelfLearningMemory {
    // One handle per slot keeps the tiers distinct; callers pass the same `Arc`
    // for both to model the aliased redb-only configuration.
    SelfLearningMemory::with_storage(MemoryConfig::default(), durable.clone(), cache.clone())
}

fn single_failed_role(error: &Error) -> String {
    match error {
        Error::PartialDeletion { failures, .. } => {
            assert_eq!(failures.len(), 1, "expected exactly one failed tier");
            assert!(!failures.is_empty());
            failures
                .iter()
                .next()
                .map(|(role, message)| {
                    assert!(
                        message.contains("scripted delete failure"),
                        "backend error must be preserved, got {message}"
                    );
                    role.to_string()
                })
                .expect("one failure")
        }
        other => panic!("expected a partial deletion, got {other}"),
    }
}

#[tokio::test]
async fn partial_cache_delete_is_reported_and_retryable() {
    let durable = Arc::new(ScriptedBackend::new());
    let cache = Arc::new(ScriptedBackend::new());
    let episode = episode_started_days_ago(0);
    let id = episode.episode_id;
    durable.seed(episode.clone()).await;
    cache.seed(episode.clone()).await;

    let memory = memory_over(&durable, &cache);
    assert!(memory.get_episode(id).await.is_ok());

    cache.fail_next_delete();
    let error = memory
        .delete_episode(id)
        .await
        .expect_err("a cache-only failure must not report success");
    assert_eq!(single_failed_role(&error), "cache");
    assert!(cache.holds(id).await, "the failing tier still holds it");

    // The retry finishes the job on both tiers.
    memory
        .delete_episode(id)
        .await
        .expect("retry after recovery must complete");
    assert!(!durable.holds(id).await);
    assert!(!cache.holds(id).await);

    // A warm read and a fresh process both agree the episode is gone.
    let recovered = memory.get_episode(id).await;
    assert!(matches!(recovered, Err(Error::NotFound(missing)) if missing == id));
    let fresh = memory_over(&durable, &cache);
    let recovered = fresh.get_episode(id).await;
    assert!(matches!(recovered, Err(Error::NotFound(missing)) if missing == id));
}

#[tokio::test]
async fn partial_durable_delete_is_reported_and_retryable() {
    let durable = Arc::new(ScriptedBackend::new());
    let cache = Arc::new(ScriptedBackend::new());
    let episode = episode_started_days_ago(0);
    let id = episode.episode_id;
    durable.seed(episode.clone()).await;
    cache.seed(episode.clone()).await;

    let memory = memory_over(&durable, &cache);
    assert!(memory.get_episode(id).await.is_ok());

    durable.fail_next_delete();
    let error = memory
        .delete_episode(id)
        .await
        .expect_err("a durable-only failure must not report success");
    assert_eq!(single_failed_role(&error), "durable");

    memory
        .delete_episode(id)
        .await
        .expect("retry after recovery must complete");
    assert!(!durable.holds(id).await);
    assert!(!cache.holds(id).await);
    let fresh = memory_over(&durable, &cache);
    assert!(fresh.get_episode(id).await.is_err());
}

#[tokio::test]
async fn aliased_single_backend_is_deleted_once() {
    let redb = Arc::new(ScriptedBackend::new());
    let episode = episode_started_days_ago(0);
    let id = episode.episode_id;
    redb.seed(episode).await;

    let memory =
        SelfLearningMemory::with_storage(MemoryConfig::default(), redb.clone(), redb.clone());
    assert!(memory.get_episode(id).await.is_ok());
    memory
        .delete_episode(id)
        .await
        .expect("aliased single-backend delete succeeds");
    assert_eq!(redb.delete_calls(), 1, "one handle must delete once");

    // A failed delete is reported once, not duplicated per storage slot.
    redb.seed(episode_started_days_ago(1)).await;
    let seeded = redb
        .query_episodes_since(Utc::now() - Duration::days(7), Some(10))
        .await;
    let id = seeded.expect("seed visible")[0].episode_id;
    redb.fail_next_delete();
    let error = memory
        .delete_episode(id)
        .await
        .expect_err("failure must surface");
    assert_eq!(single_failed_role(&error), "storage");
}

#[tokio::test]
async fn unknown_episode_is_not_found_and_deletes_nothing() {
    let durable = Arc::new(ScriptedBackend::new());
    let cache = Arc::new(ScriptedBackend::new());
    let memory = memory_over(&durable, &cache);

    let missing = Uuid::new_v4();
    let error = memory
        .delete_episode(missing)
        .await
        .expect_err("unknown episode is not a deletion");
    assert!(matches!(error, Error::NotFound(id) if id == missing));
    assert_eq!(durable.delete_calls(), 0);
    assert_eq!(cache.delete_calls(), 0);
}

#[tokio::test]
async fn probe_failure_is_a_backend_error_not_not_found() {
    let durable = Arc::new(ScriptedBackend::new());
    let cache = Arc::new(ScriptedBackend::new());
    let memory = memory_over(&durable, &cache);

    durable.fail_next_get();
    cache.fail_next_get();
    let error = memory
        .delete_episode(Uuid::new_v4())
        .await
        .expect_err("a backend failure is not an unknown episode");
    assert!(
        matches!(error, Error::Storage(ref message) if message.contains("scripted read failure")),
        "backend error must survive the existence probe, got {error}"
    );
    assert_eq!(durable.delete_calls(), 0);
    assert_eq!(cache.delete_calls(), 0);
}

#[tokio::test]
async fn retention_reports_partial_deletion_and_does_not_count_it() {
    let durable = Arc::new(ScriptedBackend::new());
    let cache = Arc::new(ScriptedBackend::new());
    let episode = episode_started_days_ago(2);
    let id = episode.episode_id;
    durable.seed(episode.clone()).await;
    cache.seed(episode).await;

    let memory = memory_over(&durable, &cache);
    let policy = EpisodeRetentionPolicy {
        criterion: RetentionCriterion::AgeBased,
        max_age_days: 1,
        cleanup_batch_size: 10,
        max_episodes: 10,
        ..EpisodeRetentionPolicy::default()
    };

    cache.fail_next_delete();
    let result = memory
        .cleanup_episodes(&policy)
        .await
        .expect("cleanup reports per-episode errors instead of failing");
    assert_eq!(result.deleted, 0, "an incomplete delete is not a delete");
    assert!(result.deleted_ids.is_empty());
    assert!(
        result
            .errors
            .iter()
            .any(|message| message.contains("incomplete deletion")),
        "retention must expose the incomplete outcome, got {:?}",
        result.errors
    );

    // The retry is a normal retention pass and completes the deletion.
    let result = memory
        .cleanup_episodes(&policy)
        .await
        .expect("retention pass");
    assert_eq!(result.deleted, 1);
    assert_eq!(result.deleted_ids, vec![id]);
    assert!(!durable.holds(id).await);
    assert!(!cache.holds(id).await);
}
