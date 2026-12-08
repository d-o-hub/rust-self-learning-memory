//! Partial-failure cursor retryability tests (issue #1089, criterion 3).
//!
//! Pins the acceptance criterion "partial failure leaves a retryable cursor and
//! accurate stats": when one batch chunk of a page fails to write, the whole
//! page is retried by the next run because neither the in-memory watermark on
//! [`SyncState`](do_memory_core::sync::SyncState) nor the durable watermark on
//! the source is allowed to advance past it. Split out of `sync_watermark.rs`
//! so each integration test file stays reviewable.

mod common;

use chrono::{DateTime, Utc};
use common::sync_support::{ScriptedBackend, scripted_episode};
use do_memory_core::Episode;
use do_memory_core::sync::{StorageSynchronizer, SyncDestination};
use std::sync::Arc;
use uuid::Uuid;

// ============================================================================
// Partial-failure cursor retryability (issue #1089 criterion 3)
// ============================================================================

#[tokio::test]
async fn should_leave_retryable_cursor_when_a_batch_chunk_fails() {
    // Given: six episodes on distinct increasing watermarks, a page holding four
    // of them and a batch chunk of two, so page 1 splits into `[0,1]`/`[2,3]`
    let now = Utc::now();
    let items: Vec<(Episode, DateTime<Utc>)> = (0..6)
        .map(|i| {
            (
                scripted_episode(&i.to_string()),
                now + chrono::Duration::milliseconds(i + 1),
            )
        })
        .collect();
    let ids: Vec<Uuid> = items
        .iter()
        .map(|(episode, _)| episode.episode_id)
        .collect();

    let source = Arc::new(ScriptedBackend::new(items.clone()));
    let cache = Arc::new(ScriptedBackend::new(Vec::new()));
    // The second chunk of page 1 carries the poisoned id
    cache.fail_batch_for(ids[3]);

    let sync = StorageSynchronizer::new(source.clone(), cache.clone())
        .with_page_size(4)
        .with_batch_size(2);
    let since = now - chrono::Duration::milliseconds(1);

    // When: the first sync hits a batch chunk that fails as a whole
    let stats = sync.sync_all_recent_episodes(since).await.unwrap();

    // Then: stats stay accurate - the good chunk and the recovered item land,
    // the poisoned item is the single error
    assert_eq!(
        stats.errors, 1,
        "issue #1089 criterion 3: the one rejected episode must be counted exactly once"
    );
    assert_eq!(
        stats.episodes_synced, 3,
        "issue #1089 criterion 3: two batched writes plus one fallback write are the only progress"
    );

    // Then: both chunks were attempted as batches and exactly the failing one
    // fell back to per-item writes
    assert_eq!(
        cache.batch_calls(),
        2,
        "each chunk of page 1 must be attempted as a batch write"
    );
    assert_eq!(
        cache.store_calls(),
        2,
        "only the rejected chunk triggers one per-item fallback pass"
    );

    // Then: the failing chunk wrote nothing durably, while the good episodes did
    assert!(
        !cache.contains(ids[3]),
        "issue #1089 criterion 3: the rejected episode must stay out of the cache"
    );
    assert!(cache.contains(ids[0]) && cache.contains(ids[1]) && cache.contains(ids[2]));

    // Then - the load-bearing pair: neither the in-memory cursor nor the durable
    // cursor moved past the page that failed to be written
    assert_eq!(
        sync.get_sync_state().await.modified_watermark,
        None,
        "issue #1089 criterion 3: a page with a failed chunk must not advance the sync cursor"
    );
    assert_eq!(
        source.persisted_watermark(&SyncDestination::legacy()),
        None,
        "issue #1089 criterion 3: the persisted watermark must not advance past the failed page"
    );
    assert_eq!(source.save_calls(), 0);

    // When: the cache heals and the same sync is retried
    cache.heal();
    cache.reset_counters();
    let retry = sync.sync_all_recent_episodes(since).await.unwrap();

    // Then: the retry leaves no errors and re-delivers everything the failed run
    // skipped, resuming from the cursor it never advanced
    assert_eq!(
        retry.errors, 0,
        "issue #1089 criterion 3: the retry of the un-advanced cursor must be clean"
    );
    assert_eq!(retry.episodes_synced, 6);
    assert_eq!(
        cache.batch_calls(),
        3,
        "page 1 (2 chunks) and page 2 (1 chunk)"
    );
    assert_eq!(cache.store_calls(), 0, "no fallback needed once healed");
    for id in &ids {
        assert!(
            cache.contains(*id),
            "episode {id} must be cached after the retry"
        );
    }

    // Then: both cursors now agree and point at the last episode's watermark
    let final_watermark = items[5].1;
    assert_eq!(
        sync.get_sync_state().await.modified_watermark,
        Some(final_watermark),
        "issue #1089 criterion 3: the recovered cursor advances to the final page"
    );
    assert_eq!(
        source.persisted_watermark(&SyncDestination::legacy()),
        Some(final_watermark),
        "issue #1089 criterion 3: the durable watermark must match the in-memory cursor"
    );
}
