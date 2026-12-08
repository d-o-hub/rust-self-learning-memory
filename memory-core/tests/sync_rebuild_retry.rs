//! Rebuild retryability tests (issue #1331, criterion 3).
//!
//! Pins "a failed rebuild can be retried without skipping a page" for both
//! failure kinds the paging loop can hit: a page *query* error (the run returns
//! `Err`) and a per-episode *store* error (the run stops before the failed
//! page). Both must leave a checkpoint that describes what was actually
//! rescanned, so neither a rebuild retry nor an incremental retry can skip the
//! rows the failure stranded.
//!
//! The source double also plays the cache role, like `sync_watermark.rs`, so no
//! real backend is needed for the failure injection.

mod common;

use chrono::{DateTime, Utc};
use common::sync_support::{ScriptedBackend, scripted_episode};
use do_memory_core::Episode;
use do_memory_core::sync::{StorageSynchronizer, SyncDestination, SyncMode};
use std::sync::Arc;
use uuid::Uuid;

// ============================================================================
// Fixtures
// ============================================================================

/// Four episodes on distinct, strictly increasing modification times.
fn four_records(now: DateTime<Utc>) -> Vec<(Episode, DateTime<Utc>)> {
    (0..4)
        .map(|i| {
            (
                scripted_episode(&i.to_string()),
                now + chrono::Duration::milliseconds(i + 1),
            )
        })
        .collect()
}

// ============================================================================
// Issue #1331 criterion 3 - a failed rebuild is retryable
// ============================================================================

#[tokio::test]
async fn should_rebuild_from_the_requested_baseline_despite_a_checkpoint() {
    // Given: a destination whose checkpoint already reached the newest row, and
    // an empty cache that replaces the one that wrote it
    let now = Utc::now();
    let items = four_records(now);
    let ids: Vec<Uuid> = items
        .iter()
        .map(|(episode, _)| episode.episode_id)
        .collect();
    let destination = SyncDestination::new("cache-a").unwrap();
    let source = Arc::new(ScriptedBackend::new(items.clone()));
    source.seed_checkpoint(&destination, items[3].1);
    let baseline = now - chrono::Duration::milliseconds(1);

    let sync = StorageSynchronizer::new(source.clone(), source.clone())
        .with_destination(destination.clone())
        .with_page_size(2);

    // When: the replacement cache is rebuilt explicitly
    let stats = sync.rebuild_cache(baseline).await.unwrap();

    // Then: every row is rescanned from the baseline, none from the checkpoint
    assert_eq!(
        stats.episodes_synced, 4,
        "issue #1331: a rebuild must not resume from the checkpoint it replaces"
    );
    assert_eq!(stats.errors, 0);
    assert_eq!(
        source.query_starts().first().copied(),
        Some(baseline),
        "the rebuild must start at the requested baseline"
    );
    for id in &ids {
        assert!(
            source.contains(*id),
            "episode {id} must be in the rebuilt cache"
        );
    }
    assert_eq!(
        source.persisted_watermark(&destination),
        Some(items[3].1),
        "the completed rebuild ends at the last page"
    );
}

#[tokio::test]
async fn should_retry_a_rebuild_after_a_page_query_failure_without_skipping_a_page() {
    // Given: a rebuild whose second page query fails, on a destination whose
    // checkpoint reached the newest row
    let now = Utc::now();
    let items = four_records(now);
    let ids: Vec<Uuid> = items
        .iter()
        .map(|(episode, _)| episode.episode_id)
        .collect();
    let destination = SyncDestination::new("cache-a").unwrap();
    let source = Arc::new(ScriptedBackend::new(items.clone()));
    source.seed_checkpoint(&destination, items[3].1);
    source.reset_run(1);
    let baseline = now - chrono::Duration::milliseconds(1);

    let sync = StorageSynchronizer::new(source.clone(), source.clone())
        .with_destination(destination.clone())
        .with_page_size(2);

    // When: the rebuild fails mid-way
    let failed = sync.rebuild_cache(baseline).await;

    // Then: the error surfaces, page 1 is cached, and the checkpoint describes
    // the rescan that actually happened - not the stale value it replaced
    assert!(failed.is_err(), "a failed page must surface as an error");
    assert!(source.contains(ids[0]) && source.contains(ids[1]));
    assert!(!source.contains(ids[2]) && !source.contains(ids[3]));
    assert_eq!(
        source.persisted_watermark(&destination),
        Some(items[1].1),
        "issue #1331: the failed rebuild must leave the checkpoint of its last completed page"
    );

    // When: the source heals and the rebuild is retried
    source.reset_run(usize::MAX);
    let retried = sync.rebuild_cache(baseline).await.unwrap();

    // Then: the interrupted page and everything after it are delivered
    assert_eq!(retried.errors, 0);
    assert_eq!(source.query_starts().first().copied(), Some(baseline));
    for id in &ids {
        assert!(
            source.contains(*id),
            "issue #1331: episode {id} must be cached after the retried rebuild"
        );
    }
    assert_eq!(source.persisted_watermark(&destination), Some(items[3].1));
}

#[tokio::test]
async fn should_retry_a_rebuild_after_a_store_failure_without_skipping_a_page() {
    // Given: a rebuild whose first page cannot be fully written
    let now = Utc::now();
    let items = four_records(now);
    let ids: Vec<Uuid> = items
        .iter()
        .map(|(episode, _)| episode.episode_id)
        .collect();
    let destination = SyncDestination::new("cache-a").unwrap();
    let source = Arc::new(ScriptedBackend::new(items.clone()));
    source.seed_checkpoint(&destination, items[3].1);
    source.fail_store_for(ids[1]);
    let baseline = now - chrono::Duration::milliseconds(1);

    let sync = StorageSynchronizer::new(source.clone(), source.clone())
        .with_destination(destination.clone())
        .with_page_size(2);

    // When: the first page is rejected by the cache
    let stats = sync.rebuild_cache(baseline).await.unwrap();

    // Then: the failure is counted and no page is recorded as complete
    assert_eq!(stats.errors, 1, "the rejected store must be counted once");
    assert_eq!(stats.episodes_synced, 1);
    assert_eq!(
        source.persisted_watermark(&destination),
        Some(baseline),
        "issue #1331: an unfinished page must leave the rebuild checkpoint at the baseline"
    );
    assert!(source.contains(ids[0]));
    assert!(!source.contains(ids[1]));

    // When: the cache heals and an *incremental* run retries from the checkpoint
    source.heal_stores();
    source.reset_run(usize::MAX);
    let retried = sync
        .sync_all_recent_episodes_with_mode(baseline, SyncMode::Incremental)
        .await
        .unwrap();

    // Then: the stranded page is re-delivered, so nothing is skipped
    assert_eq!(retried.errors, 0);
    assert_eq!(
        source.query_starts().first().copied(),
        Some(baseline),
        "the failed page's rows must be rescanned, not skipped"
    );
    for id in &ids {
        assert!(
            source.contains(*id),
            "issue #1331: episode {id} must be cached after the retry"
        );
    }
}
