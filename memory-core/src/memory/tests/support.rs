//! Shared test double for the storage tier contract.
//!
//! One in-crate backend records what a test scripts — stored episodes, the
//! checkpoint projection, a scripted read failure and call counters — so a
//! focused mock does not repeat the twelve forwarding methods of
//! [`StorageBackend`] per test module (issue #1380, LESSON-095).

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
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
        self.noop.store_episode(episode).await
    }

    async fn get_episode(&self, id: Uuid) -> crate::Result<Option<Episode>> {
        self.episode_reads.fetch_add(1, Ordering::SeqCst);
        if let Some(message) = self.fail_episode_reads {
            return Err(Error::Storage(message.to_string()));
        }
        Ok(self.episodes.lock().expect("episode map").get(&id).cloned())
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
