//! Scripted storage double shared by the incremental-sync integration tests.
//!
//! One type serves both roles a sync test needs: the source that answers
//! `query_episodes_modified_since` with scripted keyset pages, and the cache
//! that receives the writes. The `sync_*` files used to carry their own copy,
//! diverging only in which failures they injected, so every injection lives
//! here and stays inert until a test arms it.
//!
//! Paging reproduces the backend contract step for step — keep rows at or after
//! `since`, then strictly after the `(modified_at, episode_id)` cursor, order by
//! that keyset, truncate to the page — because the keyset tests fail on a double
//! that drops any step. Scrambled delivery reproduces the real Turso row
//! mapping, which orders on the raw `modified_at_ms` but returns a timestamp
//! derived from it, so the synchronizer's own normalisation stays load-bearing
//! instead of invisible against an already-ordered double.
//!
//! Each test binary uses a different subset of this module, hence the
//! module-wide dead-code allowance.
#![allow(dead_code)]

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use do_memory_core::storage::{StorageBackend, StorageBackendCapabilities, SyncWatermarkBackend};
use do_memory_core::sync::SyncDestination;
use do_memory_core::{Episode, Error, Result, TaskContext, TaskType};
use do_memory_storage_redb::RedbStorage;
use do_memory_storage_turso::TursoStorage;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tempfile::TempDir;
use uuid::Uuid;

/// Build the episode shape the sync path reads, described as `Task {label}`.
pub fn scripted_episode(label: &str) -> Episode {
    Episode::new(
        format!("Task {label}"),
        TaskContext::default(),
        TaskType::Testing,
    )
}

/// Source and cache double: scripted keyset pages, in-memory episodes, and one
/// durable checkpoint per [`SyncDestination`].
///
/// It implements both optional traits a synchronizer asks for, so a single
/// instance can play the durable source, the cache, or — as in the rebuild
/// tests — both at once.
pub struct ScriptedBackend {
    /// Scripted `(episode, modified_at)` rows the page query reads.
    items: Vec<(Episode, DateTime<Utc>)>,
    /// Episodes this backend accepted, i.e. its cache contents.
    stored: Mutex<HashMap<Uuid, Episode>>,
    /// Every id handed to a write, in arrival order, duplicates included.
    written: Mutex<Vec<Uuid>>,
    /// Cursor of each page query since the last [`Self::reset_queries`].
    cursors: Mutex<Vec<Option<(DateTime<Utc>, Uuid)>>>,
    /// `since` of each page query since the last reset: the first entry of a run
    /// is the watermark that run started from.
    starts: Mutex<Vec<DateTime<Utc>>>,
    /// Last persisted watermark per destination, i.e. the durable checkpoint.
    persisted: Mutex<HashMap<SyncDestination, DateTime<Utc>>>,
    /// Whether the checkpoint methods persist at all. `false` reproduces a
    /// source without durable metadata: reads report `Ok(None)` and saves are
    /// accepted as no-ops, so an incremental run cannot resume across processes.
    durable_watermarks: bool,
    /// Deliver each page in reverse keyset order, the order guarantee the real
    /// row mapping does *not* give.
    scrambled: bool,
    /// Ids that poison their whole batch chunk, mirroring redb's single write
    /// transaction, which never commits on a per-item error.
    fail_batch_ids: Mutex<HashSet<Uuid>>,
    /// Single id whose per-item store fails until [`Self::heal_stores`].
    fail_store_for: Mutex<Option<Uuid>>,
    /// Page queries attempted, failed ones included.
    page_queries: AtomicUsize,
    /// Let this many page queries succeed, then fail every later one.
    fail_after_pages: AtomicUsize,
    batch_calls: AtomicUsize,
    store_calls: AtomicUsize,
    saves: AtomicUsize,
}

impl ScriptedBackend {
    /// Build a source with durable checkpoints and no injected failure.
    pub fn new(items: Vec<(Episode, DateTime<Utc>)>) -> Self {
        Self::with_scramble(items, false)
    }

    /// Build a source that returns each page in reverse keyset order.
    pub fn scrambled(items: Vec<(Episode, DateTime<Utc>)>) -> Self {
        Self::with_scramble(items, true)
    }

    fn with_scramble(items: Vec<(Episode, DateTime<Utc>)>, scrambled: bool) -> Self {
        Self {
            items,
            stored: Mutex::new(HashMap::new()),
            written: Mutex::new(Vec::new()),
            cursors: Mutex::new(Vec::new()),
            starts: Mutex::new(Vec::new()),
            persisted: Mutex::new(HashMap::new()),
            durable_watermarks: true,
            scrambled,
            fail_batch_ids: Mutex::new(HashSet::new()),
            fail_store_for: Mutex::new(None),
            page_queries: AtomicUsize::new(0),
            fail_after_pages: AtomicUsize::new(usize::MAX),
            batch_calls: AtomicUsize::new(0),
            store_calls: AtomicUsize::new(0),
            saves: AtomicUsize::new(0),
        }
    }

    /// Drop durable metadata, so checkpoints are never loaded or stored.
    #[must_use]
    pub fn without_durable_watermarks(mut self) -> Self {
        self.durable_watermarks = false;
        self
    }

    /// Let `successes` page queries succeed, then fail every later one.
    pub fn fail_after(&self, successes: usize) {
        self.fail_after_pages.store(successes, Ordering::SeqCst);
    }

    /// Clear every injected failure, leaving counters and writes untouched.
    pub fn heal(&self) {
        self.fail_after_pages.store(usize::MAX, Ordering::SeqCst);
        *self.fail_store_for.lock() = None;
        self.fail_batch_ids.lock().clear();
    }

    /// Make the per-item store of `episode_id` fail until healed.
    pub fn fail_store_for(&self, episode_id: Uuid) {
        *self.fail_store_for.lock() = Some(episode_id);
    }

    /// Clear the per-item store failure only.
    pub fn heal_stores(&self) {
        *self.fail_store_for.lock() = None;
    }

    /// Reject the batch chunk that contains `episode_id` until healed.
    pub fn fail_batch_for(&self, episode_id: Uuid) {
        self.fail_batch_ids.lock().insert(episode_id);
    }

    /// Seed a durable checkpoint, as a previous sync of a replaced cache would
    /// have left it.
    pub fn seed_checkpoint(&self, destination: &SyncDestination, watermark: DateTime<Utc>) {
        self.persisted.lock().insert(destination.clone(), watermark);
    }

    /// The durable checkpoint of `destination`, as a restarted process reads it.
    pub fn persisted_watermark(&self, destination: &SyncDestination) -> Option<DateTime<Utc>> {
        self.persisted.lock().get(destination).copied()
    }

    /// `save_sync_watermark` calls that actually persisted.
    pub fn save_calls(&self) -> usize {
        self.saves.load(Ordering::SeqCst)
    }

    /// Cursor seen by each page query of the current run.
    pub fn page_cursors(&self) -> Vec<Option<(DateTime<Utc>, Uuid)>> {
        self.cursors.lock().clone()
    }

    /// Start watermark of each page query since the last reset.
    pub fn query_starts(&self) -> Vec<DateTime<Utc>> {
        self.starts.lock().clone()
    }

    /// Page queries attempted since the last [`Self::reset_run`].
    pub fn page_queries(&self) -> usize {
        self.page_queries.load(Ordering::SeqCst)
    }

    /// Forget the per-run query log so the next run can be asserted alone.
    pub fn reset_queries(&self) {
        self.cursors.lock().clear();
        self.starts.lock().clear();
    }

    /// Reset the per-run tooling: query log, page counter, and how many pages
    /// may still succeed.
    pub fn reset_run(&self, successes: usize) {
        self.reset_queries();
        self.page_queries.store(0, Ordering::SeqCst);
        self.fail_after(successes);
    }

    /// Every id handed to a write, in arrival order, duplicates included.
    pub fn deliveries(&self) -> Vec<Uuid> {
        self.written.lock().clone()
    }

    /// Whether `episode_id` is in this backend's episode map.
    pub fn contains(&self, episode_id: Uuid) -> bool {
        self.stored.lock().contains_key(&episode_id)
    }

    /// Batch write calls, i.e. the synchronizer's fast path.
    pub fn batch_calls(&self) -> usize {
        self.batch_calls.load(Ordering::SeqCst)
    }

    /// Per-item `store_episode` calls, i.e. the synchronizer's fallback path.
    pub fn store_calls(&self) -> usize {
        self.store_calls.load(Ordering::SeqCst)
    }

    /// Zero the write counters so a retry run can be asserted on its own.
    pub fn reset_counters(&self) {
        self.batch_calls.store(0, Ordering::SeqCst);
        self.store_calls.store(0, Ordering::SeqCst);
    }
}

#[async_trait]
impl SyncWatermarkBackend for ScriptedBackend {
    async fn query_episodes_modified_since(
        &self,
        since: DateTime<Utc>,
        cursor: Option<(DateTime<Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<(Episode, DateTime<Utc>)>> {
        self.cursors.lock().push(cursor);
        let call = self.page_queries.fetch_add(1, Ordering::SeqCst) + 1;
        if call > self.fail_after_pages.load(Ordering::SeqCst) {
            return Err(Error::Storage("scripted page failure".to_string()));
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
        if self.scrambled {
            page.reverse();
        }
        Ok(page)
    }
}

/// The scripted backend advertises no optional capability: it is a test double.
impl StorageBackendCapabilities for ScriptedBackend {}

#[async_trait]
impl StorageBackend for ScriptedBackend {
    async fn store_episode(&self, episode: &Episode) -> Result<()> {
        self.store_calls.fetch_add(1, Ordering::SeqCst);
        if *self.fail_store_for.lock() == Some(episode.episode_id)
            || self.fail_batch_ids.lock().contains(&episode.episode_id)
        {
            return Err(Error::Storage(format!(
                "scripted store rejected episode {}",
                episode.episode_id
            )));
        }
        self.written.lock().push(episode.episode_id);
        self.stored
            .lock()
            .insert(episode.episode_id, episode.clone());
        Ok(())
    }

    async fn store_episodes_batch(&self, episodes: &[Episode]) -> Result<()> {
        self.batch_calls.fetch_add(1, Ordering::SeqCst);
        // All-or-nothing, like a single rolled-back write transaction: one
        // rejected id aborts the chunk and writes nothing, so the caller's
        // per-item fallback is the only path that recovers the good episodes.
        let rejected: Vec<Uuid> = {
            let fail_store_for = *self.fail_store_for.lock();
            let fail_batch_ids = self.fail_batch_ids.lock();
            episodes
                .iter()
                .filter(|episode| {
                    fail_store_for == Some(episode.episode_id)
                        || fail_batch_ids.contains(&episode.episode_id)
                })
                .map(|episode| episode.episode_id)
                .collect()
        };
        if !rejected.is_empty() {
            return Err(Error::Storage(format!(
                "scripted batch rejected {rejected:?}"
            )));
        }
        let mut written = self.written.lock();
        let mut stored = self.stored.lock();
        for episode in episodes {
            written.push(episode.episode_id);
            stored.insert(episode.episode_id, episode.clone());
        }
        Ok(())
    }

    async fn get_episode(&self, id: Uuid) -> Result<Option<Episode>> {
        Ok(self.stored.lock().get(&id).cloned())
    }

    async fn delete_episode(&self, id: Uuid) -> Result<()> {
        self.stored.lock().remove(&id);
        Ok(())
    }

    async fn load_sync_watermark(
        &self,
        destination: &SyncDestination,
    ) -> Result<Option<DateTime<Utc>>> {
        if !self.durable_watermarks {
            return Ok(None);
        }
        Ok(self.persisted.lock().get(destination).copied())
    }

    async fn save_sync_watermark(
        &self,
        destination: &SyncDestination,
        watermark: DateTime<Utc>,
    ) -> Result<()> {
        if !self.durable_watermarks {
            return Ok(());
        }
        self.saves.fetch_add(1, Ordering::SeqCst);
        self.persisted.lock().insert(destination.clone(), watermark);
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
}

// ============================================================================
// Real-backend fixtures (issue #1331)
// ============================================================================

/// A Turso source backed by a local file database.
pub async fn create_test_turso() -> anyhow::Result<(TursoStorage, TempDir)> {
    let dir = TempDir::new()?;
    let db_path = dir.path().join("test_turso.db");

    let db = libsql::Builder::new_local(&db_path)
        .build()
        .await
        .map_err(|e| anyhow::anyhow!("Failed to create test database: {e}"))?;

    let storage = TursoStorage::from_database(db)?;
    storage.initialize_schema().await?;
    Ok((storage, dir))
}

/// An empty redb cache.
pub async fn create_test_redb() -> anyhow::Result<(RedbStorage, TempDir)> {
    let dir = TempDir::new()?;
    let storage = RedbStorage::new(&dir.path().join("test.redb"))
        .await
        .map_err(|e| anyhow::anyhow!("Failed to create redb storage: {e}"))?;
    Ok((storage, dir))
}

/// Write `count` records with strictly increasing modification times.
///
/// Returns the ids in write order. Turso stamps `modified_at` at write time, so
/// a short sleep keeps the watermarks distinct instead of collapsing them into
/// one millisecond.
pub async fn seed_records(turso: &TursoStorage, count: usize) -> anyhow::Result<Vec<Uuid>> {
    let mut ids = Vec::with_capacity(count);
    for i in 0..count {
        if i > 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let mut episode = Episode::new(
            format!("Task {i}"),
            TaskContext::default(),
            TaskType::Testing,
        );
        // An old `start_time` must not matter: the watermark query is keyed on
        // `modified_at`, not on the episode's own timestamps.
        episode.start_time = Utc::now() - chrono::Duration::hours(2);
        ids.push(episode.episode_id);
        turso.store_episode(&episode).await?;
    }
    Ok(ids)
}

/// The `(episode_id, modified_at)` rows the source currently holds, ascending.
pub async fn source_rows(turso: &TursoStorage) -> anyhow::Result<Vec<(Uuid, DateTime<Utc>)>> {
    Ok(turso
        .query_episodes_modified_since(DateTime::<Utc>::UNIX_EPOCH, None, Some(1000))
        .await?
        .into_iter()
        .map(|(episode, modified_at)| (episode.episode_id, modified_at))
        .collect())
}

/// A baseline watermark that includes every seeded record.
pub fn baseline() -> DateTime<Utc> {
    Utc::now() - chrono::Duration::hours(3)
}
