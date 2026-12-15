//! Tests for the checkpoint projection query (`query.rs`, HY-03).

use std::sync::Arc;

use uuid::Uuid;

use super::CheckpointMeta;
use crate::Episode;
use crate::error::Error;
use crate::memory::SelfLearningMemory;
use crate::memory::tests::support::RecordingBackend;
use crate::storage::StorageBackend;
use crate::types::{MemoryConfig, TaskContext, TaskType};

fn memory_with(backend: RecordingBackend) -> (SelfLearningMemory, Arc<RecordingBackend>) {
    let concrete = Arc::new(backend);
    let durable: Arc<dyn StorageBackend> = concrete.clone();
    let cache: Arc<dyn StorageBackend> = concrete.clone();
    let memory = SelfLearningMemory::with_storage(MemoryConfig::default(), durable, cache);
    (memory, concrete)
}

fn episode_with_checkpoint(episode_id: Uuid, label: &str) -> Episode {
    let mut episode = Episode::new(
        "test".to_string(),
        TaskContext::default(),
        TaskType::Testing,
    );
    episode.episode_id = episode_id;
    episode.checkpoints.push(CheckpointMeta::new(
        episode_id,
        label.to_string(),
        1,
        None,
        None,
    ));
    episode
}

#[tokio::test]
async fn get_checkpoints_projects_from_fallback_without_storage() {
    // Arrange: fallback-only memory with one real checkpoint.
    let memory = SelfLearningMemory::new();
    let episode_id = memory
        .start_episode(
            "projection test".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;
    let created =
        crate::memory::checkpoint::checkpoint_episode(&memory, episode_id, "pause".to_string())
            .await
            .expect("checkpoint creation");

    // Act
    let projected = memory.get_checkpoints(episode_id).await;

    // Assert
    let projected = projected.expect("fallback projection");
    assert_eq!(projected, vec![created]);
}

#[tokio::test]
async fn get_checkpoints_uses_durable_projection_when_supported() {
    // Arrange: backend advertises the projection and preloads one checkpoint.
    let episode_id = Uuid::new_v4();
    let meta = CheckpointMeta::new(episode_id, "durable".to_string(), 2, None, None);
    let backend = RecordingBackend::new(true);
    backend.seed_projection(episode_id, vec![meta.clone()]);
    let (memory, backend) = memory_with(backend);

    // Act
    let projected = memory.get_checkpoints(episode_id).await;

    // Assert
    assert_eq!(projected.expect("durable projection"), vec![meta]);
    backend.assert_projection_called(1);
    backend.assert_episode_reads(0);
}

#[tokio::test]
async fn get_checkpoints_falls_back_to_full_read_when_capability_off() {
    // Arrange: backend holds the episode but does not advertise the projection.
    let episode_id = Uuid::new_v4();
    let backend = RecordingBackend::new(false);
    backend.seed(episode_with_checkpoint(episode_id, "stored"));
    let (memory, backend) = memory_with(backend);

    // Act
    let projected = memory.get_checkpoints(episode_id).await;

    // Assert
    assert_eq!(
        projected.expect("full-read fallback").len(),
        1,
        "full-episode read must still serve the list"
    );
    backend.assert_projection_called(0);
    backend.assert_episode_reads(1);
}

#[tokio::test]
async fn get_checkpoints_falls_through_when_projection_misses() {
    // Arrange: projection answers `None` while the backend holds the episode
    // (the hybrid cache-tier parity case).
    let episode_id = Uuid::new_v4();
    let backend = RecordingBackend::new(true);
    backend.seed(episode_with_checkpoint(episode_id, "stored"));
    let (memory, backend) = memory_with(backend);

    // Act
    let projected = memory.get_checkpoints(episode_id).await;

    // Assert
    assert_eq!(projected.expect("projection miss fallthrough").len(), 1);
    backend.assert_projection_called(1);
    backend.assert_episode_reads(1);
}

#[tokio::test]
async fn get_checkpoints_returns_not_found_when_missing_everywhere() {
    // Arrange: nothing holds the episode.
    let (memory, backend) = memory_with(RecordingBackend::new(true));

    // Act
    let projected = memory.get_checkpoints(Uuid::new_v4()).await;

    // Assert
    match projected {
        Err(Error::NotFound(_)) => {}
        other => panic!("expected Error::NotFound, got {other:?}"),
    }
    backend.assert_projection_called(1);
    // The full read consults the same mock as cache and durable tier (2 reads),
    // both miss, and `get_episode` surfaces `Error::NotFound`.
    backend.assert_episode_reads(2);
}
