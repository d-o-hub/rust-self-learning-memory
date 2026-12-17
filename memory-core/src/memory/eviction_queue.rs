//! Identity-stamped retry queue for capacity-eviction failures (issue #1381).
//!
//! Capacity eviction can leave backend delete failures behind; those failures
//! wait in [`EvictionFailureQueue`] until a reconciliation pass retries them.
//! Two properties make the hand-off safe when a pass awaits backend I/O:
//!
//! - **Identity.** Every queued failure is stamped with a monotonically
//!   increasing sequence number when it is enqueued. A pass removes exactly the
//!   rows it processed, matched by that number, so a failure appended while the
//!   pass awaited survives — including a second failure for an episode id the
//!   pass has already retried.
//! - **Serialization.** [`EvictionFailureQueue::begin_pass`] hands out a guard
//!   only one reconciliation pass can hold, so two concurrent passes never retry
//!   the same row. Dropping the guard releases it, which is what makes a
//!   cancelled pass safe: rows are only removed after their retry finished, so a
//!   dropped pass leaves every unprocessed row queued.
//!
//! The queue lock is a [`tokio::sync::RwLock`] that is never held across a
//! backend await; the pass guard spans the I/O, and it serializes passes rather
//! than protecting queue data.

use super::eviction::EvictionBackendFailure;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::{Mutex, MutexGuard, RwLock};

/// One queued failure plus the identity it was enqueued under.
#[derive(Debug, Clone)]
pub(super) struct QueuedEvictionFailure {
    /// Monotonic identity minted at enqueue time; `0` is never handed out.
    pub(super) seq: u64,
    /// The backend failure to retry.
    pub(super) failure: EvictionBackendFailure,
}

/// Result of retrying one queued row: `None` means the retry succeeded.
#[derive(Debug, Clone)]
pub(super) struct EvictionRetryOutcome {
    /// Identity of the row this pass retried.
    pub(super) seq: u64,
    /// Replacement failure when the retry failed again.
    pub(super) failure: Option<EvictionBackendFailure>,
}

/// Pending capacity-eviction failures, stamped with queue identities.
#[derive(Debug, Default)]
pub(super) struct EvictionFailureQueue {
    next_seq: AtomicU64,
    rows: RwLock<Vec<QueuedEvictionFailure>>,
    pass: Mutex<()>,
}

impl EvictionFailureQueue {
    /// Append `failures`, each under a fresh identity.
    ///
    /// A failure for an `(episode_id, backend)` pair that is already queued
    /// becomes a separate row: the retries are independent, and the older row
    /// must not be dropped when the newer one arrives.
    pub(super) async fn enqueue(&self, failures: &[EvictionBackendFailure]) {
        if failures.is_empty() {
            return;
        }
        let stamped: Vec<QueuedEvictionFailure> = failures
            .iter()
            .map(|failure| QueuedEvictionFailure {
                seq: self.next_seq.fetch_add(1, Ordering::Relaxed) + 1,
                failure: failure.clone(),
            })
            .collect();
        self.rows.write().await.extend(stamped);
    }

    /// Take the pass guard, serializing reconciliation passes.
    pub(super) async fn begin_pass(&self) -> MutexGuard<'_, ()> {
        self.pass.lock().await
    }

    /// Snapshot the queue for one pass; this is that pass's whole assignment.
    pub(super) async fn snapshot(&self) -> Vec<QueuedEvictionFailure> {
        self.rows.read().await.clone()
    }

    /// Apply one pass's outcomes to the rows it processed.
    ///
    /// A failed retry rewrites the error on its own row (identity preserved), a
    /// successful retry removes exactly that row, and rows appended while the
    /// pass awaited keep their identity and stay queued.
    pub(super) async fn apply(&self, outcomes: &[EvictionRetryOutcome]) {
        let mut rows = self.rows.write().await;
        for outcome in outcomes {
            match &outcome.failure {
                Some(failure) => {
                    if let Some(row) = rows.iter_mut().find(|row| row.seq == outcome.seq) {
                        row.failure = failure.clone();
                    }
                }
                None => rows.retain(|row| row.seq != outcome.seq),
            }
        }
    }

    /// Every failure still queued, in enqueue order.
    pub(super) async fn pending(&self) -> Vec<EvictionBackendFailure> {
        self.rows
            .read()
            .await
            .iter()
            .map(|row| row.failure.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::eviction::EvictionBackend;
    use uuid::Uuid;

    fn failure(episode_id: Uuid, error: &str) -> EvictionBackendFailure {
        EvictionBackendFailure {
            episode_id,
            backend: EvictionBackend::Durable,
            error: error.to_string(),
        }
    }

    #[tokio::test]
    async fn enqueue_stamps_increasing_identities() {
        let queue = EvictionFailureQueue::default();
        queue.enqueue(&[failure(Uuid::nil(), "first")]).await;
        queue.enqueue(&[failure(Uuid::nil(), "second")]).await;

        let snapshot = queue.snapshot().await;
        assert_eq!(snapshot.len(), 2, "identical ids stay separate rows");
        assert!(snapshot[0].seq < snapshot[1].seq, "identities increase");
        assert_eq!(snapshot[0].seq, 1, "the first identity is 1");
    }

    #[tokio::test]
    async fn apply_keeps_rows_appended_after_the_snapshot() {
        let queue = EvictionFailureQueue::default();
        queue.enqueue(&[failure(Uuid::nil(), "processed")]).await;
        let snapshot = queue.snapshot().await;

        // A concurrent completion appends a second row while the pass awaits.
        queue.enqueue(&[failure(Uuid::nil(), "appended")]).await;

        let outcomes: Vec<EvictionRetryOutcome> = snapshot
            .iter()
            .map(|row| EvictionRetryOutcome {
                seq: row.seq,
                failure: None,
            })
            .collect();
        queue.apply(&outcomes).await;

        let pending = queue.pending().await;
        assert_eq!(pending.len(), 1, "the appended row survives");
        assert_eq!(pending[0].error, "appended");
    }

    #[tokio::test]
    async fn apply_updates_a_failed_retry_in_place() {
        let queue = EvictionFailureQueue::default();
        queue.enqueue(&[failure(Uuid::nil(), "original")]).await;
        let snapshot = queue.snapshot().await;

        queue
            .apply(&[EvictionRetryOutcome {
                seq: snapshot[0].seq,
                failure: Some(failure(Uuid::nil(), "retry failed")),
            }])
            .await;

        let pending = queue.pending().await;
        assert_eq!(pending.len(), 1, "a failed retry stays queued");
        assert_eq!(pending[0].error, "retry failed", "error text is refreshed");
        assert_eq!(
            queue.snapshot().await[0].seq,
            snapshot[0].seq,
            "the identity is preserved so later passes still match the row"
        );
    }
}
