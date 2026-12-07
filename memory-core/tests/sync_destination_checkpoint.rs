//! Destination-scoped checkpoint tests on real backends (issue #1331).
//!
//! Pins the acceptance criteria that need the durable source to be the actual
//! metadata holder: "with two source records at distinct modification times,
//! sync cache A fully, then attach empty cache B to the same source — a
//! bootstrap or explicit full rebuild puts both ids in B", "restart with the
//! same cache and resume incrementally", "a second destination cannot move the
//! first destination's progress forward", and "existing single-key watermark
//! metadata is handled conservatively".
//!
//! Split out of `sync_watermark.rs` so each integration test file stays
//! reviewable.

use chrono::{DateTime, Utc};
use do_memory_core::storage::SyncWatermarkBackend;
use do_memory_core::sync::{StorageSynchronizer, SyncDestination};
use do_memory_core::{Episode, TaskContext, TaskType};
use do_memory_storage_redb::RedbStorage;
use do_memory_storage_turso::TursoStorage;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use uuid::Uuid;

// ============================================================================
// Fixtures
// ============================================================================

/// Create a test Turso storage with local file database
async fn create_test_turso() -> anyhow::Result<(TursoStorage, TempDir)> {
    let dir = TempDir::new()?;
    let db_path = dir.path().join("test_turso.db");

    let db = libsql::Builder::new_local(&db_path)
        .build()
        .await
        .map_err(|e| anyhow::anyhow!("Failed to create test database: {e}"))?;

    let storage = TursoStorage::from_database(db)?;
    storage.initialize_schema().await?;
    Ok((storage, dir))
}

/// Create an empty redb cache
async fn create_test_redb() -> anyhow::Result<(RedbStorage, TempDir)> {
    let dir = TempDir::new()?;
    let storage = RedbStorage::new(&dir.path().join("test.redb"))
        .await
        .map_err(|e| anyhow::anyhow!("Failed to create redb storage: {e}"))?;
    Ok((storage, dir))
}

/// Write `count` records with strictly increasing modification times.
///
/// Returns the ids in write order. Turso stamps `modified_at` at write time, so
/// a short sleep keeps the watermarks distinct instead of collapsing them into
/// one millisecond.
async fn seed_records(turso: &TursoStorage, count: usize) -> anyhow::Result<Vec<Uuid>> {
    let mut ids = Vec::with_capacity(count);
    for i in 0..count {
        if i > 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let mut episode = Episode::new(
            format!("Task {i}"),
            TaskContext::default(),
            TaskType::Testing,
        );
        // An old `start_time` must not matter: the watermark query is keyed on
        // `modified_at`, not on the episode's own timestamps.
        episode.start_time = Utc::now() - chrono::Duration::hours(2);
        ids.push(episode.episode_id);
        turso.store_episode(&episode).await?;
    }
    Ok(ids)
}

/// The `(episode_id, modified_at)` rows the source currently holds, ascending.
async fn source_rows(turso: &TursoStorage) -> anyhow::Result<Vec<(Uuid, DateTime<Utc>)>> {
    Ok(turso
        .query_episodes_modified_since(DateTime::<Utc>::UNIX_EPOCH, None, Some(1000))
        .await?
        .into_iter()
        .map(|(episode, modified_at)| (episode.episode_id, modified_at))
        .collect())
}

/// A baseline watermark that includes every seeded record.
fn baseline() -> DateTime<Utc> {
    Utc::now() - chrono::Duration::hours(3)
}

// ============================================================================
// Issue #1331 - per-destination checkpoints
// ============================================================================

#[tokio::test]
async fn should_bootstrap_empty_replacement_cache_with_every_record() {
    // Given: two records at distinct modification times on one source
    let (turso, _turso_dir) = create_test_turso().await.unwrap();
    let turso = Arc::new(turso);
    let ids = seed_records(&turso, 2).await.unwrap();

    // Given: cache A synced fully under its own destination
    let (redb_a, _redb_a_dir) = create_test_redb().await.unwrap();
    let redb_a = Arc::new(redb_a);
    let synced_a = StorageSynchronizer::new(turso.clone(), redb_a.clone())
        .with_destination(SyncDestination::new("cache-a").unwrap())
        .sync_all_recent_episodes(baseline())
        .await
        .unwrap();
    assert_eq!(synced_a.episodes_synced, 2, "cache A must receive both");

    // When: an empty cache B is attached to the same source, same baseline
    let (redb_b, _redb_b_dir) = create_test_redb().await.unwrap();
    let redb_b = Arc::new(redb_b);
    let synced_b = StorageSynchronizer::new(turso.clone(), redb_b.clone())
        .with_destination(SyncDestination::new("cache-b").unwrap())
        .sync_all_recent_episodes(baseline())
        .await
        .unwrap();

    // Then: B bootstraps from the baseline instead of inheriting A's progress,
    // so the record older than A's watermark is not skipped (issue #1331)
    assert_eq!(
        synced_b.episodes_synced, 2,
        "issue #1331: a new destination must not inherit another cache's progress"
    );
    for id in &ids {
        assert!(
            redb_b.get_episode(*id).await.unwrap().is_some(),
            "issue #1331: episode {id} must be in the replacement cache"
        );
    }
}

#[tokio::test]
async fn should_rebuild_replacement_cache_that_reuses_a_destination() {
    // Given: cache A synced under the pre-#1331 single destination
    let (turso, _turso_dir) = create_test_turso().await.unwrap();
    let turso = Arc::new(turso);
    let ids = seed_records(&turso, 2).await.unwrap();

    let (redb_a, _redb_a_dir) = create_test_redb().await.unwrap();
    let redb_a = Arc::new(redb_a);
    let legacy_destination = SyncDestination::legacy();
    StorageSynchronizer::new(turso.clone(), redb_a.clone())
        .sync_all_recent_episodes(baseline())
        .await
        .unwrap();
    let checkpoint_a = turso
        .load_sync_watermark(&legacy_destination)
        .await
        .unwrap();
    assert!(checkpoint_a.is_some(), "cache A must have a checkpoint");

    // When: an operator replaces the file with an empty cache B but keeps the
    // destination, and asks for an explicit full rebuild
    let (redb_b, _redb_b_dir) = create_test_redb().await.unwrap();
    let redb_b = Arc::new(redb_b);
    let rebuilt = StorageSynchronizer::new(turso.clone(), redb_b.clone())
        .rebuild_cache(baseline())
        .await
        .unwrap();

    // Then: the rebuild rescans from the requested baseline, so both ids land
    // in B despite the destination already having A's progress (issue #1331)
    assert_eq!(
        rebuilt.episodes_synced, 2,
        "issue #1331: an explicit rebuild must ignore the destination's checkpoint"
    );
    assert_eq!(rebuilt.errors, 0);
    for id in &ids {
        assert!(
            redb_b.get_episode(*id).await.unwrap().is_some(),
            "issue #1331: episode {id} must be in the rebuilt cache"
        );
    }

    // Then: the checkpoint now describes B's own rescan
    assert_eq!(
        turso
            .load_sync_watermark(&legacy_destination)
            .await
            .unwrap(),
        checkpoint_a,
        "the rebuild covers the same rows, so it ends at the same watermark"
    );
}

#[tokio::test]
async fn should_keep_destination_checkpoints_independent() {
    // Given: cache A synced under destination "cache-a"
    let (turso, _turso_dir) = create_test_turso().await.unwrap();
    let turso = Arc::new(turso);
    seed_records(&turso, 2).await.unwrap();
    let destination_a = SyncDestination::new("cache-a").unwrap();
    let destination_b = SyncDestination::new("cache-b").unwrap();

    let (redb_a, _redb_a_dir) = create_test_redb().await.unwrap();
    let redb_a = Arc::new(redb_a);
    StorageSynchronizer::new(turso.clone(), redb_a.clone())
        .with_destination(destination_a.clone())
        .sync_all_recent_episodes(baseline())
        .await
        .unwrap();
    let checkpoint_a = turso
        .load_sync_watermark(&destination_a)
        .await
        .unwrap()
        .expect("cache A must have a checkpoint");

    // When: cache B syncs newer records under destination "cache-b"
    tokio::time::sleep(Duration::from_millis(5)).await;
    seed_records(&turso, 1).await.unwrap();
    let (redb_b, _redb_b_dir) = create_test_redb().await.unwrap();
    let redb_b = Arc::new(redb_b);
    StorageSynchronizer::new(turso.clone(), redb_b.clone())
        .with_destination(destination_b.clone())
        .sync_all_recent_episodes(baseline())
        .await
        .unwrap();

    // Then: the second destination did not move the first one's progress forward
    assert_eq!(
        turso.load_sync_watermark(&destination_a).await.unwrap(),
        Some(checkpoint_a),
        "issue #1331: a second destination must not move the first's checkpoint"
    );

    // Then: the second destination has its own, later checkpoint
    let checkpoint_b = turso
        .load_sync_watermark(&destination_b)
        .await
        .unwrap()
        .expect("cache B must have a checkpoint");
    assert!(
        checkpoint_b > checkpoint_a,
        "each destination keeps its own progress: {checkpoint_b} <= {checkpoint_a}"
    );
}

#[tokio::test]
async fn should_resume_incrementally_for_the_same_destination_after_restart() {
    // Given: cache A synced both records, then a third record arrives
    let (turso, _turso_dir) = create_test_turso().await.unwrap();
    let turso = Arc::new(turso);
    let first_ids = seed_records(&turso, 2).await.unwrap();
    let destination = SyncDestination::new("cache-a").unwrap();
    let (redb_a, _redb_a_dir) = create_test_redb().await.unwrap();
    let redb_a = Arc::new(redb_a);

    let first_run = StorageSynchronizer::new(turso.clone(), redb_a.clone())
        .with_destination(destination.clone());
    first_run
        .sync_all_recent_episodes(baseline())
        .await
        .unwrap();
    drop(first_run);

    tokio::time::sleep(Duration::from_millis(5)).await;
    let third_ids = seed_records(&turso, 1).await.unwrap();

    // When: a fresh synchronizer for the same cache runs with a lookback that
    // excludes every write
    let restarted = StorageSynchronizer::new(turso.clone(), redb_a.clone())
        .with_destination(destination)
        .sync_all_recent_episodes(Utc::now() + chrono::Duration::seconds(1))
        .await
        .unwrap();

    // Then: it resumed from the destination's checkpoint, not from the caller's
    // `since` (0 rows) and not from the start of history (3 rows): the boundary
    // row is replayed and the new one is caught up
    assert_eq!(
        restarted.episodes_synced, 2,
        "issue #1331: a known cache must resume from its own checkpoint"
    );
    for id in first_ids.iter().chain(third_ids.iter()) {
        assert!(
            redb_a.get_episode(*id).await.unwrap().is_some(),
            "episode {id} must be cached after the restart"
        );
    }
}

#[tokio::test]
async fn should_not_inherit_the_legacy_single_key_record_by_a_new_destination() {
    // Given: pre-#1331 metadata, i.e. the single key already advanced to the
    // newest row by the cache this one replaces
    let (turso, _turso_dir) = create_test_turso().await.unwrap();
    let turso = Arc::new(turso);
    let ids = seed_records(&turso, 2).await.unwrap();
    let rows = source_rows(&turso).await.unwrap();
    let newest = rows.last().expect("two rows").1;
    turso
        .save_sync_watermark(&SyncDestination::legacy(), newest)
        .await
        .unwrap();

    // When: an empty cache attaches under a scoped destination
    let (redb_b, _redb_b_dir) = create_test_redb().await.unwrap();
    let redb_b = Arc::new(redb_b);
    let synced = StorageSynchronizer::new(turso.clone(), redb_b.clone())
        .with_destination(SyncDestination::new("cache-b").unwrap())
        .sync_all_recent_episodes(baseline())
        .await
        .unwrap();

    // Then: the legacy record is not read as this destination's progress, so
    // the older record is still delivered (issue #1331)
    assert_eq!(
        synced.episodes_synced, 2,
        "issue #1331: a legacy record must not be misread as a new destination's progress"
    );
    for id in &ids {
        assert!(
            redb_b.get_episode(*id).await.unwrap().is_some(),
            "issue #1331: episode {id} must be in the new cache"
        );
    }
}

#[tokio::test]
async fn should_keep_resuming_the_legacy_destination_from_the_single_key_record() {
    // Given: an upgraded binary on a deployment whose single-key record was
    // written by a previous version
    let (turso, _turso_dir) = create_test_turso().await.unwrap();
    let turso = Arc::new(turso);
    let ids = seed_records(&turso, 2).await.unwrap();
    let rows = source_rows(&turso).await.unwrap();
    let newest = rows.last().expect("two rows").1;
    turso
        .save_sync_watermark(&SyncDestination::legacy(), newest)
        .await
        .unwrap();

    // When: the default (legacy) destination runs with a lookback that excludes
    // every write
    let (redb, _redb_dir) = create_test_redb().await.unwrap();
    let redb = Arc::new(redb);
    let synced = StorageSynchronizer::new(turso.clone(), redb.clone())
        .sync_all_recent_episodes(Utc::now() + chrono::Duration::seconds(1))
        .await
        .unwrap();

    // Then: it resumed from the legacy record instead of re-basing the window,
    // so only the boundary row is replayed and nothing is skipped
    assert_eq!(
        synced.episodes_synced, 1,
        "the legacy destination must keep resuming from the single-key record"
    );
    assert!(
        redb.get_episode(ids[1]).await.unwrap().is_some(),
        "the boundary row is replayed"
    );
}
