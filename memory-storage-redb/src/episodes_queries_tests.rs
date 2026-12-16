//! Episode query tests, including the single-pass scan (issue #1386).
//!
//! A sibling file rather than a `mod tests` inside `episodes_queries.rs`: the
//! source file has a 500-line ceiling and its tests outgrew the budget.

use super::*;
use do_memory_core::{Episode, MAX_QUERY_LIMIT, TaskContext, TaskType};
use std::collections::HashSet;
use tempfile::tempdir;

async fn create_test_storage() -> Result<RedbStorage> {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("test.redb");
    RedbStorage::new(&db_path).await
}

/// The keyset loop a whole-store export ran before the single-pass scan
/// existed: `MAX_QUERY_LIMIT` rows per call, one call per page. The page
/// ceiling returns what it collected, so a loop that stops advancing shows
/// up as a short result rather than as a hang.
async fn paged_export(
    storage: &RedbStorage,
    since: DateTime<Utc>,
) -> Vec<(Episode, DateTime<Utc>)> {
    let mut collected = Vec::new();
    let mut cursor = None;
    for _ in 0..64 {
        let page = storage
            .query_episodes_modified_since(since, cursor, Some(MAX_QUERY_LIMIT))
            .await
            .expect("paged query");
        let Some((last_episode, last_modified_at)) = page.last() else {
            return collected;
        };
        cursor = Some((*last_modified_at, last_episode.episode_id));
        collected.extend(page);
    }
    collected
}

/// Store `rows` episodes, then report how many decodes each export path
/// spends to read them all back.
async fn measure_decodes(rows: usize) -> (usize, usize) {
    let storage = create_test_storage().await.unwrap();
    let episodes: Vec<Episode> = (0..rows)
        .map(|i| {
            Episode::new(
                format!("measured task {i}"),
                TaskContext::default(),
                TaskType::Testing,
            )
        })
        .collect();
    storage.store_episodes_batch(&episodes).await.unwrap();
    let since = chrono::Utc::now() - chrono::Duration::days(1);

    // The counter is process-global, so every test that decodes episodes
    // takes this guard: nothing else lands in the measurement window.
    let _measuring = crate::decode_counter_guard().await;

    crate::reset_decode_count();
    let scan_started = std::time::Instant::now();
    let scanned = storage.scan_all_episodes().await.unwrap();
    let scan_elapsed = scan_started.elapsed();
    let scan_decodes = crate::decoded_episodes();

    crate::reset_decode_count();
    let paged_started = std::time::Instant::now();
    let paged = paged_export(&storage, since).await;
    let paged_elapsed = paged_started.elapsed();
    let paged_decodes = crate::decoded_episodes();

    assert_eq!(scanned.len(), rows, "the scan must return every row");
    assert_eq!(paged.len(), rows, "the paged export must return every row");
    assert_eq!(
        scan_decodes, rows,
        "one pass must decode each row exactly once"
    );
    assert!(
        paged_decodes > rows,
        "paging re-decodes the table per page: {paged_decodes} decodes for {rows} rows"
    );

    // The numbers the issue asks to record; nextest prints them with
    // `--no-capture`.
    println!(
        "issue #1386: {rows} rows -> scan {scan_decodes} decodes in {scan_elapsed:?}, \
         paged {paged_decodes} decodes in {paged_elapsed:?}"
    );

    (scan_decodes, paged_decodes)
}

/// Rewrite the revision stamps of `tied` to one shared millisecond and store
/// `legacy` without any revision entry.
async fn write_tied_and_legacy_rows(
    storage: &RedbStorage,
    tied: &[Episode],
    legacy: &[Episode],
    tied_at_ms: i64,
) {
    let legacy_rows: Vec<(String, Vec<u8>)> = legacy
        .iter()
        .map(|episode| {
            (
                episode.episode_id.to_string(),
                postcard::to_allocvec(episode).expect("encode a legacy episode"),
            )
        })
        .collect();
    let tied_ids: Vec<String> = tied.iter().map(|e| e.episode_id.to_string()).collect();

    let db = Arc::clone(&storage.db);
    tokio::task::spawn_blocking(move || {
        let write_txn = db.begin_write().expect("write transaction");
        {
            let mut episodes = write_txn.open_table(EPISODES_TABLE).expect("episodes");
            for (key, bytes) in &legacy_rows {
                episodes
                    .insert(key.as_str(), bytes.as_slice())
                    .expect("insert a legacy row");
            }
        }
        {
            let mut revisions = write_txn
                .open_table(EPISODE_REVISIONS_TABLE)
                .expect("revisions");
            for key in &tied_ids {
                revisions
                    .insert(key.as_str(), tied_at_ms)
                    .expect("tie the revision stamps");
            }
        }
        write_txn.commit().expect("commit the raw rows");
    })
    .await
    .expect("raw write task");
}

#[tokio::test]
async fn test_modified_since_sees_old_start_time() {
    let _guard = crate::decode_counter_guard().await;
    let storage = create_test_storage().await.unwrap();

    // Given: an episode whose start_time predates the watermark window
    let mut episode = Episode::new(
        "old task".to_string(),
        TaskContext::default(),
        TaskType::CodeGeneration,
    );
    episode.start_time = chrono::Utc::now() - chrono::Duration::hours(2);
    storage.store_episode(&episode).await.unwrap();

    let since = chrono::Utc::now() - chrono::Duration::hours(1);

    // Then: the start_time query misses it, the modification query finds it
    let by_start = storage.query_episodes_since(since, None).await.unwrap();
    assert_eq!(by_start.len(), 0);

    let by_modified = storage
        .query_episodes_modified_since(since, None, None)
        .await
        .unwrap();
    assert_eq!(by_modified.len(), 1);
    assert_eq!(by_modified[0].0.episode_id, episode.episode_id);
    assert!(by_modified[0].1 >= since);
}

#[tokio::test]
async fn test_query_episodes_modified_since_pages_without_duplicates() {
    let _guard = crate::decode_counter_guard().await;
    let storage = create_test_storage().await.unwrap();

    let mut ids = Vec::new();
    for i in 0..5 {
        let episode = Episode::new(
            format!("task-{i}"),
            TaskContext::default(),
            TaskType::CodeGeneration,
        );
        ids.push(episode.episode_id);
        storage.store_episode(&episode).await.unwrap();
    }

    let since = chrono::Utc::now() - chrono::Duration::hours(1);
    let mut seen = Vec::new();
    let mut cursor = None;
    for _ in 0..10 {
        let page = storage
            .query_episodes_modified_since(since, cursor, Some(2))
            .await
            .unwrap();
        if page.is_empty() {
            break;
        }
        let (last_episode, last_modified_at) = page.last().unwrap();
        cursor = Some((*last_modified_at, last_episode.episode_id));
        seen.extend(page.into_iter().map(|(episode, _)| episode.episode_id));
    }

    assert_eq!(seen.len(), 5, "no duplicates or omissions across pages");
    let unique: std::collections::HashSet<_> = seen.iter().copied().collect();
    assert_eq!(unique.len(), 5);
    for id in ids {
        assert!(
            unique.contains(&id),
            "episode {id} must appear exactly once"
        );
    }
}

#[tokio::test]
async fn test_query_episodes_by_metadata_sorting() {
    let storage = create_test_storage().await.unwrap();
    let now = chrono::Utc::now();
    for i in 0..5 {
        let mut episode = Episode::new(
            format!("task-{}", i),
            TaskContext::default(),
            TaskType::CodeGeneration,
        );
        episode.start_time = now + chrono::Duration::minutes(i as i64);
        episode
            .metadata
            .insert("category".to_string(), "test".to_string());
        storage.store_episode(&episode).await.unwrap();
    }
    let results = storage
        .query_episodes_by_metadata("category", "test", None)
        .await
        .unwrap();
    assert_eq!(results.len(), 5);
    for i in 0..4 {
        assert!(results[i].start_time >= results[i + 1].start_time);
    }
}

/// Issue #1386 acceptance (1): instrumented decode counts for a 1,005-row
/// store, one row past one page. The scan decodes 1,005 rows, the paged
/// export decodes 3,015 because it re-reads the whole table per page.
#[tokio::test]
async fn test_scan_decodes_each_row_once_for_1005_rows() {
    let (scan_decodes, paged_decodes) = measure_decodes(1_005).await;
    assert_eq!(scan_decodes, 1_005);
    assert_eq!(paged_decodes, 3_015, "three pages, each decoding every row");
}

/// The same measurement one order of magnitude up: 10,000 rows pay 11 full
/// table decodes through the paged path and exactly 10,000 through the scan.
#[tokio::test]
async fn test_scan_decodes_each_row_once_for_10000_rows() {
    let (scan_decodes, paged_decodes) = measure_decodes(10_000).await;
    assert_eq!(scan_decodes, 10_000);
    assert_eq!(
        paged_decodes, 110_000,
        "eleven pages, each decoding every row"
    );
}

/// Issue #1386 acceptance (2): rows sharing one `modified_at` and rows cached
/// without any revision entry must produce the same complete id set and the
/// same payloads through the scan and through the paged read, in the same
/// `(modified_at, episode_id)` order.
#[tokio::test]
async fn test_scan_matches_paged_for_tied_and_legacy_rows() {
    let storage = create_test_storage().await.unwrap();
    let since = chrono::Utc::now() - chrono::Duration::days(1);

    // Three ordinary rows whose revision stamps are then forced to one
    // shared millisecond, so ordering has to fall back to episode id.
    let mut tied = Vec::new();
    for i in 0..3 {
        let episode = Episode::new(
            format!("tied task {i}"),
            TaskContext::default(),
            TaskType::Testing,
        );
        storage.store_episode(&episode).await.unwrap();
        tied.push(episode);
    }

    // Two rows written by a binary from before the revisions table existed:
    // no watermark, so `modified_at` falls back to `start_time`, and both
    // start at the same instant.
    let mut legacy = Vec::new();
    for i in 0..2 {
        let mut episode = Episode::new(
            format!("legacy task {i}"),
            TaskContext::default(),
            TaskType::Testing,
        );
        episode.start_time = since + chrono::Duration::hours(6);
        legacy.push(episode);
    }

    let tied_at_ms = (since + chrono::Duration::hours(12)).timestamp_millis();
    write_tied_and_legacy_rows(&storage, &tied, &legacy, tied_at_ms).await;

    let scanned = storage.scan_all_episodes().await.unwrap();
    let paged = paged_export(&storage, since).await;

    assert_eq!(scanned.len(), 5, "every row must be scanned");
    assert_eq!(paged.len(), 5, "every row must be paged");

    let scanned_ids: Vec<Uuid> = scanned.iter().map(|e| e.episode_id).collect();
    let paged_ids: Vec<Uuid> = paged.iter().map(|(e, _)| e.episode_id).collect();
    assert_eq!(
        scanned_ids, paged_ids,
        "both reads must agree on membership and on (modified_at, episode_id) order"
    );

    let scanned_by_id: HashMap<Uuid, &Episode> =
        scanned.iter().map(|e| (e.episode_id, e)).collect();
    let paged_by_id: HashMap<Uuid, &Episode> =
        paged.iter().map(|(e, _)| (e.episode_id, e)).collect();
    assert_eq!(
        scanned_by_id, paged_by_id,
        "the same ids must carry the same decoded payloads"
    );
    for episode in tied.iter().chain(&legacy) {
        assert!(
            scanned_by_id.contains_key(&episode.episode_id),
            "episode {} is missing from the scan",
            episode.episode_id
        );
    }
}

/// Issue #1386 acceptance (3): an episode written while the scan is running
/// is either in the result once or absent, never duplicated. One scan is one
/// read transaction, so it sees a single snapshot of the store while a
/// concurrent write commits around it.
#[tokio::test]
async fn test_scan_sees_a_concurrent_update_once_or_not_at_all() {
    let _guard = crate::decode_counter_guard().await;
    let storage = Arc::new(create_test_storage().await.unwrap());

    let stored: Vec<Episode> = (0..500)
        .map(|i| {
            Episode::new(
                format!("concurrent task {i}"),
                TaskContext::default(),
                TaskType::Testing,
            )
        })
        .collect();
    storage.store_episodes_batch(&stored).await.unwrap();

    let late = Episode::new(
        "written during the scan".to_string(),
        TaskContext::default(),
        TaskType::Testing,
    );
    let writer = {
        let storage = Arc::clone(&storage);
        let updated = stored[0].clone();
        let late = late.clone();
        tokio::spawn(async move {
            storage.store_episode(&updated).await.expect("update");
            storage.store_episode(&late).await.expect("insert");
        })
    };

    let scanned = storage.scan_all_episodes().await.unwrap();
    writer.await.expect("the concurrent writer must finish");

    let unique: HashSet<Uuid> = scanned.iter().map(|e| e.episode_id).collect();
    assert_eq!(
        unique.len(),
        scanned.len(),
        "a snapshot must never repeat an episode id"
    );
    assert!(
        scanned.len() == stored.len() || scanned.len() == stored.len() + 1,
        "the scan must see the store before or after the write, got {} of {} rows",
        scanned.len(),
        stored.len()
    );
    assert!(
        scanned
            .iter()
            .filter(|e| e.episode_id == late.episode_id)
            .count()
            <= 1,
        "the episode written during the scan must appear at most once"
    );
}

/// Issue #1386 acceptance (2): a row the scan cannot decode fails the scan.
/// Skipping it would publish an archive that silently lost an episode.
#[tokio::test]
async fn test_scan_fails_on_an_unreadable_row() {
    let storage = create_test_storage().await.unwrap();
    let readable = Episode::new(
        "readable task".to_string(),
        TaskContext::default(),
        TaskType::Testing,
    );
    storage.store_episode(&readable).await.unwrap();

    let db = Arc::clone(&storage.db);
    tokio::task::spawn_blocking(move || {
        let write_txn = db.begin_write().expect("write transaction");
        {
            let mut episodes = write_txn.open_table(EPISODES_TABLE).expect("episodes");
            let key = Uuid::new_v4().to_string();
            episodes
                .insert(key.as_str(), b"not a postcard episode".as_slice())
                .expect("insert a corrupt row");
        }
        write_txn.commit().expect("commit the corrupt row");
    })
    .await
    .expect("raw write task");

    let error = storage
        .scan_all_episodes()
        .await
        .expect_err("a row that cannot be decoded must fail the scan");
    assert!(
        error.to_string().contains("deserialize"),
        "unexpected error: {error}"
    );
}
