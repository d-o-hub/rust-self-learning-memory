//! Durable write queue configuration and statistics (issue #967).
//!
//! Split out of `durable_write_queue.rs` to stay inside the per-file size
//! ceiling; the queue itself re-exports these types.

use uuid::Uuid;

/// Default maximum queued episodes before backpressure rejects writes.
pub const DEFAULT_WRITE_QUEUE_SIZE: usize = 1000;
/// Default episodes per transactional batch commit.
pub const DEFAULT_WRITE_BATCH_SIZE: usize = 50;
/// Default worker poll interval (ms) when the queue is empty.
pub const DEFAULT_WRITE_POLL_INTERVAL_MS: u64 = 100;
/// Default maximum batch retries before a write is declared permanently failed.
pub const DEFAULT_WRITE_MAX_RETRIES: u32 = 3;
/// Default base retry delay (ms); doubled per attempt up to the max.
pub const DEFAULT_WRITE_RETRY_BASE_DELAY_MS: u64 = 100;
/// Default maximum retry delay (ms).
pub const DEFAULT_WRITE_RETRY_MAX_DELAY_MS: u64 = 5000;
/// Maximum permanently-failed episode IDs retained for operator inspection.
pub(crate) const MAX_RETAINED_FAILURES: usize = 256;

/// Configuration for the background durable-write queue.
#[derive(Debug, Clone)]
pub struct WriteQueueConfig {
    /// Maximum queued episodes (0 = unlimited). Full queues reject writes.
    pub max_queue_size: usize,
    /// Episodes per transactional batch commit.
    pub batch_size: usize,
    /// Worker poll interval when the queue is empty (milliseconds).
    pub poll_interval_ms: u64,
    /// Maximum batch retries before permanent failure.
    pub max_retries: u32,
    /// Base retry delay (milliseconds, doubled per attempt).
    pub retry_base_delay_ms: u64,
    /// Maximum retry delay (milliseconds).
    pub retry_max_delay_ms: u64,
}

impl Default for WriteQueueConfig {
    fn default() -> Self {
        Self {
            max_queue_size: DEFAULT_WRITE_QUEUE_SIZE,
            batch_size: DEFAULT_WRITE_BATCH_SIZE,
            poll_interval_ms: DEFAULT_WRITE_POLL_INTERVAL_MS,
            max_retries: DEFAULT_WRITE_MAX_RETRIES,
            retry_base_delay_ms: DEFAULT_WRITE_RETRY_BASE_DELAY_MS,
            retry_max_delay_ms: DEFAULT_WRITE_RETRY_MAX_DELAY_MS,
        }
    }
}

/// Snapshot of durable-write queue operations.
#[derive(Debug, Clone, Default)]
pub struct WriteQueueStats {
    /// Total episodes accepted into the queue.
    pub total_enqueued: u64,
    /// Total episodes acknowledged by the durable backend.
    pub total_written: u64,
    /// Total episodes declared permanently failed.
    pub total_failed: u64,
    /// Total episodes requeued after a failed batch attempt.
    pub total_retried: u64,
    /// Episodes currently waiting (excludes the in-flight batch).
    pub current_depth: usize,
    /// Age of the oldest waiting write in milliseconds (0 when empty).
    pub oldest_enqueued_age_ms: u64,
    /// Permanently-failed episode IDs, oldest first (capped).
    pub failed_episode_ids: Vec<Uuid>,
    /// Writes rejected because their episode had already been deleted (#1417).
    pub total_rejected_after_deletion: u64,
}
