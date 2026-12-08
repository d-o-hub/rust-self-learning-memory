//! Rebuild retryability tests (issue #1331, criterion 3).
//!
//! Pins "a failed rebuild can be retried without skipping a page" for both
//! failure kinds the paging loop can hit: a page *query* error (the run returns
//! `Err`) and a per-episode *store* error (the run stops before the failed
//! page). Both must leave a checkpoint that describes what was actually
//! rescanned, so neither a rebuild retry nor an incremental retry can skip the
//! rows the failure stranded.
//!
//! The source double also plays the cache role, like `sync_watermark.rs`, so no
//! real backend is needed for the failure injection.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use do_memory_core::storage::{StorageBackend, StorageBackendCapabilities, SyncWatermarkBackend};
use do_memory_core::sync::{StorageSynchronizer, SyncDestination, SyncMode};
use do_memory_core::{Episode, Error, Result, TaskContext, TaskType};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use uuid::Uuid;

// ============================================================================
// Test double
// ============================================================================

/// Scripted backend that serves keyset pages, stores episodes, and keeps one
/// durable checkpoint per [`SyncDestination`].
///
/// `load_sync_watermark`/`save_sync_watermark` are keyed by destination exactly
/// as the real backends are (issue #1331), so the absence of cross-destination
/// leakage is observable rather than assumed.
struct ScriptedSource {
    items: Vec<(Episode, DateTime<Utc>)>,
    /// Durable checkpoint per destination.
    persisted: Mutex<HashMap<SyncDestination, DateTime<Utc>>>,
    /// The `since` each page query was called with, in call order: the first
    /// entry of a run is the watermark that run started from.
    starts: Mutex<Vec<DateTime<Utc>>>,
    queries: AtomicUsize,
    /// Let this many page queries succeed, then fail every later one.
    fail_after_pages: AtomicUsize,
    fail_store_for: Mutex<Option<Uuid>>,
    stored: Mutex<HashMap<Uuid, Episode>>,
}

impl ScriptedSource {
    fn new(items: Vec<(Episode, DateTime<Utc>)>) -> Self {
        Self {
            items,
            persisted: Mutex::new(HashMap::new()),
            starts: Mutex::new(Vec::new()),
            queries: AtomicUsize::new(0),
            fail_after_pages: AtomicUsize::new(usize::MAX),
            fail_store_for: Mutex::new(None),
            stored: Mutex::new(HashMap::new()),
        }
    }

    /// Seed a durable checkpoint, as a previous sync of the cache being replaced
    /// would have left it.
    fn seed_checkpoint(&self, destination: &SyncDestination, watermark: DateTime<Utc>) {
        self.persisted.lock().insert(destination.clone(), watermark);
    }

    /// The durable checkpoint of `destination`, as a restarted process reads it.
    fn persisted_watermark(&self, destination: &SyncDestination) -> Option<DateTime<Utc>> {
        self.persisted.lock().get(destination).copied()
    }

    /// Start watermark of every page query since the last [`Self::reset_queries`].
    fn query_starts(&self) -> Vec<DateTime<Utc>> {
        self.starts.lock().clone()
    }

    /// Forget the per-run tooling so the next run can be asserted alone,
    /// including the count of pages still allowed to succeed.
    fn reset_run(&self, successes: usize) {
        self.starts.lock().clear();
        self.queries.store(0, Ordering::SeqCst);
        self.fail_after_pages.store(successes, Ordering::SeqCst);
    }

    fn fail_store_for(&self, episode_id: Uuid) {
        *self.fail_store_for.lock() = Some(episode_id);
    }

    fn heal_stores(&self) {
        *self.fail_store_for.lock() = None;
    }

    fn contains(&self, id: Uuid) -> bool {
        self.stored.lock().contains_key(&id)
    }
}

#[async_trait]
impl SyncWatermarkBackend for ScriptedSource {
    async fn query_episodes_modified_since(
        &self,
        since: DateTime<Utc>,
        cursor: Option<(DateTime<Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<(Episode, DateTime<Utc>)>> {
        let call = self.queries.fetch_add(1, Ordering::SeqCst) + 1;
        if call > self.fail_after_pages.load(Ordering::SeqCst) {
            return Err(do_memory_core::Error::Storage(
                "scripted page failure".to_string(),
            ));
        }
        self.starts.lock().push(since);

        let limit = do_memory_core::apply_query_limit(limit);
        let mut page: Vec<(Episode, DateTime<Utc>)> = self
            .items
            .iter()
            .filter(|(_, modified_at)| *modified_at >= since)
            .filter(|(episode, modified_at)| match cursor {
                Some((cursor_at, cursor_id)) => {
                    (*modified_at, episode.episode_id) > (cursor_at, cursor_id)
                }
                None => true,
            })
            .cloned()
            .collect();
        page.sort_by_key(|a| (a.1, a.0.episode_id));
        page.truncate(limit);
        Ok(page)
    }
}

impl StorageBackendCapabilities for ScriptedSource {}

#[async_trait]
impl StorageBackend for ScriptedSource {
    async fn store_episode(&self, episode: &Episode) -> Result<()> {
        if *self.fail_store_for.lock() == Some(episode.episode_id) {
            return Err(do_memory_core::Error::Storage(
                "scripted store failure".to_string(),
            ));
        }
        self.stored
            .lock()
            .insert(episode.episode_id, episode.clone());
        Ok(())
    }

    async fn get_episode(&self, id: Uuid) -> Result<Option<Episode>> {
        Ok(self.stored.lock().get(&id).cloned())
    }

    async fn delete_episode(&self, id: Uuid) -> Result<()> {
        self.stored.lock().remove(&id);
        Ok(())
    }

    async fn store_pattern(&self, _pattern: &do_memory_core::Pattern) -> Result<()> {
        Err(Error::capability_unavailable("store_pattern"))
    }

    async fn get_pattern(
        &self,
        _id: do_memory_core::episode::PatternId,
    ) -> Result<Option<do_memory_core::Pattern>> {
        Err(Error::capability_unavailable("get_pattern"))
    }

    async fn store_heuristic(&self, _heuristic: &do_memory_core::Heuristic) -> Result<()> {
        Err(Error::capability_unavailable("store_heuristic"))
    }

    async fn get_heuristic(&self, _id: Uuid) -> Result<Option<do_memory_core::Heuristic>> {
        Err(Error::capability_unavailable("get_heuristic"))
    }

    async fn query_episodes_since(
        &self,
        _since: DateTime<Utc>,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        Err(Error::capability_unavailable("query_episodes_since"))
    }

    async fn query_episodes_by_metadata(
        &self,
        _key: &str,
        _value: &str,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        Err(Error::capability_unavailable("query_episodes_by_metadata"))
    }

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

    async fn load_sync_watermark(
        &self,
        destination: &SyncDestination,
    ) -> Result<Option<DateTime<Utc>>> {
        Ok(self.persisted.lock().get(destination).copied())
    }

    async fn save_sync_watermark(
        &self,
        destination: &SyncDestination,
        watermark: DateTime<Utc>,
    ) -> Result<()> {
        self.persisted.lock().insert(destination.clone(), watermark);
        Ok(())
    }
}

// ============================================================================
// Fixtures
// ============================================================================

/// Four episodes on distinct, strictly increasing modification times.
fn four_records(now: DateTime<Utc>) -> Vec<(Episode, DateTime<Utc>)> {
    (0..4)
        .map(|i| {
            let episode = Episode::new(
                format!("Task {i}"),
                TaskContext::default(),
                TaskType::Testing,
            );
            (episode, now + chrono::Duration::milliseconds(i + 1))
        })
        .collect()
}

// ============================================================================
// Issue #1331 criterion 3 - a failed rebuild is retryable
// ============================================================================

#[tokio::test]
async fn should_rebuild_from_the_requested_baseline_despite_a_checkpoint() {
    // Given: a destination whose checkpoint already reached the newest row, and
    // an empty cache that replaces the one that wrote it
    let now = Utc::now();
    let items = four_records(now);
    let ids: Vec<Uuid> = items
        .iter()
        .map(|(episode, _)| episode.episode_id)
        .collect();
    let destination = SyncDestination::new("cache-a").unwrap();
    let source = Arc::new(ScriptedSource::new(items.clone()));
    source.seed_checkpoint(&destination, items[3].1);
    let baseline = now - chrono::Duration::milliseconds(1);

    let sync = StorageSynchronizer::new(source.clone(), source.clone())
        .with_destination(destination.clone())
        .with_page_size(2);

    // When: the replacement cache is rebuilt explicitly
    let stats = sync.rebuild_cache(baseline).await.unwrap();

    // Then: every row is rescanned from the baseline, none from the checkpoint
    assert_eq!(
        stats.episodes_synced, 4,
        "issue #1331: a rebuild must not resume from the checkpoint it replaces"
    );
    assert_eq!(stats.errors, 0);
    assert_eq!(
        source.query_starts().first().copied(),
        Some(baseline),
        "the rebuild must start at the requested baseline"
    );
    for id in &ids {
        assert!(
            source.contains(*id),
            "episode {id} must be in the rebuilt cache"
        );
    }
    assert_eq!(
        source.persisted_watermark(&destination),
        Some(items[3].1),
        "the completed rebuild ends at the last page"
    );
}

#[tokio::test]
async fn should_retry_a_rebuild_after_a_page_query_failure_without_skipping_a_page() {
    // Given: a rebuild whose second page query fails, on a destination whose
    // checkpoint reached the newest row
    let now = Utc::now();
    let items = four_records(now);
    let ids: Vec<Uuid> = items
        .iter()
        .map(|(episode, _)| episode.episode_id)
        .collect();
    let destination = SyncDestination::new("cache-a").unwrap();
    let source = Arc::new(ScriptedSource::new(items.clone()));
    source.seed_checkpoint(&destination, items[3].1);
    source.reset_run(1);
    let baseline = now - chrono::Duration::milliseconds(1);

    let sync = StorageSynchronizer::new(source.clone(), source.clone())
        .with_destination(destination.clone())
        .with_page_size(2);

    // When: the rebuild fails mid-way
    let failed = sync.rebuild_cache(baseline).await;

    // Then: the error surfaces, page 1 is cached, and the checkpoint describes
    // the rescan that actually happened - not the stale value it replaced
    assert!(failed.is_err(), "a failed page must surface as an error");
    assert!(source.contains(ids[0]) && source.contains(ids[1]));
    assert!(!source.contains(ids[2]) && !source.contains(ids[3]));
    assert_eq!(
        source.persisted_watermark(&destination),
        Some(items[1].1),
        "issue #1331: the failed rebuild must leave the checkpoint of its last completed page"
    );

    // When: the source heals and the rebuild is retried
    source.reset_run(usize::MAX);
    let retried = sync.rebuild_cache(baseline).await.unwrap();

    // Then: the interrupted page and everything after it are delivered
    assert_eq!(retried.errors, 0);
    assert_eq!(source.query_starts().first().copied(), Some(baseline));
    for id in &ids {
        assert!(
            source.contains(*id),
            "issue #1331: episode {id} must be cached after the retried rebuild"
        );
    }
    assert_eq!(source.persisted_watermark(&destination), Some(items[3].1));
}

#[tokio::test]
async fn should_retry_a_rebuild_after_a_store_failure_without_skipping_a_page() {
    // Given: a rebuild whose first page cannot be fully written
    let now = Utc::now();
    let items = four_records(now);
    let ids: Vec<Uuid> = items
        .iter()
        .map(|(episode, _)| episode.episode_id)
        .collect();
    let destination = SyncDestination::new("cache-a").unwrap();
    let source = Arc::new(ScriptedSource::new(items.clone()));
    source.seed_checkpoint(&destination, items[3].1);
    source.fail_store_for(ids[1]);
    let baseline = now - chrono::Duration::milliseconds(1);

    let sync = StorageSynchronizer::new(source.clone(), source.clone())
        .with_destination(destination.clone())
        .with_page_size(2);

    // When: the first page is rejected by the cache
    let stats = sync.rebuild_cache(baseline).await.unwrap();

    // Then: the failure is counted and no page is recorded as complete
    assert_eq!(stats.errors, 1, "the rejected store must be counted once");
    assert_eq!(stats.episodes_synced, 1);
    assert_eq!(
        source.persisted_watermark(&destination),
        Some(baseline),
        "issue #1331: an unfinished page must leave the rebuild checkpoint at the baseline"
    );
    assert!(source.contains(ids[0]));
    assert!(!source.contains(ids[1]));

    // When: the cache heals and an *incremental* run retries from the checkpoint
    source.heal_stores();
    source.reset_run(usize::MAX);
    let retried = sync
        .sync_all_recent_episodes_with_mode(baseline, SyncMode::Incremental)
        .await
        .unwrap();

    // Then: the stranded page is re-delivered, so nothing is skipped
    assert_eq!(retried.errors, 0);
    assert_eq!(
        source.query_starts().first().copied(),
        Some(baseline),
        "the failed page's rows must be rescanned, not skipped"
    );
    for id in &ids {
        assert!(
            source.contains(*id),
            "issue #1331: episode {id} must be cached after the retry"
        );
    }
}
