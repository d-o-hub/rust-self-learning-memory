//! Per-episode write barrier that orders deletion after queued durable writes.
//!
//! The background queue outlives the completion call that filled it: an entry
//! can be waiting, popped into an in-flight batch, or requeued for a retry when
//! a caller deletes the same episode. Deletion that ignores that work reports
//! success and then the write upserts the row back (issue #1417).
//!
//! A deletion therefore goes through [`WriteBarrier::begin_deletion`], which
//!
//! 1. records the id as deleted, so a stale re-enqueue for it is rejected
//!    instead of resurrecting the row, and
//! 2. waits until no queued or in-flight write for *that id* remains.
//!
//! The wait is per id: deleting one episode never stalls queued writes for the
//! others. The deleted-id memory is bounded, oldest first, so a long-lived
//! process cannot grow it without limit.

use std::collections::{HashSet, VecDeque};
use tokio::sync::{Mutex, Notify};
use uuid::Uuid;

/// How many deleted episode ids are remembered to reject stale re-enqueues.
const MAX_REMEMBERED_DELETIONS: usize = 256;

/// Tracks in-flight durable writes and recently deleted episode ids.
#[derive(Default)]
pub(crate) struct WriteBarrier {
    state: Mutex<BarrierState>,
    settled: Notify,
}

#[derive(Default)]
struct BarrierState {
    /// Ids with a waiting, in-flight, or retry-pending durable write.
    pending: HashSet<Uuid>,
    deleted: HashSet<Uuid>,
    /// Insertion order of `deleted`, so the cap evicts the oldest id first.
    deletion_order: VecDeque<Uuid>,
}

impl WriteBarrier {
    /// Record that `id` has durable work outstanding.
    pub(crate) async fn track(&self, id: Uuid) {
        self.state.lock().await.pending.insert(id);
    }

    /// Record that no durable work for `id` remains.
    pub(crate) async fn settle(&self, id: Uuid) {
        {
            let mut state = self.state.lock().await;
            state.pending.remove(&id);
        }
        self.settled.notify_waiters();
    }

    /// Whether `id` currently has durable work outstanding.
    pub(crate) async fn is_pending(&self, id: Uuid) -> bool {
        self.state.lock().await.pending.contains(&id)
    }

    /// Whether `id` was deleted and must not be written again.
    pub(crate) async fn is_deleted(&self, id: Uuid) -> bool {
        self.state.lock().await.deleted.contains(&id)
    }

    /// Snapshot of the ids a worker must not persist.
    pub(crate) async fn deleted_ids(&self) -> HashSet<Uuid> {
        self.state.lock().await.deleted.clone()
    }

    /// Mark `id` as deleted and wait until its outstanding writes have settled.
    ///
    /// The tombstone is recorded *before* the wait, so any enqueue that races
    /// this deletion is rejected rather than queued behind it.
    pub(crate) async fn begin_deletion(&self, id: Uuid) {
        self.remember_deletion(id).await;
        self.settled.notify_waiters();
        self.wait_until_settled(id).await;
    }

    /// Record the tombstone for `id`, evicting the oldest one past the cap.
    async fn remember_deletion(&self, id: Uuid) {
        let mut state = self.state.lock().await;
        if !state.deleted.insert(id) {
            return;
        }
        state.deletion_order.push_back(id);
        while state.deletion_order.len() > MAX_REMEMBERED_DELETIONS {
            let Some(evicted) = state.deletion_order.pop_front() else {
                break;
            };
            state.deleted.remove(&evicted);
        }
    }

    /// Lift the tombstone for `id`.
    ///
    /// Used when the deletion itself failed: the episode still exists, so a
    /// later completion for it must be persisted normally.
    pub(crate) async fn abort_deletion(&self, id: Uuid) {
        let mut state = self.state.lock().await;
        if state.deleted.remove(&id) {
            state.deletion_order.retain(|deleted| *deleted != id);
        }
    }

    /// Wait until `id` has no durable work outstanding.
    pub(crate) async fn wait_until_settled(&self, id: Uuid) {
        loop {
            let notified = self.settled.notified();
            tokio::pin!(notified);
            // Register before the check so a settle between them cannot be lost.
            notified.as_mut().enable();

            if !self.is_pending(id).await {
                return;
            }

            notified.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::time::timeout;

    #[tokio::test]
    async fn deletion_waits_until_the_id_settles() {
        let barrier = WriteBarrier::default();
        let id = Uuid::new_v4();
        barrier.track(id).await;

        let waiting = barrier.begin_deletion(id);
        let settled = timeout(Duration::from_millis(50), waiting).await;
        assert!(settled.is_err(), "a pending write must hold the deletion");

        barrier.settle(id).await;
        assert!(
            timeout(Duration::from_millis(500), barrier.wait_until_settled(id))
                .await
                .is_ok(),
            "the deletion must proceed once the write settles"
        );
    }

    #[tokio::test]
    async fn deletion_of_one_id_does_not_wait_for_another() {
        let barrier = WriteBarrier::default();
        let deleted = Uuid::new_v4();
        let other = Uuid::new_v4();
        barrier.track(deleted).await;
        barrier.track(other).await;

        barrier.settle(deleted).await;
        assert!(
            timeout(Duration::from_millis(500), barrier.begin_deletion(deleted))
                .await
                .is_ok(),
            "a queued write for another episode must not stall this deletion"
        );
        assert!(
            barrier.is_pending(other).await,
            "the unrelated write stays tracked"
        );
    }

    #[tokio::test]
    async fn a_deleted_id_is_rejected_until_the_deletion_is_aborted() {
        let barrier = WriteBarrier::default();
        let id = Uuid::new_v4();

        barrier.begin_deletion(id).await;
        assert!(barrier.is_deleted(id).await);

        barrier.abort_deletion(id).await;
        assert!(
            !barrier.is_deleted(id).await,
            "a failed deletion must allow later writes for the id"
        );
    }

    #[tokio::test]
    async fn remembered_deletions_are_bounded_oldest_first() {
        let barrier = WriteBarrier::default();
        let first = Uuid::new_v4();
        barrier.begin_deletion(first).await;

        for _ in 0..MAX_REMEMBERED_DELETIONS {
            barrier.begin_deletion(Uuid::new_v4()).await;
        }

        assert!(
            !barrier.is_deleted(first).await,
            "the oldest tombstone is evicted once the cap is reached"
        );
    }
}
