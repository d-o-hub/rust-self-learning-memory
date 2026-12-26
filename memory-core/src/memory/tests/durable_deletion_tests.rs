//! Deletion ordered after the durable writes queued for the same episode (#1417).
//!
//! Completion returns once the durable write is *enqueued*, so the row can land
//! after the caller already deleted the episode. These tests park a queued write
//! at the durable tier, delete the episode while it is parked, and then assert
//! the write landed first and the id stays gone.

#![allow(clippy::expect_used)]

use std::sync::Arc;
use std::time::Duration;

use crate::Episode;
use crate::SelfLearningMemory;
use crate::memory::durable_write_queue::WriteQueueConfig;
use crate::storage::StorageBackend;
use crate::types::{ComplexityLevel, MemoryConfig, TaskContext, TaskType};

use super::support::RecordingBackend;

/// A memory whose durable tier is the recording double and whose queue drains
/// immediately, with the queue enabled unless `durable_queue` is false.
fn memory_with_tier(tier: &Arc<RecordingBackend>, durable_queue: bool) -> SelfLearningMemory {
    let backend: Arc<dyn StorageBackend> = Arc::clone(tier) as Arc<dyn StorageBackend>;
    let memory =
        SelfLearningMemory::with_storage(MemoryConfig::default(), Arc::clone(&backend), backend);
    if !durable_queue {
        return memory;
    }
    let memory = memory.enable_durable_writes(WriteQueueConfig {
        poll_interval_ms: 1,
        batch_size: 1,
        retry_base_delay_ms: 10,
        ..WriteQueueConfig::default()
    });
    memory.start_durable_workers();
    memory
}

fn context() -> TaskContext {
    TaskContext {
        domain: "web-api".to_string(),
        language: None,
        framework: None,
        complexity: ComplexityLevel::Simple,
        tags: Vec::new(),
    }
}

/// An episode the caller just started, ready to be handed to the queue.
async fn episode_on_tape(memory: &SelfLearningMemory) -> Episode {
    let id = memory
        .start_episode(
            "fix the flaky login test".to_string(),
            context(),
            TaskType::Testing,
        )
        .await;
    memory.get_episode(id).await.expect("episode exists")
}

/// A deletion issued while a queued write is still in flight waits for it, so the
/// write cannot resurrect the row afterwards (issue #1417).
#[tokio::test]
async fn deletion_waits_for_an_in_flight_durable_write() {
    let tier = Arc::new(RecordingBackend::new(false));
    let memory = Arc::new(memory_with_tier(&tier, true));

    let episode = episode_on_tape(&memory).await;
    let id = episode.episode_id;
    tier.gate(id);

    memory
        .store_episode_durable(&episode)
        .await
        .expect("enqueue durable write");
    tier.wait_until_writing().await;

    let deleting = {
        let memory = Arc::clone(&memory);
        tokio::spawn(async move { memory.delete_episode(id).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !deleting.is_finished(),
        "deletion must wait for the queued write instead of racing it"
    );

    tier.release(id);
    deleting
        .await
        .expect("delete task")
        .expect("deletion succeeds after the write lands");

    assert!(!tier.holds(id), "the episode must not remain in the tier");
    assert!(
        tier.resurrected_ids().is_empty(),
        "no write may recreate a deleted episode"
    );
}

/// A retry-in-backoff write also holds the deletion, and the deletion still wins
/// once the retry commits (issue #1417).
#[tokio::test]
async fn deletion_waits_for_a_write_in_retry_backoff() {
    let tier = Arc::new(RecordingBackend::new(false));
    let memory = Arc::new(memory_with_tier(&tier, true));

    let episode = episode_on_tape(&memory).await;
    let id = episode.episode_id;
    tier.fail_next_writes(1);

    memory
        .store_episode_durable(&episode)
        .await
        .expect("enqueue durable write");
    tier.wait_until_writing().await;

    memory.delete_episode(id).await.expect("delete");
    assert!(
        !tier.holds(id),
        "the retried write must not outlive the delete"
    );
    assert!(
        tier.resurrected_ids().is_empty(),
        "a retry may not recreate a deleted episode"
    );
}

/// A stale re-enqueue for a deleted id is rejected instead of resurrecting the
/// row (issue #1417).
#[tokio::test]
async fn re_enqueueing_a_deleted_episode_is_rejected() {
    let tier = Arc::new(RecordingBackend::new(false));
    let memory = Arc::new(memory_with_tier(&tier, true));

    let episode = episode_on_tape(&memory).await;
    let id = episode.episode_id;
    memory
        .store_episode_durable(&episode)
        .await
        .expect("enqueue");
    memory.delete_episode(id).await.expect("delete");
    let writes_after_delete = tier.episode_writes();

    memory
        .store_episode_durable(&episode)
        .await
        .expect("a stale write is rejected without failing the caller");
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert_eq!(
        tier.episode_writes(),
        writes_after_delete,
        "a rejected stale write must not reach the tier"
    );
    assert!(!tier.holds(id));
    assert_eq!(tier.resurrected_ids(), Vec::<uuid::Uuid>::new());
}

/// The synchronous path (no queue) keeps the plain contract: the row is gone
/// (issue #1417).
#[tokio::test]
async fn deletion_without_a_queue_removes_the_row() {
    let tier = Arc::new(RecordingBackend::new(false));
    let memory = Arc::new(memory_with_tier(&tier, false));

    let episode = episode_on_tape(&memory).await;
    let id = episode.episode_id;
    memory
        .store_episode_durable(&episode)
        .await
        .expect("synchronous store");
    assert!(tier.holds(id));

    memory.delete_episode(id).await.expect("delete");
    assert!(!tier.holds(id));
    assert_eq!(tier.resurrected_ids(), Vec::<uuid::Uuid>::new());
}

/// A failed tier deletion keeps the episode writable: the tombstone is lifted
/// (issue #1417).
#[tokio::test]
async fn a_failed_deletion_leaves_the_episode_writable() {
    let tier = Arc::new(RecordingBackend::new(false));
    let memory = Arc::new(memory_with_tier(&tier, true));

    let episode = episode_on_tape(&memory).await;
    let id = episode.episode_id;
    tier.fail_next_deletes(1);

    memory
        .store_episode_durable(&episode)
        .await
        .expect("enqueue");
    memory
        .flush_durable_writes(Duration::from_secs(5))
        .await
        .expect("the queued write lands");

    assert!(
        memory.delete_episode(id).await.is_err(),
        "the tier refuses this deletion"
    );

    // The episode still exists, so a later completion for it must still persist.
    memory
        .store_episode_durable(&episode)
        .await
        .expect("writes for an episode whose deletion failed are accepted");
    memory
        .flush_durable_writes(Duration::from_secs(5))
        .await
        .expect("the re-queued write lands");
    assert!(tier.holds(id), "the episode is still durably present");
    assert!(
        tier.resurrected_ids().is_empty(),
        "the write was accepted because the deletion failed, not against it"
    );
}
