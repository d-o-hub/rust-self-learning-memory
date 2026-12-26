//! Bounded background queue for durable (Turso) episode writes (#967).
//!
//! Episode completion stays responsive by committing local state
//! synchronously and moving remote persistence off the completion path:
//!
//! - The cache/redb write remains synchronous and hard-errors (ADR-075,
//!   local tier of the D1 split in `plans/GOAP_FEATURE_WAVE_2026-09-04.md`).
//! - The Turso write is enqueued here and persisted by a single ordered
//!   background worker in transactional batches with retry/backoff.
//! - The queue is **opt-in** (`MemoryConfig::durable_write_queue`); when it
//!   is `None`, completion keeps the historical all-synchronous behavior.
//!
//! Backpressure is explicit: a full queue rejects with
//! [`Error::QuotaExceeded`] instead of
//! silently dropping writes. Retried batches are idempotent (`INSERT OR
//! REPLACE`), so retries cannot create duplicate episodes.

use super::durable_write_config::MAX_RETAINED_FAILURES;
pub use super::durable_write_config::{
    DEFAULT_WRITE_BATCH_SIZE, DEFAULT_WRITE_MAX_RETRIES, DEFAULT_WRITE_POLL_INTERVAL_MS,
    DEFAULT_WRITE_QUEUE_SIZE, DEFAULT_WRITE_RETRY_BASE_DELAY_MS, DEFAULT_WRITE_RETRY_MAX_DELAY_MS,
    WriteQueueConfig, WriteQueueStats,
};
use crate::Episode;
use crate::error::{Error, Result};
use crate::memory::durable_write_barrier::WriteBarrier;
use crate::memory::op_journal::SharedJournal;
use crate::storage::StorageBackend;
use std::collections::VecDeque;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock};
use tokio::time::sleep;
use tracing::{debug, info, instrument, warn};
use uuid::Uuid;

/// One queued durable write with its retry state.
struct QueuedWrite {
    episode: Episode,
    enqueued_at: Instant,
    attempts: u32,
}

/// Background queue draining completed episodes to the durable backend.
///
/// A single ordered worker preserves completion order and keeps retries
/// idempotent. See the module docs for the durability contract.
pub struct DurableWriteQueue {
    config: WriteQueueConfig,
    queue: Arc<Mutex<VecDeque<QueuedWrite>>>,
    turso: Arc<dyn StorageBackend>,
    journal: SharedJournal,
    stats: Arc<RwLock<WriteQueueStats>>,
    /// Batches popped but not yet acknowledged (for accurate drain waits).
    in_flight: Arc<AtomicUsize>,
    shutdown: Arc<RwLock<bool>>,
    /// Per-id write tracking, so a deletion can order itself after the writes
    /// already queued for that episode (issue #1417).
    barrier: Arc<WriteBarrier>,
}

impl DurableWriteQueue {
    /// Create a queue bound to a durable backend and the operation journal.
    #[must_use]
    pub fn new(
        config: WriteQueueConfig,
        turso: Arc<dyn StorageBackend>,
        journal: SharedJournal,
    ) -> Self {
        Self {
            config,
            queue: Arc::new(Mutex::new(VecDeque::new())),
            turso,
            journal,
            stats: Arc::new(RwLock::new(WriteQueueStats::default())),
            in_flight: Arc::new(AtomicUsize::new(0)),
            shutdown: Arc::new(RwLock::new(false)),
            barrier: Arc::new(WriteBarrier::default()),
        }
    }

    /// Mark `episode_id` as deleted and wait for its queued writes to settle.
    ///
    /// Call this before deleting the episode from the durable backend: the
    /// tombstone rejects a stale re-enqueue, and the wait guarantees the row the
    /// deletion removes is the last one written for that id (issue #1417). Only
    /// this id is waited on; queued writes for other episodes keep draining.
    pub async fn begin_deletion(&self, episode_id: Uuid) {
        self.barrier.begin_deletion(episode_id).await;
    }

    /// Lift the tombstone recorded by [`begin_deletion`](Self::begin_deletion).
    ///
    /// Call this when the deletion failed: the episode still exists in a tier, so
    /// a later completion for it must still be persisted.
    pub async fn abort_deletion(&self, episode_id: Uuid) {
        self.barrier.abort_deletion(episode_id).await;
    }

    /// Enqueue a completed episode for background durable persistence.
    ///
    /// A pending write for the same episode is *replaced*, not duplicated:
    /// completion enqueues once at the durable seam and the synchronous
    /// pattern path re-enqueues with pattern/heuristic IDs attached, so the
    /// newest state always supplants the older one (remote rows are
    /// `INSERT OR REPLACE`, making this coalescing lossless).
    ///
    /// # Errors
    ///
    /// Returns [`Error::QuotaExceeded`]
    /// when the queue is at capacity. Callers must treat this as a failed
    /// completion, never as a silent drop.
    #[instrument(skip(self, episode), fields(episode_id = %episode.episode_id))]
    pub async fn enqueue_episode(&self, episode: Episode) -> Result<()> {
        let id = episode.episode_id;
        if self.barrier.is_deleted(id).await {
            // A write for an already-deleted episode is stale: queueing it would
            // upsert the row back after the deletion reported success
            // (issue #1417). Rejected, not silently lost: nothing was accepted.
            info!(
                episode_id = %id,
                "Rejected durable write for a deleted episode"
            );
            let mut stats = self.stats.write().await;
            stats.total_rejected_after_deletion += 1;
            return Ok(());
        }

        let mut queue = self.queue.lock().await;
        // Coalesce: drop any still-waiting write for this episode. An
        // in-flight batch already popped keeps its copy; the requeued newer
        // state persists right after, preserving final-state correctness.
        let already_waiting = queue.iter().any(|w| w.episode.episode_id == id);
        if !already_waiting
            && self.config.max_queue_size > 0
            && queue.len() >= self.config.max_queue_size
        {
            warn!(
                queue_size = queue.len(),
                max_size = self.config.max_queue_size,
                "Durable write queue at capacity"
            );
            return Err(Error::QuotaExceeded(format!(
                "durable write queue at capacity ({})",
                self.config.max_queue_size
            )));
        }
        queue.retain(|w| w.episode.episode_id != id);
        queue.push_back(QueuedWrite {
            episode,
            enqueued_at: Instant::now(),
            attempts: 0,
        });
        let depth = queue.len();
        drop(queue);
        self.barrier.track(id).await;

        let mut stats = self.stats.write().await;
        stats.total_enqueued += 1;
        stats.current_depth = depth;
        debug!(queue_depth = depth, "Enqueued episode for durable write");
        Ok(())
    }

    /// Start the single ordered background worker.
    ///
    /// One worker preserves completion order across batches; throughput
    /// comes from transactional batch commits, not parallelism.
    pub fn start_workers(&self) {
        info!("Starting durable write worker");
        let config = self.config.clone();
        let queue = Arc::clone(&self.queue);
        let turso = Arc::clone(&self.turso);
        let journal = Arc::clone(&self.journal);
        let stats = Arc::clone(&self.stats);
        let in_flight = Arc::clone(&self.in_flight);
        let shutdown = Arc::clone(&self.shutdown);
        let barrier = Arc::clone(&self.barrier);
        tokio::spawn(async move {
            Self::worker_loop(
                config, queue, turso, journal, stats, in_flight, shutdown, barrier,
            )
            .await;
        });
    }

    /// Main worker loop: drain batches, commit transactionally, retry/backoff.
    #[allow(clippy::too_many_arguments)]
    async fn worker_loop(
        config: WriteQueueConfig,
        queue: Arc<Mutex<VecDeque<QueuedWrite>>>,
        turso: Arc<dyn StorageBackend>,
        journal: SharedJournal,
        stats: Arc<RwLock<WriteQueueStats>>,
        in_flight: Arc<AtomicUsize>,
        shutdown: Arc<RwLock<bool>>,
        barrier: Arc<WriteBarrier>,
    ) {
        let poll_interval = Duration::from_millis(config.poll_interval_ms);
        loop {
            if *shutdown.read().await {
                // Drain remaining work so shutdown loses nothing already
                // accepted; retries still bound by max_retries, so this
                // terminates.
                if queue.lock().await.is_empty() && in_flight.load(Ordering::SeqCst) == 0 {
                    debug!("Durable write worker shutting down gracefully");
                    break;
                }
            }

            let batch =
                Self::drop_deleted_writes(&barrier, Self::pop_batch(&config, &queue, &stats).await)
                    .await;
            if batch.is_empty() {
                sleep(poll_interval).await;
                continue;
            }
            in_flight.store(batch.len(), Ordering::SeqCst);
            Self::write_batch(&config, &turso, &journal, &stats, &queue, batch, &barrier).await;
            in_flight.store(0, Ordering::SeqCst);
        }
    }

    /// Drop queued writes whose episode was deleted while they waited.
    ///
    /// Such a write must never reach the backend - it would upsert the row back
    /// after the deletion succeeded - and its id must settle so the waiting
    /// deletion can proceed (issue #1417).
    async fn drop_deleted_writes(
        barrier: &WriteBarrier,
        batch: Vec<QueuedWrite>,
    ) -> Vec<QueuedWrite> {
        let deleted = barrier.deleted_ids().await;
        let mut kept = Vec::with_capacity(batch.len());
        for write in batch {
            let id = write.episode.episode_id;
            if deleted.contains(&id) {
                debug!(
                    episode_id = %id,
                    "Dropped queued durable write for a deleted episode"
                );
                barrier.settle(id).await;
            } else {
                kept.push(write);
            }
        }
        kept
    }

    /// Pop up to `batch_size` writes, oldest first.
    async fn pop_batch(
        config: &WriteQueueConfig,
        queue: &Mutex<VecDeque<QueuedWrite>>,
        stats: &RwLock<WriteQueueStats>,
    ) -> Vec<QueuedWrite> {
        let mut guard = queue.lock().await;
        let take = config.batch_size.max(1).min(guard.len());
        let batch: Vec<QueuedWrite> = guard.drain(..take).collect();
        let depth = guard.len();
        drop(guard);
        stats.write().await.current_depth = depth;
        batch
    }

    /// Retain one permanently-failed ID, dropping oldest past the cap.
    fn retain_failure(stats: &mut WriteQueueStats, id: Uuid) {
        if stats.failed_episode_ids.len() >= MAX_RETAINED_FAILURES {
            stats.failed_episode_ids.remove(0);
        }
        stats.failed_episode_ids.push(id);
    }

    /// Commit one batch with retry/backoff; park permanent failures.
    async fn write_batch(
        config: &WriteQueueConfig,
        turso: &Arc<dyn StorageBackend>,
        journal: &SharedJournal,
        stats: &RwLock<WriteQueueStats>,
        queue: &Arc<Mutex<VecDeque<QueuedWrite>>>,
        mut batch: Vec<QueuedWrite>,
        barrier: &WriteBarrier,
    ) {
        let episodes: Vec<Episode> = batch.iter().map(|w| w.episode.clone()).collect();
        let ids: Vec<Uuid> = batch.iter().map(|w| w.episode.episode_id).collect();
        match turso.store_episodes_batch(&episodes).await {
            Ok(()) => {
                let op_id = Uuid::new_v4();
                journal.record_durable_write_successes(op_id, &ids).await;
                // The rows are durable: any deletion waiting on these ids may
                // proceed (issue #1417).
                for id in &ids {
                    barrier.settle(*id).await;
                }
                let mut stats = stats.write().await;
                stats.total_written += batch.len() as u64;
                info!(
                    written = batch.len(),
                    queue_depth = stats.current_depth,
                    "Durable write batch committed"
                );
            }
            Err(e) => {
                let error_text = e.to_string();
                let mut retryable = Vec::with_capacity(batch.len());
                let mut permanent = Vec::with_capacity(batch.len());
                for mut write in batch.drain(..) {
                    write.attempts += 1;
                    if write.attempts > config.max_retries {
                        permanent.push(write);
                    } else {
                        retryable.push(write);
                    }
                }

                if !permanent.is_empty() {
                    let op_id = Uuid::new_v4();
                    let failures: Vec<(Uuid, String)> = permanent
                        .iter()
                        .map(|w| (w.episode.episode_id, error_text.clone()))
                        .collect();
                    journal
                        .record_durable_write_failures(op_id, &failures)
                        .await;
                    // Parked permanently: nothing further will be written for
                    // these ids, so a waiting deletion must not block on them.
                    for (id, _) in &failures {
                        barrier.settle(*id).await;
                    }
                    let mut stats = stats.write().await;
                    stats.total_failed += permanent.len() as u64;
                    for (id, _) in &failures {
                        Self::retain_failure(&mut stats, *id);
                    }
                    warn!(
                        failed = permanent.len(),
                        error = %error_text,
                        "Durable writes exhausted retries and were parked as permanent failures"
                    );
                }

                if !retryable.is_empty() {
                    // Exponential backoff, capped; requeue at the front to
                    // preserve completion order ahead of newer writes.
                    let attempts = retryable[0].attempts;
                    let backoff_ms = config
                        .retry_base_delay_ms
                        .saturating_mul(1u64 << attempts.min(10))
                        .min(config.retry_max_delay_ms);
                    sleep(Duration::from_millis(backoff_ms)).await;
                    let mut queue = queue.lock().await;
                    let retried = retryable.len();
                    for write in retryable.into_iter().rev() {
                        queue.push_front(write);
                    }
                    let depth = queue.len();
                    drop(queue);
                    let mut stats = stats.write().await;
                    stats.total_retried += retried as u64;
                    stats.current_depth = depth;
                    debug!(
                        retried,
                        backoff_ms,
                        queue_depth = depth,
                        "Durable write batch failed; requeued with backoff"
                    );
                }
            }
        }
    }

    /// Current number of waiting writes (excludes the in-flight batch).
    pub async fn queue_size(&self) -> usize {
        self.queue.lock().await.len()
    }

    /// Snapshot of queue statistics, including oldest-waiting age.
    pub async fn get_stats(&self) -> WriteQueueStats {
        let queue = self.queue.lock().await;
        let oldest_age_ms = queue
            .front()
            .map(|w| {
                w.enqueued_at
                    .elapsed()
                    .as_millis()
                    .min(u128::from(u64::MAX)) as u64
            })
            .unwrap_or(0);
        let depth = queue.len();
        drop(queue);
        let mut stats = self.stats.read().await.clone();
        stats.current_depth = depth;
        stats.oldest_enqueued_age_ms = oldest_age_ms;
        stats
    }

    /// Signal the worker to drain remaining work and exit.
    pub async fn shutdown(&self) {
        info!("Initiating durable write queue shutdown");
        *self.shutdown.write().await = true;
    }

    /// Wait until no writes are waiting or in flight.
    ///
    /// # Returns
    ///
    /// `true` if the queue drained, `false` on timeout.
    pub async fn wait_until_empty(&self, timeout: Duration) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if self.queue_size().await == 0 && self.in_flight.load(Ordering::SeqCst) == 0 {
                return true;
            }
            sleep(Duration::from_millis(50)).await;
        }
        false
    }

    /// Drain the queue and surface permanent failures.
    ///
    /// Used by CLI shutdown, tests, and operators that need the remote
    /// durability guarantee on demand (the D1 split). Permanent
    /// failures recorded during the drain surface as
    /// [`Error::Storage`] naming the affected episode IDs; inspect the
    /// operation journal and [`get_stats`](Self::get_stats) for the rest.
    ///
    /// # Errors
    ///
    /// Returns error on drain timeout or when writes failed permanently
    /// during the drain.
    pub async fn flush(&self, timeout: Duration) -> Result<()> {
        let baseline_failed = self.get_stats().await.total_failed;
        if !self.wait_until_empty(timeout).await {
            let depth = self.queue_size().await;
            return Err(Error::Storage(format!(
                "durable write queue did not drain within {timeout:?} ({depth} waiting)"
            )));
        }
        let stats = self.get_stats().await;
        if stats.total_failed > baseline_failed {
            // Newest failures sit at the tail (`retain_failure` appends);
            // name them so the operator can repair and re-complete precisely.
            let newly_failed = (stats.total_failed - baseline_failed) as usize;
            let first_new = stats.failed_episode_ids.len().saturating_sub(newly_failed);
            let ids: Vec<String> = stats.failed_episode_ids[first_new..]
                .iter()
                .map(Uuid::to_string)
                .collect();
            return Err(Error::Storage(format!(
                "durable write queue drained with {newly_failed} permanent failure(s) for episode(s) {}; \
                 inspect the operation journal and re-complete the episode(s) after repairing the durable backend",
                ids.join(", ")
            )));
        }
        Ok(())
    }
}

impl super::SelfLearningMemory {
    /// Persist one episode to the Turso backend.
    ///
    /// Routes through the bounded background queue when it is enabled
    /// (#967, returning after the enqueue rather than the remote commit)
    /// and stores synchronously otherwise. Resolves to `Ok(())` when no
    /// Turso backend is configured. Queue backpressure surfaces as an
    /// explicit error, never a silent drop.
    pub(crate) async fn store_episode_durable(&self, episode: &crate::Episode) -> Result<()> {
        match (&self.turso_storage, &self.durable_write_queue) {
            (Some(_), Some(write_queue)) => write_queue.enqueue_episode(episode.clone()).await,
            (Some(turso), None) => turso.store_episode(episode).await,
            (None, _) => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_queue_config_defaults_are_bounded_and_retrying() {
        let config = WriteQueueConfig::default();

        assert_eq!(config.max_queue_size, DEFAULT_WRITE_QUEUE_SIZE);
        assert_eq!(config.batch_size, DEFAULT_WRITE_BATCH_SIZE);
        assert_eq!(config.poll_interval_ms, DEFAULT_WRITE_POLL_INTERVAL_MS);
        assert_eq!(config.max_retries, DEFAULT_WRITE_MAX_RETRIES);
        assert_eq!(
            config.retry_base_delay_ms,
            DEFAULT_WRITE_RETRY_BASE_DELAY_MS
        );
        assert_eq!(config.retry_max_delay_ms, DEFAULT_WRITE_RETRY_MAX_DELAY_MS);
        assert!(config.max_queue_size > 0);
        assert!(config.batch_size > 0);
    }
}
