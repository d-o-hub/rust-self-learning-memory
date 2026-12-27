//! Deletion propagation regression tests for Turso-to-redb synchronization.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use common::sync_support::{baseline, create_test_redb, create_test_turso, scripted_episode};
use do_memory_core::semantic::EpisodeSummary;
use do_memory_core::sync::{EpisodeSyncChange, StorageSynchronizer, SyncDestination};
use do_memory_core::{
    Episode, Error, Heuristic, Pattern, Result, StorageBackend, StorageBackendCapabilities,
};
use do_memory_storage_redb::RedbStorage;
use uuid::Uuid;

#[tokio::test]
async fn incremental_and_full_sync_delete_only_the_confirmed_source_row() {
    let (turso, _turso_dir) = create_test_turso().await.unwrap();
    let turso = Arc::new(turso);
    let (cache_a, _cache_a_dir) = create_test_redb().await.unwrap();
    let (cache_b, _cache_b_dir) = create_test_redb().await.unwrap();
    let cache_a = Arc::new(cache_a);
    let cache_b = Arc::new(cache_b);
    let destination_a = SyncDestination::new("cache-a").unwrap();
    let destination_b = SyncDestination::new("cache-b").unwrap();
    let sync_a =
        StorageSynchronizer::new(turso.clone(), cache_a.clone()).with_destination(destination_a);
    let sync_b =
        StorageSynchronizer::new(turso.clone(), cache_b.clone()).with_destination(destination_b);
    let episode = scripted_episode("deleted");
    let episode_id = episode.episode_id;
    turso.store_episode(&episode).await.unwrap();
    sync_a.sync_all_recent_episodes(baseline()).await.unwrap();
    sync_b.sync_all_recent_episodes(baseline()).await.unwrap();
    let local_a = scripted_episode("local-a");
    let local_b = scripted_episode("local-b");
    let surviving_incremental_id = local_a.episode_id;
    let surviving_full_id = local_b.episode_id;
    cache_a.store_episode(&local_a).await.unwrap();
    cache_b.store_episode(&local_b).await.unwrap();

    turso.delete_episode(episode_id).await.unwrap();
    let incremental = sync_a.sync_all_recent_episodes(baseline()).await.unwrap();
    let full = sync_b.rebuild_cache(baseline()).await.unwrap();

    assert_eq!(incremental.episodes_deleted, 1);
    assert_eq!(full.episodes_deleted, 1);
    assert!(cache_a.get_episode(episode_id).await.unwrap().is_none());
    assert!(cache_b.get_episode(episode_id).await.unwrap().is_none());
    assert!(
        cache_a
            .get_episode(surviving_incremental_id)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        cache_b
            .get_episode(surviving_full_id)
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn failed_deletion_is_retried_and_the_same_id_can_be_recreated() {
    let (turso, _turso_dir) = create_test_turso().await.unwrap();
    let (redb, _redb_dir) = create_test_redb().await.unwrap();
    let cache = Arc::new(FailingDeleteCache::new(redb));
    let sync = StorageSynchronizer::new(Arc::new(turso), cache.clone());
    let episode = scripted_episode("deleted");
    let episode_id = episode.episode_id;
    sync.turso.store_episode(&episode).await.unwrap();
    sync.sync_all_recent_episodes(baseline()).await.unwrap();
    let checkpoint = sync.get_sync_state().await.modified_watermark;
    sync.turso.delete_episode(episode_id).await.unwrap();
    cache.fail_deletes.store(true, Ordering::SeqCst);

    let failed = sync.sync_all_recent_episodes(baseline()).await.unwrap();

    assert_eq!(failed.errors, 1);
    assert_eq!(failed.episodes_deleted, 0);
    assert!(cache.get_episode(episode_id).await.unwrap().is_some());
    assert_eq!(sync.get_sync_state().await.modified_watermark, checkpoint);

    cache.fail_deletes.store(false, Ordering::SeqCst);
    let retried = sync.sync_all_recent_episodes(baseline()).await.unwrap();
    assert_eq!(retried.errors, 0);
    assert_eq!(retried.episodes_deleted, 1);
    assert!(cache.get_episode(episode_id).await.unwrap().is_none());

    let mut recreated = scripted_episode("recreated");
    recreated.episode_id = episode_id;
    sync.turso.store_episode(&recreated).await.unwrap();
    let recreated_stats = sync.sync_all_recent_episodes(baseline()).await.unwrap();

    assert_eq!(recreated_stats.errors, 0);
    assert_eq!(
        cache
            .get_episode(episode_id)
            .await
            .unwrap()
            .map(|episode| episode.task_description),
        Some("Task recreated".to_string())
    );
}

#[tokio::test]
async fn delete_and_recreate_before_replay_preserves_the_ordered_delete() {
    let (turso, _turso_dir) = create_test_turso().await.unwrap();
    let (redb, _redb_dir) = create_test_redb().await.unwrap();
    let sync = StorageSynchronizer::new(Arc::new(turso), Arc::new(redb)).with_page_size(1);
    let episode = scripted_episode("before-delete");
    let episode_id = episode.episode_id;
    sync.turso.store_episode(&episode).await.unwrap();
    let mut summary = EpisodeSummary::new(episode_id);
    summary.summary_text = "stale summary".to_string();
    sync.turso.store_episode_summary(&summary).await.unwrap();
    sync.sync_all_recent_episodes(baseline()).await.unwrap();
    assert!(
        sync.redb
            .get_episode_summary(episode_id)
            .await
            .unwrap()
            .is_some()
    );

    sync.turso.delete_episode(episode_id).await.unwrap();
    let mut recreated = scripted_episode("after-recreate");
    recreated.episode_id = episode_id;
    sync.turso.store_episode(&recreated).await.unwrap();

    let changes = sync
        .turso
        .query_episode_changes_since(baseline(), None, None)
        .await
        .unwrap();
    assert!(
        changes.iter().any(|change| matches!(
            change,
            EpisodeSyncChange::Delete { episode_id: id, .. } if *id == episode_id
        )),
        "recreation must not erase the pending deletion record"
    );

    sync.sync_all_recent_episodes(baseline()).await.unwrap();

    assert_eq!(
        sync.redb
            .get_episode(episode_id)
            .await
            .unwrap()
            .map(|episode| episode.task_description),
        Some("Task after-recreate".to_string())
    );
    assert!(
        sync.redb
            .get_episode_summary(episode_id)
            .await
            .unwrap()
            .is_none(),
        "ordered delete replay must remove dependents of the previous incarnation"
    );

    let rebuilt = sync.rebuild_cache(baseline()).await.unwrap();
    assert_eq!(rebuilt.episodes_deleted, 1);
    assert_eq!(rebuilt.episodes_synced, 1);
    assert_eq!(
        sync.redb
            .get_episode(episode_id)
            .await
            .unwrap()
            .map(|episode| episode.task_description),
        Some("Task after-recreate".to_string())
    );
    assert!(
        sync.redb
            .get_episode_summary(episode_id)
            .await
            .unwrap()
            .is_none()
    );
}

struct FailingDeleteCache {
    inner: RedbStorage,
    fail_deletes: AtomicBool,
}

impl FailingDeleteCache {
    fn new(inner: RedbStorage) -> Self {
        Self {
            inner,
            fail_deletes: AtomicBool::new(false),
        }
    }
}

impl StorageBackendCapabilities for FailingDeleteCache {}

#[async_trait]
impl StorageBackend for FailingDeleteCache {
    async fn store_episode(&self, episode: &Episode) -> Result<()> {
        self.inner.store_episode(episode).await
    }

    async fn store_episodes_batch(&self, episodes: &[Episode]) -> Result<()> {
        self.inner.store_episodes_batch(episodes).await
    }

    async fn get_episode(&self, id: Uuid) -> Result<Option<Episode>> {
        self.inner.get_episode(id).await
    }

    async fn delete_episode(&self, id: Uuid) -> Result<()> {
        if self.fail_deletes.load(Ordering::SeqCst) {
            return Err(Error::Storage(format!("injected delete failure for {id}")));
        }
        self.inner.delete_episode(id).await
    }

    async fn store_pattern(&self, _pattern: &Pattern) -> Result<()> {
        unsupported()
    }

    async fn get_pattern(&self, _id: Uuid) -> Result<Option<Pattern>> {
        unsupported()
    }

    async fn store_heuristic(&self, _heuristic: &Heuristic) -> Result<()> {
        unsupported()
    }

    async fn get_heuristic(&self, _id: Uuid) -> Result<Option<Heuristic>> {
        unsupported()
    }

    async fn query_episodes_since(
        &self,
        _since: DateTime<Utc>,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        unsupported()
    }

    async fn query_episodes_by_metadata(
        &self,
        _key: &str,
        _value: &str,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        unsupported()
    }

    async fn store_embedding(&self, _id: &str, _embedding: Vec<f32>) -> Result<()> {
        unsupported()
    }

    async fn get_embedding(&self, _id: &str) -> Result<Option<Vec<f32>>> {
        unsupported()
    }

    async fn delete_embedding(&self, _id: &str) -> Result<bool> {
        unsupported()
    }

    async fn store_embeddings_batch(&self, _embeddings: Vec<(String, Vec<f32>)>) -> Result<()> {
        unsupported()
    }

    async fn get_embeddings_batch(&self, _ids: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        unsupported()
    }
}

fn unsupported<T>() -> Result<T> {
    Err(Error::capability_unavailable(
        "unused in deletion sync tests",
    ))
}
