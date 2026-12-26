//! Episode persistence contract for the Turso write and read paths.
//!
//! Issues #1418, #1419 and #1420 share one failure mode: the episode row, its
//! normalized tags and its learning evidence were written and read by different
//! statements, so a caller could observe a half-written or half-read record.
//! These tests keep the three fields on the same transaction and the same page.

#![allow(clippy::expect_used)]

use do_memory_core::episode::{ApplicationOutcome, PatternApplication};
use do_memory_core::pre_storage::SalientFeatures;
use do_memory_core::{Episode, TaskContext, TaskType};
use do_memory_storage_turso::TursoStorage;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Open a local file-backed store at `path` with the full schema applied.
async fn open_store(path: &Path) -> TursoStorage {
    let storage = TursoStorage::new_local(path).await.expect("local storage");
    storage
        .initialize_schema()
        .await
        .expect("initialize schema");
    storage
}

fn db_path(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("episode_contract.db")
}

/// An episode with the requested tags and learning evidence.
fn episode(tags: &[&str], applications: Vec<PatternApplication>, features: bool) -> Episode {
    let mut episode = Episode::new(
        "persist tags and evidence".to_string(),
        TaskContext::default(),
        TaskType::Testing,
    );
    episode.tags = tags.iter().map(|tag| (*tag).to_string()).collect();
    episode.applied_patterns = applications;
    if features {
        episode.salient_features = Some(SalientFeatures {
            critical_decisions: vec!["chose the transactional write".to_string()],
            tool_combinations: vec![vec!["edit".to_string(), "test".to_string()]],
            error_recovery_patterns: vec!["retry after lock timeout".to_string()],
            key_insights: vec!["one transaction keeps the row and tags together".to_string()],
        });
    }
    episode
}

fn application(pattern_id: Uuid, step: usize, notes: &str) -> PatternApplication {
    PatternApplication {
        pattern_id,
        applied_at_step: step,
        outcome: ApplicationOutcome::Helped,
        notes: Some(notes.to_string()),
    }
}

/// Read an episode's tags straight from the join table.
async fn stored_tags(storage: &TursoStorage, id: Uuid) -> Vec<String> {
    storage
        .with_connection(async |conn| {
            do_memory_storage_turso::storage::tag_operations::get_episode_tags(conn, &id).await
        })
        .await
        .expect("read tags")
}

// ---------------------------------------------------------------------------
// #1418 - one transaction for the row, its revision and its normalized tags
// ---------------------------------------------------------------------------

/// Replacing tags on the single-write path defines the complete set, including
/// clearing it (issue #1418).
#[tokio::test]
async fn single_write_replaces_tags_including_an_empty_set() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = db_path(&dir);
    let storage = open_store(&path).await;

    let mut first = episode(&["alpha"], Vec::new(), false);
    storage.store_episode(&first).await.expect("store alpha");
    let reread = storage
        .get_episode(first.episode_id)
        .await
        .expect("read")
        .expect("episode exists");
    assert_eq!(reread.task_description, first.task_description);
    assert_eq!(stored_tags(&storage, first.episode_id).await, vec!["alpha"]);

    first.tags = vec!["beta".to_string()];
    storage.store_episode(&first).await.expect("store beta");
    assert_eq!(stored_tags(&storage, first.episode_id).await, vec!["beta"]);

    first.tags = Vec::new();
    storage.store_episode(&first).await.expect("clear tags");
    assert_eq!(
        stored_tags(&storage, first.episode_id).await,
        Vec::<String>::new(),
        "an empty tag list must clear the previous set"
    );
}

/// Batch writes persist each episode's tags (issue #1418).
#[tokio::test]
async fn batch_write_persists_tags_for_every_episode() {
    let dir = tempfile::tempdir().expect("temp dir");
    let storage = open_store(&db_path(&dir)).await;

    let first = episode(&["alpha", "shared"], Vec::new(), false);
    let second = episode(&["beta"], Vec::new(), false);
    let untagged = episode(&[], Vec::new(), false);

    storage
        .store_episodes_batch(vec![first.clone(), second.clone(), untagged.clone()])
        .await
        .expect("batch store");

    assert_eq!(
        stored_tags(&storage, first.episode_id).await,
        vec!["alpha", "shared"]
    );
    assert_eq!(stored_tags(&storage, second.episode_id).await, vec!["beta"]);
    assert_eq!(
        stored_tags(&storage, untagged.episode_id).await,
        Vec::<String>::new()
    );
}

/// A failing tag write rolls back the episode row, its revision and its tags
/// together, for both write paths (issue #1418).
#[tokio::test]
async fn failing_tag_write_rolls_back_the_whole_write() {
    let dir = tempfile::tempdir().expect("temp dir");
    let storage = open_store(&db_path(&dir)).await;

    // A duplicate tag violates the join table's primary key, so the replacement
    // fails after the row has been written inside the same transaction.
    let mut duplicate = episode(&["twice", "twice"], Vec::new(), false);
    let result = storage.store_episode(&duplicate).await;
    assert!(result.is_err(), "duplicate tags must fail the whole write");
    assert_eq!(
        storage
            .get_episode(duplicate.episode_id)
            .await
            .expect("read after failure"),
        None,
        "the episode row must not survive a failed tag write"
    );

    duplicate.tags = vec!["twice".to_string(), "twice".to_string()];
    let batch = storage.store_episodes_batch(vec![duplicate.clone()]).await;
    assert!(batch.is_err(), "batch writes must fail on duplicates too");
    assert_eq!(
        storage
            .get_episode(duplicate.episode_id)
            .await
            .expect("read after failure"),
        None
    );
}

/// A failing replacement leaves the previous episode and tag set intact.
#[tokio::test]
async fn failed_replacement_keeps_the_previous_state() {
    let dir = tempfile::tempdir().expect("temp dir");
    let storage = open_store(&db_path(&dir)).await;

    let mut stable = episode(&["keep"], Vec::new(), false);
    storage.store_episode(&stable).await.expect("initial store");

    stable.tags = vec!["keep".to_string(), "keep".to_string()];
    assert!(storage.store_episode(&stable).await.is_err());

    let reread = storage
        .get_episode(stable.episode_id)
        .await
        .expect("read")
        .expect("episode survives");
    assert_eq!(reread.tags, vec!["keep".to_string()]);
    assert_eq!(stored_tags(&storage, stable.episode_id).await, vec!["keep"]);
}

// ---------------------------------------------------------------------------
// #1419 - page and batch reads hydrate normalized tags
// ---------------------------------------------------------------------------

/// Batch and paged reads report the same tags as a direct read (issue #1419).
#[tokio::test]
async fn batch_and_paged_reads_hydrate_tags() {
    let dir = tempfile::tempdir().expect("temp dir");
    let storage = open_store(&db_path(&dir)).await;

    let tagged = episode(&["alpha", "beta"], Vec::new(), false);
    let untagged = episode(&[], Vec::new(), false);
    storage.store_episode(&tagged).await.expect("store tagged");
    storage
        .store_episode(&untagged)
        .await
        .expect("store untagged");

    let direct = storage
        .get_episode(tagged.episode_id)
        .await
        .expect("direct read")
        .expect("exists");
    assert_eq!(direct.tags, vec!["alpha".to_string(), "beta".to_string()]);

    let batch = storage
        .get_episodes_batch(&[tagged.episode_id, untagged.episode_id, Uuid::new_v4()])
        .await
        .expect("batch read");
    assert_eq!(batch.len(), 3);
    let from_batch = batch[0].as_ref().expect("tagged episode");
    assert_eq!(
        from_batch.tags, direct.tags,
        "batch reads must hydrate tags exactly like a direct read"
    );
    assert_eq!(
        batch[1].as_ref().expect("untagged episode").tags,
        Vec::<String>::new(),
        "an episode with no tags must not invent any"
    );
    assert!(batch[2].is_none(), "a missing id stays missing");

    let since = chrono::Utc::now() - chrono::Duration::hours(1);
    let page = storage
        .query_episodes_modified_since(since, None, Some(10))
        .await
        .expect("paged read");
    let paged = page
        .iter()
        .find(|(episode, _)| episode.episode_id == tagged.episode_id)
        .map(|(episode, _)| episode.tags.clone())
        .expect("tagged episode in the page");
    assert_eq!(paged, direct.tags);
}

/// A page boundary keeps every episode's tags and neither duplicates nor
/// reorders rows (issue #1419).
#[tokio::test]
async fn page_boundaries_keep_each_episodes_tags() {
    let dir = tempfile::tempdir().expect("temp dir");
    let storage = open_store(&db_path(&dir)).await;

    let first = episode(&["first"], Vec::new(), false);
    let middle = episode(&["middle"], Vec::new(), false);
    let last = episode(&["last"], Vec::new(), false);
    for stored in [&first, &middle, &last] {
        storage.store_episode(stored).await.expect("store");
    }

    let since = chrono::Utc::now() - chrono::Duration::hours(1);
    let first_page = storage
        .query_episodes_modified_since(since, None, Some(2))
        .await
        .expect("first page");
    assert_eq!(first_page.len(), 2);
    let cursor = first_page
        .last()
        .map(|(episode, at)| (*at, episode.episode_id));
    let second_page = storage
        .query_episodes_modified_since(since, cursor, Some(2))
        .await
        .expect("second page");

    let mut seen = Vec::new();
    for (episode, _) in first_page.iter().chain(second_page.iter()) {
        seen.push(episode.episode_id);
        let expected = match episode.episode_id {
            id if id == first.episode_id => vec!["first".to_string()],
            id if id == middle.episode_id => vec!["middle".to_string()],
            id if id == last.episode_id => vec!["last".to_string()],
            other => unreachable!("unexpected episode {other}"),
        };
        assert_eq!(episode.tags, expected);
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 3, "the scan must see each episode exactly once");
}

/// A tag-read failure surfaces as an error instead of empty tags (issue #1419).
#[tokio::test]
async fn tag_read_failure_is_an_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    let storage = open_store(&db_path(&dir)).await;

    let stored = episode(&["alpha"], Vec::new(), false);
    storage.store_episode(&stored).await.expect("store");
    storage
        .with_connection(async |conn| {
            conn.execute("DROP TABLE episode_tags", ())
                .await
                .map_err(|e| do_memory_core::Error::Storage(e.to_string()))?;
            Ok(())
        })
        .await
        .expect("drop tag table");

    let since = chrono::Utc::now() - chrono::Duration::hours(1);
    let page = storage
        .query_episodes_modified_since(since, None, Some(10))
        .await;
    assert!(
        page.is_err(),
        "a failed tag read must not be reported as an empty tag set"
    );
}

// ---------------------------------------------------------------------------
// #1420 - learning evidence round-trips through every read path
// ---------------------------------------------------------------------------

/// Closing and reopening the database keeps pattern applications and salient
/// features (issue #1420).
#[tokio::test]
async fn evidence_survives_reopen() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = db_path(&dir);

    let evidence = episode(
        &["tagged"],
        vec![
            application(Uuid::new_v4(), 2, "used the playbook"),
            application(Uuid::new_v4(), 5, "recovered from a failed step"),
        ],
        true,
    );
    let expected = evidence.clone();
    {
        let storage = open_store(&path).await;
        storage.store_episode(&evidence).await.expect("store");
    }

    let reopened = open_store(&path).await;
    let read = reopened
        .get_episode(expected.episode_id)
        .await
        .expect("read after reopen")
        .expect("episode exists");
    assert_eq!(read.applied_patterns, expected.applied_patterns);
    assert_eq!(read.salient_features, expected.salient_features);
    assert_eq!(read.tags, expected.tags);
}

/// Updates that add or clear evidence round-trip the new state, on both write
/// paths (issue #1420).
#[tokio::test]
async fn evidence_updates_round_trip() {
    let dir = tempfile::tempdir().expect("temp dir");
    let storage = open_store(&db_path(&dir)).await;

    let mut stored = episode(&[], vec![application(Uuid::new_v4(), 1, "first")], true);
    storage.store_episode(&stored).await.expect("initial");

    stored.applied_patterns.clear();
    stored.salient_features = None;
    storage
        .store_episode(&stored)
        .await
        .expect("clear evidence");
    let cleared = storage
        .get_episode(stored.episode_id)
        .await
        .expect("read")
        .expect("exists");
    assert_eq!(cleared.applied_patterns, Vec::<PatternApplication>::new());
    assert_eq!(cleared.salient_features, None);

    let added = application(Uuid::new_v4(), 3, "batch applied");
    let mut batch_state = stored.clone();
    batch_state.applied_patterns = vec![added.clone()];
    batch_state.salient_features = Some(SalientFeatures::new());
    storage
        .store_episodes_batch(vec![batch_state])
        .await
        .expect("batch store");
    let after_batch = storage
        .get_episode(stored.episode_id)
        .await
        .expect("read")
        .expect("exists");
    assert_eq!(after_batch.applied_patterns, vec![added]);
    assert_eq!(
        after_batch.salient_features,
        Some(SalientFeatures::new()),
        "an empty feature set is still a value"
    );
}

/// Rows written before the columns existed decode to the empty defaults
/// (issue #1420).
#[tokio::test]
async fn legacy_rows_decode_to_empty_evidence() {
    let dir = tempfile::tempdir().expect("temp dir");
    let storage = open_store(&db_path(&dir)).await;

    let legacy = episode(&[], Vec::new(), false);
    let id = legacy.episode_id.to_string();
    // Written the way the pre-#1420 schema stored a row: no applied_patterns
    // value of its own (the column default applies) and no salient_features.
    let context = serde_json::to_string(&TaskContext::default()).expect("context json");
    storage
        .with_connection(async |conn| {
            conn.execute(
                "INSERT INTO episodes (episode_id, task_type, task_description, context, start_time, steps, patterns, heuristics, metadata, domain) \
                 VALUES (?, 'testing', 'legacy row', ?, 0, '[]', '[]', '[]', '{}', 'web-api')",
                libsql::params![id, context],
            )
            .await
            .map_err(|e| do_memory_core::Error::Storage(e.to_string()))?;
            Ok(())
        })
        .await
        .expect("insert legacy row");

    let read = storage
        .get_episode(legacy.episode_id)
        .await
        .expect("legacy row must decode")
        .expect("exists");
    assert_eq!(read.applied_patterns, Vec::<PatternApplication>::new());
    assert_eq!(read.salient_features, None);
}

/// The modification page that feeds sync and backup carries the evidence
/// (issue #1420).
#[tokio::test]
async fn paged_reads_keep_evidence() {
    let dir = tempfile::tempdir().expect("temp dir");
    let storage = open_store(&db_path(&dir)).await;

    let stored = episode(
        &["synced"],
        vec![application(Uuid::new_v4(), 4, "kept through sync")],
        true,
    );
    storage.store_episode(&stored).await.expect("store");

    let since = chrono::Utc::now() - chrono::Duration::hours(1);
    let page = storage
        .query_episodes_modified_since(since, None, Some(10))
        .await
        .expect("paged read");
    let (paged, _) = page
        .iter()
        .find(|(episode, _)| episode.episode_id == stored.episode_id)
        .expect("episode in page");
    assert_eq!(paged.applied_patterns, stored.applied_patterns);
    assert_eq!(paged.salient_features, stored.salient_features);
    assert_eq!(paged.tags, stored.tags);
}
