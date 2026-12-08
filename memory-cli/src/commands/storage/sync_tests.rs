//! Tests for the `storage sync` engine and its command wiring (issue #1330).
//!
//! Every test drives the real engine through [`execute_sync`] with the in-memory
//! doubles in [`super::sync_fakes`], so no Turso or redb instance is required.

use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use do_memory_core::semantic::EpisodeSummary;
use do_memory_core::{Episode, Heuristic, Pattern, PatternEffectiveness};
use uuid::Uuid;

use super::super::commands::{execute_sync, sync_storage};
use super::super::sync_fakes::{FakeBackend, arc, episode_at, quiet, run};
use super::super::sync_result::{SyncMode, SyncStatus};
use super::SyncOptions;
use crate::config::Config;
use crate::output::OutputFormat;

// ---------------------------------------------------------------------------
// Acceptance criterion 1: aliased single backend, zero writes
// ---------------------------------------------------------------------------

#[tokio::test]
async fn sync_aliased_handles_report_single_backend_and_write_nothing() {
    // Arrange: one handle in both slots, exactly like `create_redb_only_memory`.
    let backend = Arc::new(FakeBackend::new());
    backend.seed(vec![
        (episode_at(1, Utc::now()), Utc::now()),
        (episode_at(2, Utc::now()), Utc::now()),
    ]);
    let handle = arc(&backend);

    // Act
    let result = execute_sync(&handle, &handle, SyncOptions::new(false, false), &quiet).await;

    // Assert
    assert_eq!(result.status, SyncStatus::SingleBackend);
    assert_eq!(result.episodes_synced, 0);
    assert_eq!(result.pages_scanned, 0);
    assert_eq!(backend.writes().len(), 0, "no write may reach a backend");
    assert_eq!(
        backend.page_queries(),
        0,
        "the alias must be detected before any query"
    );
    assert!(result.message.is_some(), "the no-op must explain itself");
    assert!(result.hint.is_some(), "the no-op must be actionable");
}

#[tokio::test]
async fn sync_command_aliased_memory_succeeds_without_writes() {
    // Arrange: the reported default redb-only configuration.
    let backend = Arc::new(FakeBackend::new());
    backend.seed(vec![(episode_at(1, Utc::now()), Utc::now())]);
    let handle = arc(&backend);
    let memory = do_memory_core::SelfLearningMemory::with_storage(
        do_memory_core::MemoryConfig::default(),
        Arc::clone(&handle),
        handle,
    );

    // Act
    let outcome = sync_storage(
        &memory,
        &Config::default(),
        OutputFormat::Json,
        false,
        false,
    )
    .await;

    // Assert
    assert!(outcome.is_ok(), "a single-backend sync is not an error");
    assert_eq!(backend.writes().len(), 0);
}

// ---------------------------------------------------------------------------
// Acceptance criterion 2: >1,000 modifications with a timestamp tie
// ---------------------------------------------------------------------------

#[tokio::test]
async fn sync_delivers_more_than_one_page_including_a_timestamp_tie() {
    // Arrange: 2,503 modifications, three of them sharing one timestamp across
    // the first page boundary (default page size is 1,000). Indices 999, 1,000,
    // and 1,001 all carry the millisecond of index 999, so the tie straddles
    // pages one and two.
    let base = Utc::now() - Duration::days(3);
    let mut rows: Vec<(Episode, DateTime<Utc>)> = (0..2_503_i64)
        .map(|index| {
            let modified_at = match index {
                1_000 | 1_001 => base + Duration::milliseconds(999),
                _ => base + Duration::milliseconds(index),
            };
            let position = usize::try_from(index).expect("fixture index fits in usize");
            (episode_at(position, base), modified_at)
        })
        .collect();
    rows.sort_by_key(|(episode, modified_at)| (*modified_at, episode.episode_id));
    let source = Arc::new(FakeBackend::new());
    source.seed(rows);
    let destination = Arc::new(FakeBackend::new());

    // Act
    let result = run(&source, &destination, SyncOptions::new(false, false)).await;

    // Assert
    assert_eq!(result.status, SyncStatus::Completed);
    assert_eq!(result.episodes_synced, 2_503);
    assert!(
        result.pages_scanned >= 3,
        "a 2,503-row scan needs several keyset pages, saw {}",
        result.pages_scanned
    );
    assert_eq!(
        destination.stored_count(),
        2_503,
        "every modification must reach the cache exactly once"
    );
    assert_eq!(
        destination.writes().len(),
        2_503,
        "no row may be written twice across pages"
    );
}

// ---------------------------------------------------------------------------
// Acceptance criterion 2: an old episode edited now still arrives
// ---------------------------------------------------------------------------

#[tokio::test]
async fn sync_incremental_delivers_an_old_episode_modified_now() {
    // Arrange: the episode started 30 days ago (outside every legacy window) and
    // was modified a minute ago, after the durable watermark.
    let now = Utc::now();
    let episode = episode_at(1, now - Duration::days(30));
    let episode_id = episode.episode_id;
    let source = Arc::new(FakeBackend::new());
    source.seed(vec![(episode, now - Duration::minutes(1))]);
    source.seed_watermark(now - Duration::hours(6));
    let destination = Arc::new(FakeBackend::new());

    // Act
    let result = run(&source, &destination, SyncOptions::new(false, false)).await;

    // Assert
    assert_eq!(result.status, SyncStatus::Completed);
    assert_eq!(result.episodes_synced, 1);
    assert!(
        destination.holds(episode_id),
        "a modification newer than the watermark must reach the cache even when \
         the episode's start_time is older than any lookback window"
    );
}

// ---------------------------------------------------------------------------
// Acceptance criterion 3: a full scan fills an empty cache with old episodes
// ---------------------------------------------------------------------------

#[tokio::test]
async fn sync_full_scan_fills_an_empty_cache_with_old_episodes() {
    // Arrange: three episodes last modified 400 days ago, and a watermark that
    // an incremental run would resume from (so it would skip all three).
    let long_ago = Utc::now() - Duration::days(400);
    let source = Arc::new(FakeBackend::new());
    let ids: Vec<Uuid> = (0..3)
        .map(|index| {
            let episode = episode_at(index, long_ago);
            let id = episode.episode_id;
            source.seed(vec![(episode, long_ago)]);
            id
        })
        .collect();
    source.seed_watermark(Utc::now());
    let destination = Arc::new(FakeBackend::new());

    // Act
    let result = run(&source, &destination, SyncOptions::new(true, false)).await;

    // Assert
    assert_eq!(result.status, SyncStatus::Completed);
    assert_eq!(result.mode, SyncMode::Full);
    assert_eq!(
        result.resume_from, "epoch",
        "a full scan ignores the watermark"
    );
    assert_eq!(result.episodes_synced, 3);
    for id in ids {
        assert!(destination.holds(id), "full sync must fill an empty cache");
    }
}

// ---------------------------------------------------------------------------
// Acceptance criterion 3: a failed page resumes without skipping or repeating
// ---------------------------------------------------------------------------

#[tokio::test]
async fn sync_resumes_after_a_failed_page_without_skipping_or_repeating() {
    // Arrange: six modifications, two per page, and the fourth write rejected.
    let base = Utc::now() - Duration::days(2);
    let rows: Vec<(Episode, DateTime<Utc>)> = (0..6_i64)
        .map(|index| {
            let position = usize::try_from(index).expect("fixture index fits in usize");
            (episode_at(position, base), base + Duration::seconds(index))
        })
        .collect();
    let ids: Vec<Uuid> = rows.iter().map(|(episode, _)| episode.episode_id).collect();
    let source = Arc::new(FakeBackend::new());
    source.seed(rows);
    let destination = Arc::new(FakeBackend::new());
    destination.fail_writes_for(ids[3]);

    // Act: the first run fails on page two and leaves the watermark at page one.
    let failed = run(
        &source,
        &destination,
        SyncOptions::new(false, false).with_page_size(2),
    )
    .await;

    // Assert: incomplete, and the durable watermark did not pass the failure.
    assert_eq!(failed.status, SyncStatus::Incomplete);
    assert_eq!(failed.errors, 1);
    assert!(failed.message.is_some());
    let checkpoint = source.watermark().expect("page one must be checkpointed");
    assert!(
        checkpoint < base + Duration::seconds(2),
        "the watermark must stay before the failed page"
    );

    let written_before_restart = destination.writes();

    // Act: restart, exactly as a later process would.
    destination.heal();
    let resumed = run(
        &source,
        &destination,
        SyncOptions::new(false, false).with_page_size(2),
    )
    .await;

    // Assert: the restart resumed from the checkpoint, not from a new window.
    assert_eq!(resumed.status, SyncStatus::Completed);
    assert_eq!(
        resumed.resume_from,
        checkpoint.to_rfc3339(),
        "the restart must resume from the durable watermark"
    );
    assert_eq!(
        destination.stored_count(),
        6,
        "a resumed run must not skip a modification"
    );
    for (index, id) in ids.iter().enumerate() {
        assert!(destination.holds(*id), "episode {index} must be cached");
        let total = destination.write_count(*id);
        if written_before_restart.contains(id) {
            // The boundary instant is re-read inclusively, so a row already
            // written may be written once more; never more than that.
            assert!(
                total <= 2,
                "episode {index} was written {total} times on resume"
            );
        } else {
            assert_eq!(
                total, 1,
                "episode {index} was missed by the failed page and must be \
                 written exactly once on resume"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Acceptance criterion 3: linked records and their status stay visible
// ---------------------------------------------------------------------------

#[tokio::test]
async fn sync_mirrors_patterns_heuristics_and_summary_with_visible_counts() {
    // Arrange
    let mut episode = episode_at(1, Utc::now() - Duration::days(1));
    let pattern = Pattern::ContextPattern {
        id: Uuid::new_v4(),
        context_features: vec!["retry".to_string()],
        recommended_approach: "backoff".to_string(),
        evidence: vec![episode.episode_id],
        success_rate: 0.9,
        effectiveness: PatternEffectiveness::default(),
    };
    let heuristic = Heuristic::new("request fails".to_string(), "back off".to_string(), 0.8);
    episode.patterns = vec![pattern.id()];
    episode.heuristics = vec![heuristic.heuristic_id];
    let episode_id = episode.episode_id;

    let source = Arc::new(FakeBackend::new());
    source.seed(vec![(episode, Utc::now())]);
    source
        .patterns
        .lock()
        .unwrap()
        .insert(pattern.id(), pattern.clone());
    source
        .heuristics
        .lock()
        .unwrap()
        .insert(heuristic.heuristic_id, heuristic.clone());
    let mut summary = EpisodeSummary::new(episode_id);
    summary.summary_text = "sync linked fixture".to_string();
    source.summaries.lock().unwrap().insert(episode_id, summary);
    let destination = Arc::new(FakeBackend::new());

    // Act
    let result = run(&source, &destination, SyncOptions::new(false, false)).await;

    // Assert: linked records arrive and the counts are in the result.
    assert_eq!(result.status, SyncStatus::Completed);
    assert_eq!(result.patterns_synced, 1);
    assert_eq!(result.heuristics_synced, 1);
    assert_eq!(result.summaries_synced, 1);
    assert!(
        destination
            .patterns
            .lock()
            .unwrap()
            .contains_key(&pattern.id())
    );
    assert!(
        destination
            .heuristics
            .lock()
            .unwrap()
            .contains_key(&heuristic.heuristic_id)
    );
    assert_eq!(
        destination
            .summaries
            .lock()
            .unwrap()
            .get(&episode_id)
            .map(|summary| summary.summary_text.clone()),
        Some("sync linked fixture".to_string())
    );

    let mut rendered = Vec::new();
    crate::output::Output::write_human(&result, &mut rendered).unwrap();
    let rendered = String::from_utf8(rendered).unwrap();
    assert!(
        rendered.contains("Summaries synced: 1"),
        "the summary status must be visible; got: {rendered}"
    );
}

// ---------------------------------------------------------------------------
// Acceptance criterion 4: one parseable result, incomplete is not success
// ---------------------------------------------------------------------------

#[tokio::test]
async fn sync_result_serializes_to_one_parseable_object() {
    // Arrange
    let source = Arc::new(FakeBackend::new());
    source.seed(vec![(episode_at(1, Utc::now()), Utc::now())]);
    let destination = Arc::new(FakeBackend::new());

    // Act
    let result = run(&source, &destination, SyncOptions::new(false, false)).await;
    let json: serde_json::Value =
        serde_json::from_str(&serde_json::to_string(&result).unwrap()).unwrap();

    // Assert
    assert_eq!(json["status"], "completed");
    assert_eq!(json["mode"], "incremental");
    assert_eq!(json["episodes_synced"], 1);
    assert_eq!(json["paging"], "modification_keyset");
    assert!(json["watermark"].is_string());
    assert!(json["resume_from"].is_string());
}

#[tokio::test]
async fn sync_write_failure_is_incomplete_and_fails_the_command() {
    // Arrange: the cache rejects the only write.
    let episode = episode_at(1, Utc::now());
    let episode_id = episode.episode_id;
    let source = Arc::new(FakeBackend::new());
    source.seed(vec![(episode, Utc::now())]);
    let destination = Arc::new(FakeBackend::new());
    destination.fail_writes_for(episode_id);

    // Act
    let result = run(&source, &destination, SyncOptions::new(false, false)).await;

    // Assert: machine-readable incomplete, and the command exits non-zero.
    assert_eq!(result.status, SyncStatus::Incomplete);
    let json: serde_json::Value =
        serde_json::from_str(&serde_json::to_string(&result).unwrap()).unwrap();
    assert_eq!(json["status"], "incomplete");
    let message = result
        .message
        .clone()
        .expect("the failure must be explained");
    assert!(
        message.contains(&episode_id.to_string()) && message.contains("failed to write"),
        "the failure must name the record; got: {message}"
    );
    let error = result
        .into_command_result()
        .expect_err("an incomplete sync must not exit 0");
    assert!(error.to_string().contains("incomplete"));
}

#[tokio::test]
async fn sync_dry_run_reports_the_plan_and_writes_nothing() {
    // Arrange
    let source = Arc::new(FakeBackend::new());
    source.seed(vec![(episode_at(1, Utc::now()), Utc::now())]);
    source.seed_watermark(Utc::now() - Duration::hours(2));
    let destination = Arc::new(FakeBackend::new());

    // Act
    let result = run(&source, &destination, SyncOptions::new(false, true)).await;

    // Assert
    assert_eq!(result.status, SyncStatus::DryRun);
    assert_eq!(destination.writes().len(), 0);
    assert_eq!(result.episodes_synced, 0);
    assert!(result.message.is_some());
}

#[tokio::test]
async fn sync_legacy_source_falls_back_to_one_window_and_advances_no_watermark() {
    // Arrange: a source without modification pagination or durable watermarks.
    let source = Arc::new(FakeBackend::legacy());
    let episode = episode_at(1, Utc::now());
    let episode_id = episode.episode_id;
    source.seed(vec![(episode, Utc::now())]);
    let destination = Arc::new(FakeBackend::new());

    // Act
    let result = run(&source, &destination, SyncOptions::new(false, false)).await;

    // Assert: it still copies, but says the paging is degraded.
    assert_eq!(result.status, SyncStatus::Completed);
    assert_eq!(result.episodes_synced, 1);
    assert!(destination.holds(episode_id));
    assert_eq!(result.paging, "legacy_window");
    assert!(result.watermark.is_none(), "no watermark may be claimed");
    assert!(
        result.hint.is_some(),
        "the degraded mode must be actionable"
    );
}
