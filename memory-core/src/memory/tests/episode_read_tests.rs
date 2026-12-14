//! Read-path truth: a tier that cannot answer is not a missing episode (issue #1380).
//!
//! Pins that only a confirmed miss from every tier yields `Error::NotFound`, that
//! an unreadable tier propagates its own storage error when nothing served the
//! record, and that a cache failure still falls through to a durable hit with the
//! cache write-back kept.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::Episode;
use crate::error::Error;
use crate::memory::SelfLearningMemory;
use crate::storage::TestStubBackend as StubBackend;
use crate::storage::{StorageBackend, StorageBackendCapabilities};
use crate::types::{MemoryConfig, TaskContext, TaskType};

/// One storage tier with a scripted answer: the stored episode, a read failure,
/// or a confirmed miss. Counts the write-backs a successful read triggers.
///
/// The crate-shared [`StubBackend`] supplies the parts of the trait this test
/// does not exercise, so only the read contract under test is spelled out here.
struct ScriptedTier {
    noop: StubBackend,
    episodes: Mutex<HashMap<Uuid, Episode>>,
    /// Message of the error every read returns, or `None` for a working tier.
    failure: Option<&'static str>,
    writes: AtomicUsize,
}

impl ScriptedTier {
    fn new() -> Self {
        Self {
            noop: StubBackend,
            episodes: Mutex::new(HashMap::new()),
            failure: None,
            writes: AtomicUsize::new(0),
        }
    }

    /// A tier that cannot answer; `message` names it in the returned error.
    fn failing(message: &'static str) -> Self {
        Self {
            failure: Some(message),
            ..Self::new()
        }
    }

    async fn seed(&self, episode: Episode) {
        self.episodes
            .lock()
            .await
            .insert(episode.episode_id, episode);
    }

    fn writes(&self) -> usize {
        self.writes.load(Ordering::SeqCst)
    }
}

impl StorageBackendCapabilities for ScriptedTier {}

#[async_trait]
impl StorageBackend for ScriptedTier {
    async fn store_episode(&self, episode: &Episode) -> crate::Result<()> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        self.seed(episode.clone()).await;
        Ok(())
    }

    async fn get_episode(&self, id: Uuid) -> crate::Result<Option<Episode>> {
        if let Some(message) = self.failure {
            return Err(Error::Storage(message.to_string()));
        }
        Ok(self.episodes.lock().await.get(&id).cloned())
    }

    async fn delete_episode(&self, id: Uuid) -> crate::Result<()> {
        self.noop.delete_episode(id).await
    }

    async fn store_pattern(&self, pattern: &crate::Pattern) -> crate::Result<()> {
        self.noop.store_pattern(pattern).await
    }

    async fn get_pattern(&self, id: crate::PatternId) -> crate::Result<Option<crate::Pattern>> {
        self.noop.get_pattern(id).await
    }

    async fn store_heuristic(&self, heuristic: &crate::Heuristic) -> crate::Result<()> {
        self.noop.store_heuristic(heuristic).await
    }

    async fn get_heuristic(&self, id: Uuid) -> crate::Result<Option<crate::Heuristic>> {
        self.noop.get_heuristic(id).await
    }

    async fn query_episodes_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        limit: Option<usize>,
    ) -> crate::Result<Vec<Episode>> {
        self.noop.query_episodes_since(since, limit).await
    }

    async fn query_episodes_by_metadata(
        &self,
        key: &str,
        value: &str,
        limit: Option<usize>,
    ) -> crate::Result<Vec<Episode>> {
        self.noop
            .query_episodes_by_metadata(key, value, limit)
            .await
    }

    async fn store_embedding(&self, id: &str, embedding: Vec<f32>) -> crate::Result<()> {
        self.noop.store_embedding(id, embedding).await
    }

    async fn get_embedding(&self, id: &str) -> crate::Result<Option<Vec<f32>>> {
        self.noop.get_embedding(id).await
    }

    async fn delete_embedding(&self, id: &str) -> crate::Result<bool> {
        self.noop.delete_embedding(id).await
    }

    async fn store_embeddings_batch(
        &self,
        embeddings: Vec<(String, Vec<f32>)>,
    ) -> crate::Result<()> {
        self.noop.store_embeddings_batch(embeddings).await
    }

    async fn get_embeddings_batch(&self, ids: &[String]) -> crate::Result<Vec<Option<Vec<f32>>>> {
        self.noop.get_embeddings_batch(ids).await
    }
}

/// Both slots filled keeps the tiers distinct; each test scripts one of them.
fn memory_over(durable: &Arc<ScriptedTier>, cache: &Arc<ScriptedTier>) -> SelfLearningMemory {
    SelfLearningMemory::with_storage(MemoryConfig::default(), durable.clone(), cache.clone())
}

fn episode(task: &str) -> Episode {
    Episode::new(task.to_string(), TaskContext::default(), TaskType::Testing)
}

#[tokio::test]
async fn an_unreadable_cache_tier_is_a_storage_error_not_a_missing_episode() {
    // Nothing else can serve the record, so the failed read must surface: a
    // confirmed absence is not available.
    let durable = Arc::new(ScriptedTier::new());
    let cache = Arc::new(ScriptedTier::failing("scripted cache tier down"));
    let memory = memory_over(&durable, &cache);

    let result = memory.get_episode(Uuid::new_v4()).await;

    assert!(
        matches!(
            &result,
            Err(Error::Storage(message)) if message.contains("scripted cache tier down")
        ),
        "a failed cache read must surface as the cache's own error, got {result:?}"
    );
}

#[tokio::test]
async fn an_unreadable_durable_tier_is_a_storage_error_not_a_missing_episode() {
    let durable = Arc::new(ScriptedTier::failing("scripted durable tier down"));
    let cache = Arc::new(ScriptedTier::new());
    let memory = memory_over(&durable, &cache);

    let result = memory.get_episode(Uuid::new_v4()).await;

    assert!(
        matches!(
            &result,
            Err(Error::Storage(message)) if message.contains("scripted durable tier down")
        ),
        "a failed durable read must surface as the durable tier's own error, got {result:?}"
    );
}

#[tokio::test]
async fn a_cache_failure_still_falls_through_to_a_durable_hit() {
    let durable = Arc::new(ScriptedTier::new());
    let cache = Arc::new(ScriptedTier::failing("scripted cache tier down"));
    let stored = episode("served by the durable tier");
    durable.seed(stored.clone()).await;
    let memory = memory_over(&durable, &cache);

    let result = memory.get_episode(stored.episode_id).await;

    assert!(
        matches!(
            &result,
            Ok(episode) if episode.task_description == "served by the durable tier"
        ),
        "a readable durable tier serves the record, got {result:?}"
    );
    assert_eq!(
        cache.writes(),
        1,
        "a durable hit must still backfill the cache (WG-204)"
    );
}

#[tokio::test]
async fn a_confirmed_miss_from_every_tier_is_not_found() {
    let durable = Arc::new(ScriptedTier::new());
    let cache = Arc::new(ScriptedTier::new());
    let memory = memory_over(&durable, &cache);
    let missing = Uuid::new_v4();

    let result = memory.get_episode(missing).await;

    assert!(
        matches!(&result, Err(Error::NotFound(id)) if *id == missing),
        "only a confirmed miss may read as NotFound, got {result:?}"
    );
}

#[tokio::test]
async fn two_failing_tiers_report_the_first_failure_in_read_order() {
    let durable = Arc::new(ScriptedTier::failing("scripted durable tier down"));
    let cache = Arc::new(ScriptedTier::failing("scripted cache tier down"));
    let memory = memory_over(&durable, &cache);

    let result = memory.get_episode(Uuid::new_v4()).await;

    assert!(
        matches!(
            &result,
            Err(Error::Storage(message)) if message.contains("scripted cache tier down")
        ),
        "two failed reads cannot confirm absence; the first failure is reported, got {result:?}"
    );
}
