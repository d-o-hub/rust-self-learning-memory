//! Deleting a cached episode reclaims every row that named it (issue #1382).
//!
//! The cache stores relationships, episode↔pattern links, summaries and vectors
//! in tables keyed by their own id, so deleting the episode row alone used to
//! leave all of them behind: a neighbour still resolved to the deleted episode
//! and its vector stayed matchable. Every assertion below is made through a
//! **reopened** database file, so what it reads is the persisted state rather
//! than anything the deleting handle still held.
//!
//! The seeded graph comes from `do_memory_test_utils::episode_deletion_fixture`,
//! shared with the Turso test so the two backends are compared on one fixture.

#![allow(clippy::expect_used)]

use do_memory_core::StorageBackend;
use do_memory_core::embeddings::EmbeddingStorageBackend;
use do_memory_core::episode::Direction;
use do_memory_storage_redb::RedbStorage;
use do_memory_test_utils::episode_deletion_fixture as fixture;
use tempfile::TempDir;
use uuid::Uuid;

/// Open a cache in `dir`.
async fn open(dir: &TempDir) -> RedbStorage {
    RedbStorage::new(&dir.path().join("cascade.redb"))
        .await
        .expect("open redb cache")
}

/// Seed both vector layouts the cache can hold for `episode_id`.
///
/// `episode_<id>` is what `EmbeddingStorageBackend::store_episode_embedding`
/// writes; the identity-scoped key is what the core's adapter writes. Both belong
/// to the episode, so deleting it has to stop both from resolving.
async fn seed_vectors(storage: &RedbStorage, episode_id: Uuid) {
    storage
        .store_episode_embedding(episode_id, vec![0.1, 0.2, 0.3])
        .await
        .expect("store legacy episode embedding");
    storage
        .store_embedding(
            &fixture::scoped_episode_embedding_key(episode_id),
            vec![0.4, 0.5],
        )
        .await
        .expect("store scoped episode embedding");
}

/// How many episode↔pattern links the cache still holds for `episode_id`.
async fn pattern_links(storage: &RedbStorage, episode_id: Uuid) -> usize {
    storage
        .get_episode_pattern_relationships(episode_id)
        .await
        .expect("pattern links")
        .len()
}

/// Whether the cache still holds a summary for `episode_id`.
async fn summary_is_gone(storage: &RedbStorage, episode_id: Uuid) -> bool {
    storage
        .get_episode_summary(episode_id)
        .await
        .expect("read summary")
        .is_none()
}

#[tokio::test]
async fn deleting_an_episode_reclaims_every_reference_after_reopen() {
    let dir = TempDir::new().expect("temp dir");
    let seeded = {
        let storage = open(&dir).await;
        let seeded = fixture::seed_deletion_fixture(&storage)
            .await
            .expect("seed");
        seed_vectors(&storage, seeded.a).await;
        storage.delete_episode(seeded.a).await.expect("delete A");
        seeded
    };

    let storage = open(&dir).await;

    assert!(
        storage
            .get_episode(seeded.a)
            .await
            .expect("read A")
            .is_none(),
        "the episode row is gone"
    );

    // The whole relationship inventory: A's edges in both directions went, the
    // edge between the two survivors stayed.
    let inventory = storage
        .get_all_relationships()
        .await
        .expect("relationship inventory");
    assert_eq!(
        inventory.len(),
        1,
        "only B -> C survives, got {inventory:?}"
    );
    assert_eq!(inventory[0].from_episode_id, seeded.b);
    assert_eq!(inventory[0].to_episode_id, seeded.c);
    assert!(
        storage
            .get_relationships(seeded.a, Direction::Both)
            .await
            .expect("A relationships")
            .is_empty(),
        "no edge still resolves to the deleted episode"
    );
    assert_eq!(
        storage
            .get_relationships(seeded.b, Direction::Both)
            .await
            .expect("B relationships")
            .len(),
        1,
        "B keeps exactly its surviving edge"
    );

    // Episode↔pattern links: the deleted episode's went, the surviving one's
    // stayed, and the pattern itself was not touched.
    assert_eq!(
        pattern_links(&storage, seeded.a).await,
        0,
        "A's link is gone"
    );
    assert_eq!(
        pattern_links(&storage, seeded.b).await,
        1,
        "B keeps its link"
    );
    assert!(
        storage
            .get_pattern(seeded.pattern_id)
            .await
            .expect("read pattern")
            .is_some(),
        "the shared pattern survives"
    );

    // Summary and vectors: both key layouts stopped resolving, and the vector
    // table no longer lists the episode at all.
    assert!(
        summary_is_gone(&storage, seeded.a).await,
        "A's summary is gone"
    );
    assert!(
        storage
            .get_episode_embedding(seeded.a)
            .await
            .expect("legacy embedding lookup")
            .is_none(),
        "the legacy episode embedding is gone"
    );
    assert!(
        storage
            .get_embedding(&fixture::scoped_episode_embedding_key(seeded.a))
            .await
            .expect("scoped embedding lookup")
            .is_none(),
        "the identity-scoped episode embedding is gone"
    );
    let listed = storage.list_embedding_ids().await.expect("list vectors");
    assert!(
        listed.is_empty(),
        "no vector still names the deleted episode, got {listed:?}"
    );

    // The survivors are untouched.
    for survivor in [seeded.b, seeded.c] {
        assert!(
            storage.get_episode(survivor).await.expect("read").is_some(),
            "episode {survivor} survives"
        );
    }
}

/// A retried deletion finishes rather than failing on what it already removed.
#[tokio::test]
async fn deleting_the_same_episode_twice_is_a_no_op() {
    let dir = TempDir::new().expect("temp dir");
    let storage = open(&dir).await;
    let seeded = fixture::seed_deletion_fixture(&storage)
        .await
        .expect("seed");

    storage.delete_episode(seeded.a).await.expect("delete A");
    // #1328's retry semantics, kept by #1382: the second call must not trip over
    // the rows the first one already removed.
    storage
        .delete_episode(seeded.a)
        .await
        .expect("idempotent retry");

    assert_eq!(
        storage
            .get_all_relationships()
            .await
            .expect("inventory")
            .len(),
        1,
        "only B -> C is left after the retried delete"
    );
    assert_eq!(
        pattern_links(&storage, seeded.b).await,
        1,
        "B keeps its link"
    );
    assert!(
        storage
            .get_pattern(seeded.pattern_id)
            .await
            .expect("pattern")
            .is_some(),
        "the shared pattern survives the retry"
    );
}

#[tokio::test]
async fn removing_one_pattern_link_is_idempotent() {
    let dir = TempDir::new().expect("temp dir");
    let storage = open(&dir).await;
    fixture::check_pattern_link_removal(&storage)
        .await
        .expect("remove pattern link twice");
}
