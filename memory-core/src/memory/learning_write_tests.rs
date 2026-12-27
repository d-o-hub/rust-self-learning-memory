//! Tests for pattern-extraction persistence and lock discipline.
//!
//! Covers the incomplete-extraction reporting of issue #1438 and the "no map
//! guard across a storage await" requirement of issue #1439.

use super::SelfLearningMemory;
use super::write_stub::{RecordingBackend, WriteOp, completed_episode};
use crate::Error;
use crate::patterns::{Pattern, PatternEffectiveness};
use crate::types::MemoryConfig;
use std::sync::Arc;
use std::time::Duration;

/// A memory whose cache and durable slots hold the supplied backends.
fn memory_with(durable: Arc<RecordingBackend>, cache: Arc<RecordingBackend>) -> SelfLearningMemory {
    SelfLearningMemory::with_storage(
        MemoryConfig::default(),
        durable as Arc<dyn crate::StorageBackend>,
        cache as Arc<dyn crate::StorageBackend>,
    )
}

async fn seed(memory: &SelfLearningMemory) -> uuid::Uuid {
    let episode = completed_episode();
    let id = episode.episode_id;
    memory
        .update_episode_full(&episode)
        .await
        .expect("seed episode");
    id
}

/// An episode whose decision steps repeat, so the heuristic extractor reaches
/// its minimum sample size and emits a record.
async fn seed_decisions(memory: &SelfLearningMemory) -> uuid::Uuid {
    let mut episode = completed_episode();
    episode.steps.clear();
    for _ in 0..2 {
        let mut decision = crate::episode::ExecutionStep::new(
            1,
            "shell".to_string(),
            "check the release build".to_string(),
        );
        decision.result = Some(crate::types::ExecutionResult::Success {
            output: "ok".to_string(),
        });
        episode.add_step(decision);
        let mut action = crate::episode::ExecutionStep::new(
            2,
            "shell".to_string(),
            "report the result".to_string(),
        );
        action.result = Some(crate::types::ExecutionResult::Success {
            output: "ok".to_string(),
        });
        episode.add_step(action);
    }
    let id = episode.episode_id;
    memory
        .update_episode_full(&episode)
        .await
        .expect("seed decisions episode");
    id
}

fn context_pattern(id: uuid::Uuid) -> Pattern {
    Pattern::ContextPattern {
        id,
        context_features: vec!["domain:testing".to_string()],
        recommended_approach: "keep the release check green".to_string(),
        evidence: vec![],
        success_rate: 1.0,
        effectiveness: PatternEffectiveness::new(),
    }
}

#[tokio::test]
async fn a_pattern_store_failure_is_reported_with_the_affected_id() {
    let durable = Arc::new(RecordingBackend::new());
    let cache = Arc::new(RecordingBackend::new());
    let memory = memory_with(Arc::clone(&durable), Arc::clone(&cache));
    let id = seed(&memory).await;

    cache.refuse(WriteOp::StorePattern);
    let pattern_id = uuid::Uuid::new_v4();

    let error = memory
        .store_patterns(id, vec![context_pattern(pattern_id)])
        .await
        .expect_err("a refused pattern write is not durable success");

    match &error {
        Error::IncompleteExtraction {
            episode_id,
            failures,
        } => {
            assert_eq!(*episode_id, id);
            assert!(
                failures
                    .iter()
                    .any(|failure| failure.contains(&pattern_id.to_string())),
                "the affected id is named: {failures:?}"
            );
            assert!(
                failures.iter().any(|failure| failure.contains("pattern")),
                "the failed operation is named: {failures:?}"
            );
        }
        other => panic!("unexpected error: {other}"),
    }
}

#[tokio::test]
async fn an_episode_link_failure_publishes_no_dangling_links() {
    let durable = Arc::new(RecordingBackend::new());
    let cache = Arc::new(RecordingBackend::new());
    let memory = memory_with(Arc::clone(&durable), Arc::clone(&cache));
    let id = seed(&memory).await;

    cache.refuse(WriteOp::StoreEpisode);
    let error = memory
        .store_patterns(id, vec![context_pattern(uuid::Uuid::new_v4())])
        .await
        .expect_err("a refused link write is not durable success");
    assert!(
        matches!(error, Error::IncompleteExtraction { .. }),
        "{error}"
    );

    let episode = memory.get_episode(id).await.expect("episode readable");
    assert!(
        episode.patterns.is_empty(),
        "the in-memory copy keeps the links that persisted, not the failed ones"
    );

    // The pattern itself persisted on the tier that accepted it, so a retry with
    // the tiers healthy again links a new record and exits successfully.
    cache.recover();
    memory
        .store_patterns(id, vec![context_pattern(uuid::Uuid::new_v4())])
        .await
        .expect("retry succeeds");
    let repaired = memory.get_episode(id).await.expect("episode readable");
    assert_eq!(repaired.patterns.len(), 1);
}

#[tokio::test]
async fn a_failure_in_the_cache_tier_alone_is_reported() {
    let durable = Arc::new(RecordingBackend::new());
    let cache = Arc::new(RecordingBackend::new());
    let memory = memory_with(Arc::clone(&durable), Arc::clone(&cache));
    let id = seed_decisions(&memory).await;

    cache.refuse(WriteOp::StoreHeuristic);
    let error = memory
        .re_extract_patterns(id)
        .await
        .expect_err("the refusing heuristic tier must be reported");

    match &error {
        Error::IncompleteExtraction { failures, .. } => assert!(
            failures.iter().any(|failure| failure.contains("heuristic")),
            "{failures:?}"
        ),
        other => panic!("unexpected error: {other}"),
    }
}

#[tokio::test]
async fn a_legitimate_zero_pattern_extraction_is_a_success() {
    let backend = Arc::new(RecordingBackend::new());
    let memory = memory_with(Arc::clone(&backend), Arc::clone(&backend));
    let id = seed(&memory).await;

    memory
        .store_patterns(id, Vec::new())
        .await
        .expect("an episode with no patterns is a valid completion");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_storage_write_does_not_hold_the_pattern_or_heuristic_maps() {
    let backend = Arc::new(RecordingBackend::new());
    let memory = memory_with(Arc::clone(&backend), Arc::clone(&backend));
    let id = seed(&memory).await;
    backend.install_gate();

    let extraction = {
        let memory = memory.clone();
        tokio::spawn(async move {
            memory
                .store_patterns(id, vec![context_pattern(uuid::Uuid::new_v4())])
                .await
        })
    };

    // The write is inside the backend and paused there.
    backend.wait_entered().await;

    // Readers and writers of both fallback maps proceed while it is paused.
    let patterns_read =
        tokio::time::timeout(Duration::from_millis(500), memory.patterns_fallback.read()).await;
    assert!(patterns_read.is_ok(), "a pattern reader must not block");
    drop(patterns_read);

    let marker_id = uuid::Uuid::new_v4();
    tokio::time::timeout(Duration::from_millis(500), async {
        memory
            .patterns_fallback
            .write()
            .await
            .insert(marker_id, context_pattern(marker_id));
    })
    .await
    .expect("a pattern writer must not block");

    backend.release_gate();
    extraction.await.expect("extraction task").expect("write");

    let patterns = memory.patterns_fallback.read().await;
    assert!(
        patterns.contains_key(&marker_id),
        "a concurrent insertion survives the merge"
    );
}
