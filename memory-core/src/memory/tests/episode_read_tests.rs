//! Read-path truth: a tier that cannot answer is not a missing episode (issue #1380).
//!
//! Pins that only a confirmed miss from every tier yields `Error::NotFound`, that
//! an unreadable tier propagates its own storage error when nothing served the
//! record, and that a cache failure still falls through to a durable hit with the
//! cache write-back kept.

use std::sync::Arc;

use uuid::Uuid;

use crate::Episode;
use crate::error::Error;
use crate::memory::SelfLearningMemory;
use crate::memory::tests::support::RecordingBackend;
use crate::types::{MemoryConfig, TaskContext, TaskType};

/// Both slots filled keeps the tiers distinct; each test scripts one of them.
fn memory_over(
    durable: &Arc<RecordingBackend>,
    cache: &Arc<RecordingBackend>,
) -> SelfLearningMemory {
    SelfLearningMemory::with_storage(MemoryConfig::default(), durable.clone(), cache.clone())
}

fn episode(task: &str) -> Episode {
    Episode::new(task.to_string(), TaskContext::default(), TaskType::Testing)
}

#[tokio::test]
async fn an_unreadable_cache_tier_is_a_storage_error_not_a_missing_episode() {
    // Nothing else can serve the record, so the failed read must surface: a
    // confirmed absence is not available.
    let durable = Arc::new(RecordingBackend::new(false));
    let cache = Arc::new(RecordingBackend::failing_episode_reads(
        "scripted cache tier down",
    ));
    let memory = memory_over(&durable, &cache);

    let result = memory.get_episode(Uuid::new_v4()).await;

    assert!(
        matches!(
            &result,
            Err(Error::Storage(message)) if message.contains("scripted cache tier down")
        ),
        "a failed cache read must surface as the cache's own error, got {result:?}"
    );
}

#[tokio::test]
async fn an_unreadable_durable_tier_is_a_storage_error_not_a_missing_episode() {
    let durable = Arc::new(RecordingBackend::failing_episode_reads(
        "scripted durable tier down",
    ));
    let cache = Arc::new(RecordingBackend::new(false));
    let memory = memory_over(&durable, &cache);

    let result = memory.get_episode(Uuid::new_v4()).await;

    assert!(
        matches!(
            &result,
            Err(Error::Storage(message)) if message.contains("scripted durable tier down")
        ),
        "a failed durable read must surface as the durable tier's own error, got {result:?}"
    );
}

#[tokio::test]
async fn a_cache_failure_still_falls_through_to_a_durable_hit() {
    let durable = Arc::new(RecordingBackend::new(false));
    let cache = Arc::new(RecordingBackend::failing_episode_reads(
        "scripted cache tier down",
    ));
    let stored = episode("served by the durable tier");
    durable.seed(stored.clone());
    let memory = memory_over(&durable, &cache);

    let result = memory.get_episode(stored.episode_id).await;

    assert!(
        matches!(
            &result,
            Ok(episode) if episode.task_description == "served by the durable tier"
        ),
        "a readable durable tier serves the record, got {result:?}"
    );
    assert_eq!(
        cache.episode_writes(),
        1,
        "a durable hit must still backfill the cache (WG-204)"
    );
}

#[tokio::test]
async fn a_confirmed_miss_from_every_tier_is_not_found() {
    let durable = Arc::new(RecordingBackend::new(false));
    let cache = Arc::new(RecordingBackend::new(false));
    let memory = memory_over(&durable, &cache);
    let missing = Uuid::new_v4();

    let result = memory.get_episode(missing).await;

    assert!(
        matches!(&result, Err(Error::NotFound(id)) if *id == missing),
        "only a confirmed miss may read as NotFound, got {result:?}"
    );
}

#[tokio::test]
async fn two_failing_tiers_report_the_first_failure_in_read_order() {
    let durable = Arc::new(RecordingBackend::failing_episode_reads(
        "scripted durable tier down",
    ));
    let cache = Arc::new(RecordingBackend::failing_episode_reads(
        "scripted cache tier down",
    ));
    let memory = memory_over(&durable, &cache);

    let result = memory.get_episode(Uuid::new_v4()).await;

    assert!(
        matches!(
            &result,
            Err(Error::Storage(message)) if message.contains("scripted cache tier down")
        ),
        "two failed reads cannot confirm absence; the first failure is reported, got {result:?}"
    );
}

#[tokio::test]
async fn a_memory_without_configured_tiers_only_confirms_absence() {
    // No storage slots: every tier read is an absent slot, which is a confirmed
    // miss rather than a failure — the case a fallback-only memory relies on.
    let memory = SelfLearningMemory::new();
    let missing = Uuid::new_v4();

    let result = memory.get_episode(missing).await;

    assert!(
        matches!(&result, Err(Error::NotFound(id)) if *id == missing),
        "an unconfigured tier confirms absence, got {result:?}"
    );
}
