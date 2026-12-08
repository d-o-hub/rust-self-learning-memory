//! Keyset cursor ordering tests (issue #1089, criterion 4).
//!
//! Pins "the incremental sync cursor is a keyset, not a bare timestamp": paging stays
//! stable across pages and breaks ties deterministically when episodes share a
//! `modified_at`. A timestamp-only bound drops every tied row past the boundary and
//! under-syncs the cache silently. Split from `sync_partial_failure_cursor.rs`
//! (criterion 3) and `sync_watermark.rs` so each file stays reviewable.

mod common;

use chrono::{DateTime, Utc};
use common::sync_support::{ScriptedBackend, scripted_episode};
use do_memory_core::Episode;
use do_memory_core::sync::{StorageSynchronizer, SyncDestination};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// A run that does not finish in well under this bound is not "slow": it means the
/// page bound stopped advancing, and the paging loop (`synchronizer.rs:258-353`) has
/// no iteration cap. Failing here names the cause instead of letting nextest's
/// `slow-timeout` kill the test mid-loop.
const SYNC_DEADLINE: Duration = Duration::from_secs(10);

// ============================================================================
// Helpers
// ============================================================================

/// Keyset order the synchronizer must reproduce across pages.
fn keyset_order(items: &[(Episode, DateTime<Utc>)]) -> Vec<Uuid> {
    let mut sorted = items.to_vec();
    sorted.sort_by_key(|a| (a.1, a.0.episode_id));
    sorted
        .iter()
        .map(|(episode, _)| episode.episode_id)
        .collect()
}

// ============================================================================
// Keyset ordering (issue #1089 criterion 4)
// ============================================================================

/// Ties straddle a page boundary: three episodes share one `modified_at` while
/// the page holds two. A timestamp-only bound would stop after the second tied
/// row and never revisit the third, so all five must arrive exactly once and in
/// keyset order, and the second page must be requested with a `(timestamp, id)`
/// cursor rather than a bare timestamp.
#[tokio::test]
async fn should_sync_every_tied_episode_once_across_pages() {
    // Given: a three-way tie at `t0`, then two later rows; page 2, batch 3
    let t0 = Utc::now();
    let items: Vec<(Episode, DateTime<Utc>)> = vec![
        (scripted_episode("a"), t0),
        (scripted_episode("b"), t0),
        (scripted_episode("c"), t0),
        (
            scripted_episode("d"),
            t0 + chrono::Duration::milliseconds(1),
        ),
        (
            scripted_episode("e"),
            t0 + chrono::Duration::milliseconds(2),
        ),
    ];
    let expected = keyset_order(&items);

    let source = Arc::new(ScriptedBackend::new(items.clone()));
    let cache = Arc::new(ScriptedBackend::new(Vec::new()));
    let sync = StorageSynchronizer::new(source.clone(), cache.clone())
        .with_page_size(2)
        .with_batch_size(3);

    // When: one sync run walks the whole keyset
    let stats = tokio::time::timeout(
        SYNC_DEADLINE,
        sync.sync_all_recent_episodes(t0 - chrono::Duration::milliseconds(1)),
    )
    .await
    .expect("sync did not terminate: the page cursor stopped advancing")
    .unwrap();

    // Then: every episode is delivered, none twice, none reordered
    assert_eq!(
        stats.episodes_synced, 5,
        "issue #1089 criterion 4: a tie group split across pages must still sync all rows"
    );
    let deliveries = cache.deliveries();
    assert_eq!(
        deliveries, expected,
        "issue #1089 criterion 4: delivery order must equal the (modified_at, episode_id) \
         keyset order — which also rules out re-delivering a row within one run"
    );

    // Then: the page bound is the full keyset pair, not just the timestamp
    let cursors = source.page_cursors();
    let second_page = cursors
        .get(1)
        .expect("a second page query must be issued for five rows at page size two");
    let tail_at = items
        .iter()
        .find(|(episode, _)| episode.episode_id == expected[1])
        .map(|(_, at)| *at)
        .expect("the page bound must reference a scripted episode");
    assert_eq!(
        *second_page,
        Some((tail_at, expected[1])),
        "issue #1089 criterion 4: page 2 must resume from the last (modified_at, episode_id) of page 1"
    );
}

/// A resumed run starts from the durably persisted watermark, which has
/// timestamp granularity only. When that watermark lands inside a tie group the
/// next run must re-read the tied rows (at-least-once) rather than skip them
/// (lost updates), so coverage has to stay complete across runs.
#[tokio::test]
async fn should_not_lose_tied_episodes_when_resuming_from_the_watermark() {
    // Given: four episodes all sharing one `modified_at`, page size 2
    let t0 = Utc::now();
    let items: Vec<(Episode, DateTime<Utc>)> = vec![
        (scripted_episode("a"), t0),
        (scripted_episode("b"), t0),
        (scripted_episode("c"), t0),
        (scripted_episode("d"), t0),
    ];
    let ids: Vec<Uuid> = items
        .iter()
        .map(|(episode, _)| episode.episode_id)
        .collect();

    let source = Arc::new(ScriptedBackend::new(items));
    let cache = Arc::new(ScriptedBackend::new(Vec::new()));

    // When: the first run drains the tie group across two pages
    let first = tokio::time::timeout(
        SYNC_DEADLINE,
        StorageSynchronizer::new(source.clone(), cache.clone())
            .with_page_size(2)
            .with_batch_size(2)
            .sync_all_recent_episodes(t0 - chrono::Duration::milliseconds(1)),
    )
    .await
    .expect("sync did not terminate: the page cursor stopped advancing")
    .unwrap();

    // Then: all four arrive in one run, and the watermark stops at the shared
    // timestamp — the reason a resuming run cannot trust a `>` comparison
    assert_eq!(
        first.episodes_synced, 4,
        "issue #1089 criterion 4: a tie group spanning page boundaries must not lose rows"
    );
    assert_eq!(
        source.persisted_watermark(&SyncDestination::legacy()),
        Some(t0),
        "the durable watermark keeps timestamp granularity, so ties are not separable across runs"
    );

    // When: a fresh synchronizer resumes from that watermark (new process)
    source.reset_queries();
    let second = tokio::time::timeout(
        SYNC_DEADLINE,
        StorageSynchronizer::new(source.clone(), cache.clone())
            .with_page_size(2)
            .with_batch_size(2)
            .sync_all_recent_episodes(t0 - chrono::Duration::milliseconds(1)),
    )
    .await
    .expect("resumed sync did not terminate: the page cursor stopped advancing")
    .unwrap();

    // Then: the resumed run re-reads the tie group instead of skipping it, and
    // no episode is ever missing from the cache
    assert!(
        source.page_cursors().first().copied().flatten().is_none(),
        "a resuming run must start with an open keyset bound, filtered only by the watermark"
    );
    assert!(
        second.episodes_synced > 0,
        "issue #1089 criterion 4: rows sharing the watermark timestamp must be re-read, not lost"
    );
    for id in &ids {
        assert!(cache.contains(*id), "episode {id} never reached the cache");
    }
}

/// The synchronizer must not trust the order it is handed. Selecting rows by keyset
/// and delivering them in that order are two different promises, and the real Turso
/// row mapping only guarantees the first: it filters/orders on `r.modified_at_ms`
/// yet returns `from_timestamp_millis(ms).unwrap_or(episode.start_time)`
/// (`memory-storage-turso/src/storage/episodes/query.rs:221-222`). This case makes
/// the synchronizer's own normalisation (`sync/synchronizer.rs:285`) load-bearing —
/// delete that sort and the page tail used as the next cursor is no longer the
/// keyset tail, so rows arrive twice and the order below breaks.
#[tokio::test]
async fn should_renormalize_a_page_delivered_out_of_keyset_order() {
    // Given: the same tie group as the in-order run, from a scrambled source
    let t0 = Utc::now();
    let items: Vec<(Episode, DateTime<Utc>)> = vec![
        (scripted_episode("a"), t0),
        (scripted_episode("b"), t0),
        (scripted_episode("c"), t0),
        (
            scripted_episode("d"),
            t0 + chrono::Duration::milliseconds(1),
        ),
        (
            scripted_episode("e"),
            t0 + chrono::Duration::milliseconds(2),
        ),
    ];
    let expected = keyset_order(&items);

    let source = Arc::new(ScriptedBackend::scrambled(items));
    let cache = Arc::new(ScriptedBackend::new(Vec::new()));

    // When: the synchronizer has to normalise what it received
    let stats = tokio::time::timeout(
        SYNC_DEADLINE,
        StorageSynchronizer::new(source.clone(), cache.clone())
            .with_page_size(2)
            .with_batch_size(3)
            .sync_all_recent_episodes(t0 - chrono::Duration::milliseconds(1)),
    )
    .await
    .expect("scrambled-page sync did not terminate: the cursor stopped advancing")
    .unwrap();

    // Then: the same five rows, once each, in keyset order — the order the source
    // happened to deliver in must not reach the cache or the next page bound
    assert_eq!(
        stats.episodes_synced, 5,
        "issue #1089 criterion 4: page delivery order must not change which rows sync"
    );
    assert_eq!(
        cache.deliveries(),
        expected,
        "issue #1089 criterion 4: a scrambled page must still be written in keyset order"
    );
}
