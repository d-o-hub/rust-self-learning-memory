//! In-memory doubles for the `storage sync` tests (issue #1330).
//!
//! Shared by `sync_tests.rs`: one backend type stands in for the durable source,
//! the cache, or both, so no Turso or redb instance is required.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use do_memory_core::episode::PatternId;
use do_memory_core::semantic::EpisodeSummary;
use do_memory_core::sync::{EpisodeSyncChange, SyncDestination};
use do_memory_core::{
    Episode, Error, Heuristic, Pattern, Result, StorageBackend, StorageBackendCapabilities,
    TaskContext, TaskType,
};
use uuid::Uuid;

use super::commands::execute_sync;
use super::sync::SyncOptions;
use super::sync_result::SyncResult;

// ---------------------------------------------------------------------------
// Doubles
// ---------------------------------------------------------------------------

pub(super) fn unsupported<T>() -> Result<T> {
    Err(Error::capability_unavailable("unused in sync tests"))
}

/// In-memory backend that can act as the durable source, the cache, or both.
///
/// `rows` is the modification log the paged query answers from; `episodes` is
/// what the backend holds, so the destination side can be inspected. Batch
/// writes are all-or-nothing like redb's single transaction, which is what makes
/// the failed-page resume deterministic.
pub(super) struct FakeBackend {
    rows: Mutex<Vec<(Episode, DateTime<Utc>)>>,
    deletion_rows: Mutex<Vec<(Uuid, DateTime<Utc>)>>,
    episodes: Mutex<HashMap<Uuid, Episode>>,
    deleted: Mutex<Vec<Uuid>>,
    pub(super) patterns: Mutex<HashMap<PatternId, Pattern>>,
    pub(super) heuristics: Mutex<HashMap<Uuid, Heuristic>>,
    pub(super) summaries: Mutex<HashMap<Uuid, EpisodeSummary>>,
    /// Durable checkpoint per destination cache (issue #1331).
    watermarks: Mutex<HashMap<SyncDestination, DateTime<Utc>>>,
    durable_watermarks: bool,
    summaries_supported: bool,
    always_fail_batch: bool,
    fail_ids: Mutex<HashSet<Uuid>>,
    writes: Mutex<Vec<Uuid>>,
    page_queries: AtomicUsize,
}

impl FakeBackend {
    pub(super) fn new() -> Self {
        Self {
            rows: Mutex::new(Vec::new()),
            deletion_rows: Mutex::new(Vec::new()),
            episodes: Mutex::new(HashMap::new()),
            deleted: Mutex::new(Vec::new()),
            patterns: Mutex::new(HashMap::new()),
            heuristics: Mutex::new(HashMap::new()),
            summaries: Mutex::new(HashMap::new()),
            watermarks: Mutex::new(HashMap::new()),
            durable_watermarks: true,
            summaries_supported: true,
            always_fail_batch: false,
            fail_ids: Mutex::new(HashSet::new()),
            writes: Mutex::new(Vec::new()),
            page_queries: AtomicUsize::new(0),
        }
    }

    /// Source double without durable watermarks or modification pages.
    pub(super) fn legacy() -> Self {
        let backend = Self::new();
        backend.with_durable_watermarks(false)
    }

    pub(super) fn with_durable_watermarks(mut self, durable: bool) -> Self {
        self.durable_watermarks = durable;
        self
    }

    pub(super) fn seed(&self, rows: Vec<(Episode, DateTime<Utc>)>) {
        let mut stored_rows = self.rows.lock().unwrap();
        let mut deletions = self.deletion_rows.lock().unwrap();
        for (episode, modified_at) in rows {
            self.episodes
                .lock()
                .unwrap()
                .insert(episode.episode_id, episode.clone());
            stored_rows.retain(|(row, _)| row.episode_id != episode.episode_id);
            deletions.retain(|(id, _)| *id != episode.episode_id);
            stored_rows.push((episode, modified_at));
        }
    }

    pub(super) fn seed_deletion(&self, episode_id: Uuid, deleted_at: DateTime<Utc>) {
        self.episodes.lock().unwrap().remove(&episode_id);
        self.rows
            .lock()
            .unwrap()
            .retain(|(episode, _)| episode.episode_id != episode_id);
        let mut deletions = self.deletion_rows.lock().unwrap();
        deletions.retain(|(id, _)| *id != episode_id);
        deletions.push((episode_id, deleted_at));
    }

    pub(super) fn seed_watermark(&self, watermark: DateTime<Utc>) {
        self.seed_watermark_for(&SyncDestination::legacy(), watermark);
    }

    pub(super) fn seed_watermark_for(
        &self,
        destination: &SyncDestination,
        watermark: DateTime<Utc>,
    ) {
        self.watermarks
            .lock()
            .unwrap()
            .insert(destination.clone(), watermark);
    }

    pub(super) fn watermark(&self) -> Option<DateTime<Utc>> {
        self.watermark_for(&SyncDestination::legacy())
    }

    pub(super) fn watermark_for(&self, destination: &SyncDestination) -> Option<DateTime<Utc>> {
        self.watermarks.lock().unwrap().get(destination).copied()
    }

    pub(super) fn fail_writes_for(&self, id: Uuid) {
        self.fail_ids.lock().unwrap().insert(id);
    }

    pub(super) fn heal(&self) {
        self.fail_ids.lock().unwrap().clear();
    }

    pub(super) fn holds(&self, id: Uuid) -> bool {
        self.episodes.lock().unwrap().contains_key(&id)
    }

    pub(super) fn stored_count(&self) -> usize {
        self.episodes.lock().unwrap().len()
    }

    pub(super) fn writes(&self) -> Vec<Uuid> {
        self.writes.lock().unwrap().clone()
    }

    pub(super) fn deleted(&self) -> Vec<Uuid> {
        self.deleted.lock().unwrap().clone()
    }

    pub(super) fn write_count(&self, id: Uuid) -> usize {
        self.writes()
            .iter()
            .filter(|written| **written == id)
            .count()
    }

    pub(super) fn page_queries(&self) -> usize {
        self.page_queries.load(Ordering::SeqCst)
    }
}

impl StorageBackendCapabilities for FakeBackend {
    fn supports_episode_summaries(&self) -> bool {
        self.summaries_supported
    }

    fn supports_sync_watermarks(&self) -> bool {
        self.durable_watermarks
    }
}

#[async_trait]
impl StorageBackend for FakeBackend {
    async fn store_episode(&self, episode: &Episode) -> Result<()> {
        if self.fail_ids.lock().unwrap().contains(&episode.episode_id) {
            return Err(Error::Storage(format!(
                "injected cache write failure for {}",
                episode.episode_id
            )));
        }
        self.episodes
            .lock()
            .unwrap()
            .insert(episode.episode_id, episode.clone());
        self.writes.lock().unwrap().push(episode.episode_id);
        Ok(())
    }

    async fn store_episodes_batch(&self, episodes: &[Episode]) -> Result<()> {
        // Scoped so the guard is gone before the first await (`MutexGuard` is
        // not `Send`, and a future holding one cannot be spawned).
        let rejected = {
            let fail_ids = self.fail_ids.lock().unwrap();
            self.always_fail_batch
                || episodes
                    .iter()
                    .any(|episode| fail_ids.contains(&episode.episode_id))
        };
        if rejected {
            return Err(Error::Storage("injected batch rejection".to_string()));
        }
        for episode in episodes {
            self.store_episode(episode).await?;
        }
        Ok(())
    }

    async fn get_episode(&self, id: Uuid) -> Result<Option<Episode>> {
        Ok(self.episodes.lock().unwrap().get(&id).cloned())
    }

    async fn delete_episode(&self, id: Uuid) -> Result<()> {
        if self.fail_ids.lock().unwrap().contains(&id) {
            return Err(Error::Storage(format!(
                "injected cache delete failure for {id}"
            )));
        }
        self.episodes.lock().unwrap().remove(&id);
        self.deleted.lock().unwrap().push(id);
        Ok(())
    }

    async fn store_pattern(&self, pattern: &Pattern) -> Result<()> {
        self.patterns
            .lock()
            .unwrap()
            .insert(pattern.id(), pattern.clone());
        Ok(())
    }

    async fn get_pattern(&self, id: PatternId) -> Result<Option<Pattern>> {
        Ok(self.patterns.lock().unwrap().get(&id).cloned())
    }

    async fn store_heuristic(&self, heuristic: &Heuristic) -> Result<()> {
        self.heuristics
            .lock()
            .unwrap()
            .insert(heuristic.heuristic_id, heuristic.clone());
        Ok(())
    }

    async fn get_heuristic(&self, id: Uuid) -> Result<Option<Heuristic>> {
        Ok(self.heuristics.lock().unwrap().get(&id).cloned())
    }

    /// Legacy start-time window: the pre-#1330 query. An episode edited now but
    /// started long ago is invisible here, which is the reported defect.
    async fn query_episodes_since(
        &self,
        since: DateTime<Utc>,
        limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        let limit = do_memory_core::apply_query_limit(limit);
        let mut episodes: Vec<Episode> = self
            .episodes
            .lock()
            .unwrap()
            .values()
            .filter(|episode| episode.start_time >= since)
            .cloned()
            .collect();
        episodes.sort_by_key(|episode| std::cmp::Reverse(episode.start_time));
        episodes.truncate(limit);
        Ok(episodes)
    }

    async fn query_episodes_by_metadata(
        &self,
        _key: &str,
        _value: &str,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        unsupported()
    }

    async fn query_episodes_modified_since_paged(
        &self,
        since: DateTime<Utc>,
        cursor: Option<(DateTime<Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<(Episode, DateTime<Utc>)>> {
        if !self.durable_watermarks {
            return Err(Error::capability_unavailable(
                "query_episodes_modified_since_paged",
            ));
        }
        self.page_queries.fetch_add(1, Ordering::SeqCst);
        let limit = do_memory_core::apply_query_limit(limit);
        let mut page: Vec<(Episode, DateTime<Utc>)> = self
            .rows
            .lock()
            .unwrap()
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
        page.sort_by_key(|(episode, modified_at)| (*modified_at, episode.episode_id));
        page.truncate(limit);
        Ok(page)
    }

    async fn query_episode_changes_since_paged(
        &self,
        since: DateTime<Utc>,
        cursor: Option<(DateTime<Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<EpisodeSyncChange>> {
        if !self.durable_watermarks {
            return Err(Error::capability_unavailable(
                "query_episode_changes_since_paged",
            ));
        }
        self.page_queries.fetch_add(1, Ordering::SeqCst);
        let limit = do_memory_core::apply_query_limit(limit);
        let rows = self.rows.lock().unwrap().clone();
        let deletions = self.deletion_rows.lock().unwrap().clone();
        let mut page: Vec<EpisodeSyncChange> = rows
            .into_iter()
            .map(|(episode, modified_at)| EpisodeSyncChange::Upsert {
                episode: Box::new(episode),
                modified_at,
            })
            .chain(deletions.into_iter().map(|(episode_id, deleted_at)| {
                EpisodeSyncChange::Delete {
                    episode_id,
                    deleted_at,
                }
            }))
            .filter(|change| change.cursor().0 >= since)
            .filter(|change| match cursor {
                Some((cursor_at, cursor_id)) => change.cursor() > (cursor_at, cursor_id),
                None => true,
            })
            .collect();
        page.sort_by_key(EpisodeSyncChange::cursor);
        page.truncate(limit);
        Ok(page)
    }

    async fn load_sync_watermark(
        &self,
        destination: &SyncDestination,
    ) -> Result<Option<DateTime<Utc>>> {
        if !self.durable_watermarks {
            return Ok(None);
        }
        Ok(self.watermarks.lock().unwrap().get(destination).copied())
    }

    async fn save_sync_watermark(
        &self,
        destination: &SyncDestination,
        watermark: DateTime<Utc>,
    ) -> Result<()> {
        self.watermarks
            .lock()
            .unwrap()
            .insert(destination.clone(), watermark);
        Ok(())
    }

    async fn store_episode_summary(&self, summary: &EpisodeSummary) -> Result<()> {
        if !self.summaries_supported {
            return unsupported();
        }
        self.summaries
            .lock()
            .unwrap()
            .insert(summary.episode_id, summary.clone());
        Ok(())
    }

    async fn get_episode_summary(&self, episode_id: Uuid) -> Result<Option<EpisodeSummary>> {
        if !self.summaries_supported {
            return unsupported();
        }
        Ok(self.summaries.lock().unwrap().get(&episode_id).cloned())
    }

    async fn store_embedding(&self, _: &str, _: Vec<f32>) -> Result<()> {
        unsupported()
    }
    async fn get_embedding(&self, _: &str) -> Result<Option<Vec<f32>>> {
        unsupported()
    }
    async fn delete_embedding(&self, _: &str) -> Result<bool> {
        unsupported()
    }
    async fn store_embeddings_batch(&self, _: Vec<(String, Vec<f32>)>) -> Result<()> {
        unsupported()
    }
    async fn get_embeddings_batch(&self, _: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        unsupported()
    }
}

pub(super) fn arc(backend: &Arc<FakeBackend>) -> Arc<dyn StorageBackend> {
    Arc::clone(backend) as Arc<dyn StorageBackend>
}

/// Episode numbered `index`, started at `started` and modified at `modified_at`.
pub(super) fn episode_at(index: usize, started: DateTime<Utc>) -> Episode {
    let mut episode = Episode::new(
        format!("sync fixture episode {index}"),
        TaskContext::default(),
        TaskType::CodeGeneration,
    );
    episode.start_time = started;
    episode
}

pub(super) fn quiet(_: &str) {}

pub(super) async fn run(
    source: &Arc<FakeBackend>,
    destination: &Arc<FakeBackend>,
    options: SyncOptions,
) -> SyncResult {
    execute_sync(&arc(source), &arc(destination), options, &quiet).await
}
