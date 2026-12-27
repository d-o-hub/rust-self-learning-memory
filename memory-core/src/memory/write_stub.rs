//! Backend double for the episode-write and extraction tests.
//!
//! Records every write in a map, counts calls, can refuse a named operation, and
//! can hold the next write behind a gate so a test can observe what a paused
//! storage call does to the in-memory maps (issues #1421, #1422, #1438, #1439).

use crate::episode::{Episode, PatternId};
use crate::patterns::{Heuristic, Pattern};
use crate::storage::{StorageBackend, StorageBackendCapabilities};
use crate::types::{TaskContext, TaskType};
use crate::{Error, Result};
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;
use uuid::Uuid;

/// An operation this double can be told to refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WriteOp {
    StoreEpisode,
    StorePattern,
    StoreHeuristic,
}

/// A backend that keeps what it was given and reports what it refused.
pub(super) struct RecordingBackend {
    pub(super) episodes: Mutex<HashMap<Uuid, Episode>>,
    pub(super) patterns: Mutex<HashMap<PatternId, Pattern>>,
    pub(super) heuristics: Mutex<HashMap<Uuid, Heuristic>>,
    failures: Mutex<Vec<WriteOp>>,
    pub(super) episode_writes: AtomicUsize,
    pub(super) pattern_writes: AtomicUsize,
    gate: Mutex<Option<Arc<Semaphore>>>,
    entered: Arc<Semaphore>,
    release: Arc<Semaphore>,
}

impl Default for RecordingBackend {
    fn default() -> Self {
        Self {
            episodes: Mutex::new(HashMap::new()),
            patterns: Mutex::new(HashMap::new()),
            heuristics: Mutex::new(HashMap::new()),
            failures: Mutex::new(Vec::new()),
            episode_writes: AtomicUsize::new(0),
            pattern_writes: AtomicUsize::new(0),
            gate: Mutex::new(None),
            entered: Arc::new(Semaphore::new(0)),
            release: Arc::new(Semaphore::new(0)),
        }
    }
}

impl RecordingBackend {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Hold the next write at the backend until [`Self::release_gate`].
    pub(super) fn install_gate(&self) {
        *self.gate.lock().expect("gate lock") = Some(Arc::clone(&self.release));
    }

    /// Refuse `operation` for this backend.
    pub(super) fn refuse(&self, operation: WriteOp) {
        self.failures.lock().expect("failures lock").push(operation);
    }

    /// Stop refusing every operation.
    pub(super) fn recover(&self) {
        self.failures.lock().expect("failures lock").clear();
    }

    /// Wait until a gated write has entered the backend.
    pub(super) async fn wait_entered(&self) {
        let permit = self.entered.acquire().await.expect("entry permit");
        permit.forget();
    }

    /// Let gated writes through.
    pub(super) fn release_gate(&self) {
        self.release.add_permits(64);
    }

    fn should_fail(&self, operation: WriteOp) -> bool {
        self.failures
            .lock()
            .expect("failures lock")
            .contains(&operation)
    }

    async fn pass_gate(&self) {
        let release = self.gate.lock().expect("gate lock").clone();
        if let Some(release) = release {
            self.entered.add_permits(1);
            let _permit = release
                .acquire()
                .await
                .expect("release permit available in tests");
        }
    }

    pub(super) fn stored_episode(&self, id: Uuid) -> Option<Episode> {
        self.episodes
            .lock()
            .expect("episodes lock")
            .get(&id)
            .cloned()
    }
}

#[async_trait]
impl StorageBackendCapabilities for RecordingBackend {}

#[async_trait]
impl StorageBackend for RecordingBackend {
    async fn store_episode(&self, episode: &Episode) -> Result<()> {
        self.pass_gate().await;
        self.episode_writes.fetch_add(1, Ordering::SeqCst);
        if self.should_fail(WriteOp::StoreEpisode) {
            return Err(Error::Storage("durable write refused".to_string()));
        }
        self.episodes
            .lock()
            .expect("episodes lock")
            .insert(episode.episode_id, episode.clone());
        Ok(())
    }

    async fn get_episode(&self, id: Uuid) -> Result<Option<Episode>> {
        Ok(self.stored_episode(id))
    }

    async fn delete_episode(&self, id: Uuid) -> Result<()> {
        self.episodes.lock().expect("episodes lock").remove(&id);
        Ok(())
    }

    async fn store_pattern(&self, pattern: &Pattern) -> Result<()> {
        self.pass_gate().await;
        self.pattern_writes.fetch_add(1, Ordering::SeqCst);
        if self.should_fail(WriteOp::StorePattern) {
            return Err(Error::Storage("pattern store refused".to_string()));
        }
        self.patterns
            .lock()
            .expect("patterns lock")
            .insert(pattern.id(), pattern.clone());
        Ok(())
    }

    async fn get_pattern(&self, id: PatternId) -> Result<Option<Pattern>> {
        Ok(self
            .patterns
            .lock()
            .expect("patterns lock")
            .get(&id)
            .cloned())
    }

    async fn store_heuristic(&self, heuristic: &Heuristic) -> Result<()> {
        self.pass_gate().await;
        if self.should_fail(WriteOp::StoreHeuristic) {
            return Err(Error::Storage("heuristic store refused".to_string()));
        }
        self.heuristics
            .lock()
            .expect("heuristics lock")
            .insert(heuristic.heuristic_id, heuristic.clone());
        Ok(())
    }

    async fn get_heuristic(&self, id: Uuid) -> Result<Option<Heuristic>> {
        Ok(self
            .heuristics
            .lock()
            .expect("heuristics lock")
            .get(&id)
            .cloned())
    }

    async fn query_episodes_since(
        &self,
        _since: chrono::DateTime<chrono::Utc>,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        Ok(self
            .episodes
            .lock()
            .expect("episodes lock")
            .values()
            .cloned()
            .collect())
    }

    async fn query_episodes_by_metadata(
        &self,
        _key: &str,
        _value: &str,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        Ok(vec![])
    }

    async fn scan_all_episodes(&self) -> Result<Vec<Episode>> {
        self.query_episodes_since(chrono::Utc::now(), None).await
    }

    async fn store_embedding(&self, _id: &str, _embedding: Vec<f32>) -> Result<()> {
        Ok(())
    }

    async fn get_embedding(&self, _id: &str) -> Result<Option<Vec<f32>>> {
        Ok(None)
    }

    async fn delete_embedding(&self, _id: &str) -> Result<bool> {
        Ok(false)
    }

    async fn store_embeddings_batch(&self, _embeddings: Vec<(String, Vec<f32>)>) -> Result<()> {
        Ok(())
    }

    async fn get_embeddings_batch(&self, ids: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        Ok(vec![None; ids.len()])
    }
}

/// An episode carrying one completed step, so extraction sees real evidence.
pub(super) fn completed_episode() -> Episode {
    let mut episode = Episode::new(
        "Resolve the failing release check".to_string(),
        TaskContext::default(),
        TaskType::Testing,
    );
    let mut step = crate::episode::ExecutionStep::new(
        1,
        "shell".to_string(),
        "run the release check".to_string(),
    );
    step.result = Some(crate::types::ExecutionResult::Success {
        output: "ok".to_string(),
    });
    step.latency_ms = 5;
    episode.add_step(step);
    episode.complete(crate::types::TaskOutcome::Success {
        verdict: "fixed".to_string(),
        artifacts: vec![],
    });
    episode
}
