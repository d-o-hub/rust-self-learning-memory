//! Shared test double for the storage tier contract.
//!
//! One in-crate backend records what a test scripts — stored episodes, the
//! checkpoint projection, a scripted read failure and call counters — so a
//! focused mock does not repeat the twelve forwarding methods of
//! [`StorageBackend`] per test module (issue #1380, LESSON-095).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use tokio::sync::Notify;
use uuid::Uuid;

use crate::Episode;
use crate::error::Error;
use crate::memory::checkpoint::CheckpointMeta;
use crate::storage::TestStubBackend as StubBackend;
use crate::storage::{StorageBackend, StorageBackendCapabilities};

/// Scripted storage tier: it serves the records a test seeds (or the failure it
/// scripts) and counts the calls the test asserts on.
///
/// The crate-shared [`StubBackend`] supplies the trait defaults this double does
/// not need, and the `Mutex` guards are only held for short synchronous map
/// operations — no lock is ever held across an `.await`.
pub(crate) struct RecordingBackend {
    noop: StubBackend,
    supports_projection: bool,
    projection: Mutex<HashMap<Uuid, Vec<CheckpointMeta>>>,
    episodes: Mutex<HashMap<Uuid, Episode>>,
    /// Message of the error every episode read returns, or `None` when reads work.
    fail_episode_reads: Option<&'static str>,
    projection_calls: AtomicUsize,
    episode_reads: AtomicUsize,
    episode_writes: AtomicUsize,
    /// Ids whose writes park until [`Self::release`] (issue #1417 tests).
    gates: Mutex<HashMap<Uuid, Arc<Notify>>>,
    /// Signalled when a write reaches this tier, parked or not.
    entered: Arc<Notify>,
    /// How many upcoming writes fail before committing.
    fail_next_writes: AtomicUsize,
    /// How many upcoming deletes fail.
    fail_next_deletes: AtomicUsize,
    /// Ids a delete removed from this tier.
    deleted: Mutex<HashSet<Uuid>>,
    /// Ids a write recreated after that delete.
    resurrections: Mutex<Vec<Uuid>>,
}

impl RecordingBackend {
    /// A working tier that advertises the checkpoint projection when asked.
    pub(crate) fn new(supports_projection: bool) -> Self {
        Self {
            noop: StubBackend,
            supports_projection,
            projection: Mutex::new(HashMap::new()),
            episodes: Mutex::new(HashMap::new()),
            fail_episode_reads: None,
            projection_calls: AtomicUsize::new(0),
            episode_reads: AtomicUsize::new(0),
            episode_writes: AtomicUsize::new(0),
            gates: Mutex::new(HashMap::new()),
            entered: Arc::new(Notify::new()),
            fail_next_writes: AtomicUsize::new(0),
            fail_next_deletes: AtomicUsize::new(0),
            deleted: Mutex::new(HashSet::new()),
            resurrections: Mutex::new(Vec::new()),
        }
    }

    /// A tier whose every episode read fails with `message`.
    ///
    /// Models a cache or durable store that cannot answer, which the read
    /// contract must report as that tier's error rather than as a miss.
    pub(crate) fn failing_episode_reads(message: &'static str) -> Self {
        Self {
            fail_episode_reads: Some(message),
            ..Self::new(false)
        }
    }

    /// Hold `episode` so a later read can serve it.
    pub(crate) fn seed(&self, episode: Episode) {
        self.episodes
            .lock()
            .expect("episode map")
            .insert(episode.episode_id, episode);
    }

    /// Answer the checkpoint projection for `episode_id` with `checkpoints`.
    pub(crate) fn seed_projection(&self, episode_id: Uuid, checkpoints: Vec<CheckpointMeta>) {
        self.projection
            .lock()
            .expect("projection map")
            .insert(episode_id, checkpoints);
    }

    pub(crate) fn assert_projection_called(&self, expected: usize) {
        assert_eq!(self.projection_calls.load(Ordering::SeqCst), expected);
    }

    pub(crate) fn assert_episode_reads(&self, expected: usize) {
        assert_eq!(self.episode_reads.load(Ordering::SeqCst), expected);
    }

    /// Episode writes this tier accepted — a durable hit's cache backfill is one.
    pub(crate) fn episode_writes(&self) -> usize {
        self.episode_writes.load(Ordering::SeqCst)
    }

    /// Park every write for `id` until [`Self::release`] is called for it.
    pub(crate) fn gate(&self, id: Uuid) {
        self.gates
            .lock()
            .expect("gates")
            .insert(id, Arc::new(Notify::new()));
    }

    /// Let the parked write for `id` proceed.
    pub(crate) fn release(&self, id: Uuid) {
        if let Some(gate) = self.gates.lock().expect("gates").get(&id) {
            gate.notify_one();
        }
    }

    /// Resolve once a write has reached this tier (parked or not).
    pub(crate) async fn wait_until_writing(&self) {
        self.entered.notified().await;
    }

    /// Fail the next `attempts` writes instead of committing them.
    pub(crate) fn fail_next_writes(&self, attempts: usize) {
        self.fail_next_writes.store(attempts, Ordering::SeqCst);
    }

    /// Fail the next `attempts` deletes.
    pub(crate) fn fail_next_deletes(&self, attempts: usize) {
        self.fail_next_deletes.store(attempts, Ordering::SeqCst);
    }

    /// Whether this tier currently holds `id`.
    pub(crate) fn holds(&self, id: Uuid) -> bool {
        self.episodes.lock().expect("episode map").contains_key(&id)
    }

    /// Ids a write recreated after a delete removed them.
    pub(crate) fn resurrected_ids(&self) -> Vec<Uuid> {
        self.resurrections.lock().expect("resurrections").clone()
    }
}

#[async_trait]
impl StorageBackendCapabilities for RecordingBackend {
    fn supports_checkpoints_query(&self) -> bool {
        self.supports_projection
    }
}

#[async_trait]
impl StorageBackend for RecordingBackend {
    async fn store_episode(&self, episode: &Episode) -> crate::Result<()> {
        self.episode_writes.fetch_add(1, Ordering::SeqCst);
        self.entered.notify_waiters();

        let id = episode.episode_id;
        let gate = self.gates.lock().expect("gates").get(&id).cloned();
        if let Some(gate) = gate {
            gate.notified().await;
        }

        if self.fail_next_writes.load(Ordering::SeqCst) > 0 {
            self.fail_next_writes.fetch_sub(1, Ordering::SeqCst);
            return Err(Error::Storage("scripted durable write failure".to_string()));
        }

        if self.deleted.lock().expect("deleted").contains(&id) {
            self.resurrections.lock().expect("resurrections").push(id);
        }
        self.episodes
            .lock()
            .expect("episode map")
            .insert(id, episode.clone());
        Ok(())
    }

    async fn get_episode(&self, id: Uuid) -> crate::Result<Option<Episode>> {
        self.episode_reads.fetch_add(1, Ordering::SeqCst);
        if let Some(message) = self.fail_episode_reads {
            return Err(Error::Storage(message.to_string()));
        }
        Ok(self.episodes.lock().expect("episode map").get(&id).cloned())
    }

    async fn delete_episode(&self, id: Uuid) -> crate::Result<()> {
        if self.fail_next_deletes.load(Ordering::SeqCst) > 0 {
            self.fail_next_deletes.fetch_sub(1, Ordering::SeqCst);
            return Err(Error::Storage("scripted delete failure".to_string()));
        }
        self.episodes.lock().expect("episode map").remove(&id);
        self.deleted.lock().expect("deleted").insert(id);
        Ok(())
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

    async fn get_checkpoints(
        &self,
        episode_id: Uuid,
    ) -> crate::Result<Option<Vec<CheckpointMeta>>> {
        self.projection_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self
            .projection
            .lock()
            .expect("projection map")
            .get(&episode_id)
            .cloned())
    }
}
