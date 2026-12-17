//! Deleting an episode reclaims every reference to it (issue #1382).
//!
//! The in-memory configuration owns a relationship graph and a spatiotemporal
//! index without any storage backend, so it is where the reference sweep can be
//! observed directly: the neighbours of a deleted episode must stop answering
//! with an edge to it, and hierarchical retrieval must stop returning it.
//!
//! The persisted configurations are covered where their rows live:
//! `memory-storage-redb/tests/episode_deletion_cascade.rs` (reopened cache) and
//! `memory-storage-turso/tests/episode_deletion_cascade.rs` (local file store).

use crate::episode::{Direction, RelationshipMetadata, RelationshipType};
use crate::{Episode, MemoryConfig, SelfLearningMemory, TaskContext, TaskType};
use uuid::Uuid;

/// Domain every fixture episode shares, so the index query is unambiguous.
const DOMAIN: &str = "deletion-cascade";

/// Start one episode and return its id.
async fn episode(memory: &SelfLearningMemory, description: &str) -> Uuid {
    memory
        .start_episode(
            description.to_string(),
            TaskContext {
                domain: DOMAIN.to_string(),
                ..TaskContext::default()
            },
            TaskType::Testing,
        )
        .await
}

/// Memory with the spatiotemporal index enabled and no storage backend.
fn indexed_memory() -> SelfLearningMemory {
    SelfLearningMemory::with_config(MemoryConfig {
        enable_spatiotemporal_indexing: true,
        ..MemoryConfig::default()
    })
}

/// Index every episode the memory currently holds.
///
/// `complete_episode` indexes an episode when it finishes; the fixtures index the
/// open episodes directly so a deletion can be observed mid-lifecycle.
async fn index_all(memory: &SelfLearningMemory) {
    let episodes: Vec<Episode> = memory.get_all_episodes().await.expect("list episodes");
    let index = memory
        .spatiotemporal_index
        .as_ref()
        .expect("index enabled by config");
    let mut guard = index.write().await;
    for episode in &episodes {
        guard.insert(episode);
    }
}

/// Whether the index still returns `id` for the fixture domain.
async fn index_contains(memory: &SelfLearningMemory, id: Uuid) -> bool {
    let index = memory
        .spatiotemporal_index
        .as_ref()
        .expect("index enabled by config");
    let guard = index.read().await;
    guard.query(DOMAIN, None, None, None, 50).contains(&id)
}

/// Seed A → B, B → A and B → C, and return `(a, b, c)`.
///
/// `References` is symmetric and needs no acyclicity check, so B → A is a legal
/// second edge between the same pair.
async fn seeded_graph(memory: &SelfLearningMemory) -> (Uuid, Uuid, Uuid) {
    let (a, b, c) = (
        episode(memory, "episode A").await,
        episode(memory, "episode B").await,
        episode(memory, "episode C").await,
    );

    memory
        .add_episode_relationship(
            a,
            b,
            RelationshipType::DependsOn,
            RelationshipMetadata::with_reason("A depends on B".to_string()),
        )
        .await
        .expect("A -> B");
    memory
        .add_episode_relationship(
            b,
            a,
            RelationshipType::References,
            RelationshipMetadata::with_reason("B references A".to_string()),
        )
        .await
        .expect("B -> A");
    memory
        .add_episode_relationship(
            b,
            c,
            RelationshipType::DependsOn,
            RelationshipMetadata::with_reason("B depends on C".to_string()),
        )
        .await
        .expect("B -> C");

    (a, b, c)
}

#[tokio::test]
async fn deleting_an_episode_leaves_no_edge_to_it() {
    let memory = indexed_memory();
    let (a, b, c) = seeded_graph(&memory).await;
    index_all(&memory).await;
    assert!(
        index_contains(&memory, a).await,
        "A is indexed before delete"
    );

    memory.delete_episode(a).await.expect("delete A");

    // Both directions went: A -> B and B -> A.
    assert!(
        memory
            .get_episode_relationships(a, Direction::Both)
            .await
            .expect("A relationships")
            .is_empty(),
        "no edge may still resolve to the deleted episode"
    );
    let remaining = memory.get_all_relationships().await.expect("inventory");
    assert_eq!(
        remaining.len(),
        1,
        "only B -> C survives, got {remaining:?}"
    );
    assert_eq!(remaining[0].from_episode_id, b);
    assert_eq!(remaining[0].to_episode_id, c);
    assert_eq!(
        memory
            .get_episode_relationships(b, Direction::Both)
            .await
            .expect("B relationships")
            .len(),
        1,
        "B keeps exactly its surviving edge to C"
    );

    // The index forgot A and kept the episodes that still exist.
    assert!(!index_contains(&memory, a).await, "A left the index");
    assert!(index_contains(&memory, b).await, "B stays indexed");
    assert!(index_contains(&memory, c).await, "C stays indexed");
}

#[tokio::test]
async fn deleting_an_episode_twice_reports_not_found() {
    let memory = indexed_memory();
    let (a, _, _) = seeded_graph(&memory).await;

    memory.delete_episode(a).await.expect("delete A");
    let error = memory
        .delete_episode(a)
        .await
        .expect_err("a second delete has nothing left to reclaim");

    assert!(
        matches!(error, crate::Error::NotFound(missing) if missing == a),
        "a completed deletion is not repeated, got {error}"
    );
}

/// A retry finishes a deletion interrupted between the rows and the references.
#[tokio::test]
async fn a_retry_reclaims_references_left_by_an_interrupted_delete() {
    let memory = indexed_memory();
    let (a, b, c) = seeded_graph(&memory).await;
    index_all(&memory).await;

    // Model the interruption: A's own rows are gone, its references are not.
    memory.episodes_fallback.write().await.remove(&a);
    assert!(memory.get_episode(a).await.is_err(), "A has no rows left");
    assert_eq!(
        memory
            .get_all_relationships()
            .await
            .expect("inventory")
            .len(),
        3,
        "the references a failed sweep would leave behind are still there"
    );
    assert!(index_contains(&memory, a).await, "A is still indexed");

    memory
        .delete_episode(a)
        .await
        .expect("the retry finishes the cleanup instead of reporting NotFound");

    let remaining = memory.get_all_relationships().await.expect("inventory");
    assert_eq!(
        remaining.len(),
        1,
        "only B -> C survives, got {remaining:?}"
    );
    assert_eq!(remaining[0].from_episode_id, b);
    assert_eq!(remaining[0].to_episode_id, c);
    assert!(!index_contains(&memory, a).await, "the retry removed A");
}
