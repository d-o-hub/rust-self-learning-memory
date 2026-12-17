//! Deleting a Turso episode reclaims every row that named it (issue #1382).
//!
//! The schema declares `ON DELETE CASCADE` on the tables that reference an
//! episode. Whether those cascades fire depends on the connection's
//! `PRAGMA foreign_keys`, so the first test **measures** it on a connection of
//! this store instead of assuming either answer, and then shows what a cascade
//! can never cover: embedding rows carry no foreign key, and a deletion whose
//! parent row is already gone has no parent delete left to cascade from.
//!
//! Local file-backed stores only: no network dependency, and the same fixture
//! shape the crate's other local-database tests use. The seeded graph comes from
//! `do_memory_test_utils::episode_deletion_fixture`, shared with the redb test.

#![allow(clippy::expect_used)]

use do_memory_core::embeddings::EmbeddingStorageBackend;
use do_memory_core::episode::{Direction, EpisodeRelationship, RelationshipType};
use do_memory_core::{Error, StorageBackend};
use do_memory_storage_turso::TursoStorage;
use do_memory_test_utils::episode_deletion_fixture as fixture;
use uuid::Uuid;

/// A local file-backed store with the full schema applied.
async fn local_store() -> (TursoStorage, tempfile::TempDir) {
    let (storage, dir) = do_memory_test_utils::temp_local_storage().await;
    storage
        .initialize_schema()
        .await
        .expect("initialize schema");
    (storage, dir)
}

/// The connection's `PRAGMA foreign_keys` value.
async fn foreign_keys(storage: &TursoStorage) -> i64 {
    storage
        .with_connection(async |conn| {
            let mut rows = conn.query("PRAGMA foreign_keys", ()).await.map_err(|e| {
                Error::Storage(format!("Failed to read PRAGMA foreign_keys: {}", e))
            })?;
            let row = rows
                .next()
                .await
                .map_err(|e| Error::Storage(format!("Failed to read pragma row: {}", e)))?
                .ok_or_else(|| Error::Storage("PRAGMA foreign_keys returned no row".to_string()))?;
            row.get(0)
                .map_err(|e| Error::Storage(format!("Failed to parse pragma value: {}", e)))
        })
        .await
        .expect("read pragma")
}

/// Foreign-key enforcement is ON for this store's connections, and the rows no
/// cascade can reach are still cleaned up explicitly (issue #1382).
///
/// The measurement below is the evidence for the design: `libsql-ffi` compiles
/// its bundled `SQLite` with `-DSQLITE_DEFAULT_FOREIGN_KEYS=1`, so the schema's
/// cascades **do** fire here - the deletion therefore cannot rely on them being
/// off, and equally must not rely on them being on, because the guarantee comes
/// from a build flag of the bundled engine rather than from anything this crate
/// configures. Both directions are covered: the cascade removes the relational
/// rows, and `delete_episode` removes the rows no cascade can see (embeddings,
/// which declare no foreign key) plus the rows a retried deletion must still
/// reclaim after the parent row is already gone.
#[tokio::test]
async fn cascades_fire_and_delete_episode_still_cleans_up_what_they_cannot_reach() {
    let (storage, _dir) = local_store().await;

    assert_eq!(
        foreign_keys(&storage).await,
        1,
        "libsql-ffi builds bundled `SQLite` with -DSQLITE_DEFAULT_FOREIGN_KEYS=1, \
         so the schema's ON DELETE CASCADE clauses fire on this store. A 0 here \
         means the cascades are inert, which the deletion also handles: it \
         removes every dependent row explicitly."
    );

    let a = fixture::episode("A");
    let b = fixture::episode("B");
    for episode in [&a, &b] {
        storage.store_episode(episode).await.expect("store episode");
    }
    storage
        .store_relationship(&EpisodeRelationship::with_reason(
            a.episode_id,
            b.episode_id,
            RelationshipType::DependsOn,
            "A depends on B".to_string(),
        ))
        .await
        .expect("store relationship");
    storage
        .store_episode_embedding(a.episode_id, vec![0.3; 384])
        .await
        .expect("store embedding");

    // A raw parent delete, bypassing `delete_episode`: the declared cascade runs
    // for the relational tables, so the edge goes with it…
    let deleted = storage
        .with_connection(async |conn| {
            conn.execute(
                "DELETE FROM episodes WHERE episode_id = ?",
                libsql::params![a.episode_id.to_string()],
            )
            .await
            .map_err(|e| Error::Storage(format!("Failed to delete episode row: {}", e)))
        })
        .await
        .expect("raw episode delete");
    assert_eq!(deleted, 1, "the fixture episode row was deleted");
    assert!(
        storage
            .get_relationships(a.episode_id, Direction::Both)
            .await
            .expect("relationships after raw delete")
            .is_empty(),
        "the declared cascade removed the relationship row"
    );

    // …while the embedding has no foreign key at all, so nothing cascaded it and
    // it is exactly what the explicit deletion exists for.
    assert!(
        storage
            .get_episode_embedding(a.episode_id)
            .await
            .expect("embedding after raw delete")
            .is_some(),
        "an embedding row declares no foreign key, so no cascade can remove it"
    );
    storage
        .delete_episode(a.episode_id)
        .await
        .expect("delete reclaims the orphaned vector");
    assert!(
        storage
            .get_episode_embedding(a.episode_id)
            .await
            .expect("embedding after delete")
            .is_none(),
        "the explicit delete removed the vector the cascade could not reach"
    );
    assert!(
        storage
            .get_episode(b.episode_id)
            .await
            .expect("read B")
            .is_some()
    );
}

/// Every stored relationship as a sorted `(from, to)` pair.
async fn edge_inventory(storage: &TursoStorage) -> Vec<(Uuid, Uuid)> {
    let mut edges: Vec<(Uuid, Uuid)> = storage
        .get_all_relationships()
        .await
        .expect("relationship inventory")
        .into_iter()
        .map(|relationship| (relationship.from_episode_id, relationship.to_episode_id))
        .collect();
    edges.sort_unstable();
    edges
}

#[tokio::test]
async fn deleting_an_episode_reclaims_every_reference() {
    let (storage, _dir) = local_store().await;
    let seeded = fixture::seed_deletion_fixture(&storage)
        .await
        .expect("seed");
    storage
        .store_embedding(
            &fixture::scoped_episode_embedding_key(seeded.a),
            vec![0.2; 384],
        )
        .await
        .expect("store scoped episode embedding");

    storage.delete_episode(seeded.a).await.expect("delete A");

    // The episode row is gone, and so is every edge in either direction: the
    // whole inventory is the surviving B -> C.
    assert!(
        storage
            .get_episode(seeded.a)
            .await
            .expect("read A")
            .is_none(),
        "the episode row is gone"
    );
    assert_eq!(
        edge_inventory(&storage).await,
        vec![(seeded.b, seeded.c)],
        "only the surviving B -> C edge remains"
    );

    // Pattern links: A's went, B's stayed, the pattern itself was not touched.
    assert!(
        storage
            .get_episode_pattern_relationships(seeded.a)
            .await
            .expect("A pattern links")
            .is_empty(),
        "the deleted episode's pattern link is gone"
    );
    assert_eq!(
        storage
            .get_episode_pattern_relationships(seeded.b)
            .await
            .expect("B pattern links")
            .len(),
        1,
        "the surviving episode keeps its link to the shared pattern"
    );
    assert!(
        storage
            .get_pattern(seeded.pattern_id)
            .await
            .expect("read pattern")
            .is_some(),
        "the shared pattern survives"
    );

    // Summary and both vector layouts stopped resolving…
    assert!(
        storage
            .get_episode_summary(seeded.a)
            .await
            .expect("read summary")
            .is_none(),
        "the deleted episode's summary is gone"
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

    // …and the survivors are untouched.
    for survivor in [seeded.b, seeded.c] {
        assert!(
            storage.get_episode(survivor).await.expect("read").is_some(),
            "episode {survivor} survives"
        );
    }
}

#[tokio::test]
async fn removing_one_pattern_link_is_idempotent() {
    let (storage, _dir) = local_store().await;
    fixture::check_pattern_link_removal(&storage)
        .await
        .expect("remove pattern link twice");
}
