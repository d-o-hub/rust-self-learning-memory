//! Confirmed-deletion replay tests for the CLI sync engine (issue #1444).

use std::sync::Arc;

use chrono::{Duration, Utc};
use do_memory_core::StorageBackend;
use do_memory_core::sync::{EpisodeSyncChange, SyncDestination};

use super::super::sync_fakes::{FakeBackend, arc, episode_at, quiet, run};
use super::super::sync_result::{SyncMode, SyncStatus};
use super::{SyncOptions, SyncReport};

#[tokio::test]
async fn incremental_and_full_sync_delete_only_the_confirmed_source_row() {
    let now = Utc::now();
    let episode = episode_at(1, now - Duration::hours(2));
    let episode_id = episode.episode_id;
    let source = Arc::new(FakeBackend::new());
    source.seed(vec![(episode, now - Duration::hours(2))]);
    let cache_a = Arc::new(FakeBackend::new());
    let cache_b = Arc::new(FakeBackend::new());
    let destination_a = SyncDestination::new("cache-a").unwrap();
    let destination_b = SyncDestination::new("cache-b").unwrap();

    run(
        &source,
        &cache_a,
        SyncOptions::new(false, false).with_destination(destination_a.clone()),
    )
    .await;
    run(
        &source,
        &cache_b,
        SyncOptions::new(false, false).with_destination(destination_b.clone()),
    )
    .await;
    let local_a = episode_at(2, now);
    let local_b = episode_at(3, now);
    let surviving_incremental_id = local_a.episode_id;
    let surviving_full_id = local_b.episode_id;
    cache_a.seed(vec![(local_a, now)]);
    cache_b.seed(vec![(local_b, now)]);
    source.seed_deletion(episode_id, now);

    let incremental = run(
        &source,
        &cache_a,
        SyncOptions::new(false, false).with_destination(destination_a),
    )
    .await;
    let full = run(
        &source,
        &cache_b,
        SyncOptions::new(true, false).with_destination(destination_b),
    )
    .await;

    assert_eq!(incremental.status, SyncStatus::Completed);
    assert_eq!(full.status, SyncStatus::Completed);
    assert_eq!(incremental.episodes_deleted, 1);
    assert_eq!(full.episodes_deleted, 1);
    assert!(!cache_a.holds(episode_id));
    assert!(!cache_b.holds(episode_id));
    assert!(
        cache_a.holds(surviving_incremental_id),
        "local-only row A must survive"
    );
    assert!(
        cache_b.holds(surviving_full_id),
        "local-only row B must survive"
    );
}

#[tokio::test]
async fn failed_deletion_is_retried_and_the_same_id_can_be_recreated() {
    let now = Utc::now();
    let episode = episode_at(1, now);
    let episode_id = episode.episode_id;
    let source = Arc::new(FakeBackend::new());
    source.seed(vec![(episode, now)]);
    let destination = Arc::new(FakeBackend::new());
    run(&source, &destination, SyncOptions::new(false, false)).await;
    let checkpoint = source.watermark();
    source.seed_deletion(episode_id, now + Duration::seconds(1));
    destination.fail_writes_for(episode_id);

    let failed = run(&source, &destination, SyncOptions::new(false, false)).await;

    assert_eq!(failed.status, SyncStatus::Incomplete);
    assert!(destination.holds(episode_id));
    assert_eq!(source.watermark(), checkpoint);

    destination.heal();
    let retried = run(&source, &destination, SyncOptions::new(false, false)).await;
    assert_eq!(retried.status, SyncStatus::Completed);
    assert_eq!(retried.episodes_deleted, 1);
    assert!(!destination.holds(episode_id));

    let mut recreated = episode_at(4, now + Duration::seconds(2));
    recreated.episode_id = episode_id;
    recreated.task_description = "recreated episode".to_string();
    source.seed(vec![(recreated, now + Duration::seconds(2))]);
    let recreated_result = run(&source, &destination, SyncOptions::new(false, false)).await;

    assert_eq!(recreated_result.status, SyncStatus::Completed);
    let cached = destination.get_episode(episode_id).await.unwrap().unwrap();
    assert_eq!(cached.task_description, "recreated episode");
}

#[tokio::test]
async fn dry_run_previews_deletion_without_writing_or_advancing_the_checkpoint() {
    let now = Utc::now();
    let episode = episode_at(1, now);
    let episode_id = episode.episode_id;
    let source = Arc::new(FakeBackend::new());
    source.seed(vec![(episode, now)]);
    let destination = Arc::new(FakeBackend::new());
    run(&source, &destination, SyncOptions::new(false, false)).await;
    let checkpoint = source.watermark();
    let writes_before = destination.writes();
    source.seed_deletion(episode_id, now + Duration::seconds(1));

    let result = run(&source, &destination, SyncOptions::new(false, true)).await;

    assert_eq!(result.status, SyncStatus::DryRun);
    assert_eq!(result.episodes_deleted, 1);
    assert!(result.message.unwrap().contains("Previewed 1 deletion"));
    assert!(destination.holds(episode_id));
    assert_eq!(destination.deleted(), Vec::<uuid::Uuid>::new());
    assert_eq!(destination.writes(), writes_before);
    assert_eq!(source.watermark(), checkpoint);
}

#[tokio::test]
async fn replay_preserves_delete_and_recreate_order_within_one_page() {
    let now = Utc::now();
    let episode = episode_at(1, now);
    let episode_id = episode.episode_id;
    let source = Arc::new(FakeBackend::new());
    let destination = Arc::new(FakeBackend::new());
    let mut report = SyncReport::new(SyncMode::Incremental, true);
    let delete_then_recreate = vec![
        EpisodeSyncChange::Delete {
            episode_id,
            deleted_at: now,
        },
        EpisodeSyncChange::Upsert {
            episode: Box::new(episode.clone()),
            modified_at: now + Duration::seconds(1),
        },
    ];

    assert!(
        super::write::replay_page(
            &arc(&source),
            &arc(&destination),
            &delete_then_recreate,
            &mut report,
            &quiet,
        )
        .await
    );
    assert!(destination.holds(episode_id));

    let recreate_then_delete = vec![
        EpisodeSyncChange::Upsert {
            episode: Box::new(episode),
            modified_at: now + Duration::seconds(2),
        },
        EpisodeSyncChange::Delete {
            episode_id,
            deleted_at: now + Duration::seconds(3),
        },
    ];
    assert!(
        super::write::replay_page(
            &arc(&source),
            &arc(&destination),
            &recreate_then_delete,
            &mut report,
            &quiet,
        )
        .await
    );
    assert!(!destination.holds(episode_id));
    assert_eq!(report.episodes_synced, 2);
    assert_eq!(report.episodes_deleted, 2);
}
