//! Tests for episode-write persistence and cache invalidation.
//!
//! Covers the partial-write reporting of issue #1422 and the warm-result
//! invalidation of issue #1421.

use super::SelfLearningMemory;
use super::write_stub::{RecordingBackend, WriteOp, completed_episode};
use crate::Error;
use crate::types::MemoryConfig;
use std::sync::Arc;

/// A memory whose cache and durable slots hold the supplied backends.
fn memory_with(durable: Arc<RecordingBackend>, cache: Arc<RecordingBackend>) -> SelfLearningMemory {
    SelfLearningMemory::with_storage(
        MemoryConfig::default(),
        durable as Arc<dyn crate::StorageBackend>,
        cache as Arc<dyn crate::StorageBackend>,
    )
}

#[tokio::test]
async fn a_cache_only_failure_is_reported_not_logged() {
    let durable = Arc::new(RecordingBackend::new());
    let cache = Arc::new(RecordingBackend::new());
    cache.refuse(WriteOp::StoreEpisode);
    let memory = memory_with(Arc::clone(&durable), Arc::clone(&cache));

    let episode = completed_episode();
    let id = episode.episode_id;
    let error = memory
        .update_episode_full(&episode)
        .await
        .expect_err("a cache-only failure must not report full success");

    assert!(
        matches!(&error, Error::PartialWrite { episode_id, operation, .. }
            if *episode_id == id && *operation == "update"),
        "{error}"
    );
    assert!(error.to_string().contains("cache"), "{error}");
    assert!(
        durable.stored_episode(id).is_some(),
        "the tier that accepted the write keeps it"
    );
}

#[tokio::test]
async fn a_durable_failure_keeps_its_own_error_text() {
    let durable = Arc::new(RecordingBackend::new());
    let cache = Arc::new(RecordingBackend::new());
    let memory = memory_with(Arc::clone(&durable), Arc::clone(&cache));
    let id = seed(&memory).await;

    durable.refuse(WriteOp::StoreEpisode);
    let error = memory
        .archive_episode(id)
        .await
        .expect_err("a durable-only failure is not success");

    assert!(
        error.to_string().contains("durable write refused"),
        "the backend's own text survives: {error}"
    );
    assert!(matches!(error, Error::PartialWrite { .. }), "{error}");
}

#[tokio::test]
async fn archive_restore_and_tag_changes_report_incomplete_writes() {
    let durable = Arc::new(RecordingBackend::new());
    let cache = Arc::new(RecordingBackend::new());
    let memory = memory_with(Arc::clone(&durable), Arc::clone(&cache));
    let id = seed(&memory).await;

    memory.archive_episode(id).await.expect("archive succeeds");

    cache.refuse(WriteOp::StoreEpisode);
    let error = memory
        .restore_episode(id)
        .await
        .expect_err("restore must report the refusing tier");
    assert!(matches!(error, Error::PartialWrite { .. }), "{error}");

    let error = memory
        .add_episode_tags(id, vec!["review".to_string()])
        .await
        .expect_err("a tag change must report the refusing tier");
    assert!(matches!(error, Error::PartialWrite { .. }), "{error}");
}

#[tokio::test]
async fn an_aliased_handle_is_written_once() {
    let backend = Arc::new(RecordingBackend::new());
    let memory = memory_with(Arc::clone(&backend), Arc::clone(&backend));
    let id = seed(&memory).await;
    let before = backend
        .episode_writes
        .load(std::sync::atomic::Ordering::SeqCst);

    memory.archive_episode(id).await.expect("archive succeeds");

    let written = backend
        .episode_writes
        .load(std::sync::atomic::Ordering::SeqCst)
        - before;
    assert_eq!(
        written, 1,
        "one handle filling both slots is written once, not twice"
    );
}

#[tokio::test]
async fn a_retried_edit_repairs_the_refusing_tier() {
    let durable = Arc::new(RecordingBackend::new());
    let cache = Arc::new(RecordingBackend::new());
    let memory = memory_with(Arc::clone(&durable), Arc::clone(&cache));
    let id = seed(&memory).await;

    cache.refuse(WriteOp::StoreEpisode);
    let error = memory
        .update_episode(id, Some("repaired description".to_string()), None)
        .await
        .expect_err("the first attempt reports the cache");
    assert!(matches!(error, Error::PartialWrite { .. }), "{error}");

    // The in-memory copy already holds the new text, so the retry sees no
    // change: it must still re-apply the write instead of returning a no-op.
    cache.recover();
    memory
        .update_episode(id, Some("repaired description".to_string()), None)
        .await
        .expect("the retry converges");

    let stored = cache.stored_episode(id).expect("cache row");
    assert_eq!(stored.task_description, "repaired description");
    assert_eq!(
        durable
            .stored_episode(id)
            .expect("durable row")
            .task_description,
        stored.task_description
    );
}

#[tokio::test]
async fn a_warm_result_is_invalidated_by_edits_archival_and_deletion() {
    let backend = Arc::new(RecordingBackend::new());
    let memory = memory_with(Arc::clone(&backend), Arc::clone(&backend));
    let id = seed(&memory).await;

    async fn query(memory: &SelfLearningMemory) -> Vec<Arc<crate::Episode>> {
        memory
            .retrieve_relevant_context(
                "release check".to_string(),
                crate::types::TaskContext::default(),
                5,
            )
            .await
    }

    let before = query(&memory).await;
    assert!(before.iter().any(|episode| episode.episode_id == id));

    memory
        .update_episode(id, Some("updated description".to_string()), None)
        .await
        .expect("edit succeeds");

    let generation_after_edit = memory.query_cache.index_generation();
    let edited = query(&memory).await;
    assert!(
        edited
            .iter()
            .find(|episode| episode.episode_id == id)
            .is_some_and(|episode| episode.task_description == "updated description"),
        "a warm snapshot must not outlive the edit"
    );
    assert!(generation_after_edit > 0, "the generation advanced");

    memory.archive_episode(id).await.expect("archive succeeds");
    let archived = query(&memory).await;
    assert!(
        archived
            .iter()
            .find(|episode| episode.episode_id == id)
            .is_some_and(|episode| episode.metadata.contains_key("archived_at")),
        "the warm snapshot carries the archival instead of the pre-change copy"
    );

    memory.restore_episode(id).await.expect("restore succeeds");
    memory.delete_episode(id).await.expect("delete succeeds");
    let deleted = query(&memory).await;
    assert!(
        deleted.iter().all(|episode| episode.episode_id != id),
        "a deleted id never appears in a previously warm result"
    );
}

/// Seed one completed episode into the memory and return its id.
async fn seed(memory: &SelfLearningMemory) -> uuid::Uuid {
    let episode = completed_episode();
    let id = episode.episode_id;
    memory
        .update_episode_full(&episode)
        .await
        .expect("seed episode");
    id
}
