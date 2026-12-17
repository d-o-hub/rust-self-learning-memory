//! Restore-plan tests on the scripted backend: what the plan decides, and what
//! it refuses to write.
//!
//! The same plan drives the preview and the run, it reads only, an undecided
//! read aborts everything, and an aliased handle is one destination. The
//! end-to-end twin of these cases, against a real redb store, lives in
//! [`super::tests_restore`].

use std::sync::Arc;
use std::sync::atomic::Ordering;

use uuid::Uuid;

use super::commands::restore_backup;
use super::tests_archive::pattern;
use super::tests_backend_stub::{
    Behaviour, Scan, Stub, episode, memory_over, memory_with, scratch,
};
use super::tests_restore::{approach_pattern, named_episode, restore, write_archive};
use crate::config::Config;
use crate::output::OutputFormat;

/// Acceptance: durable data over an empty cache, every preview mode writes
/// nothing — no import, no `reconcile_episode`, no cache backfill.
#[tokio::test]
async fn a_preview_over_a_durable_hit_writes_nothing_into_the_cache() {
    let dir = scratch();
    let episode_id = Uuid::new_v4();
    let pattern_id = Uuid::new_v4();
    // The archive offers records the durable store already holds; the cache is
    // empty, which is exactly the read path that used to backfill it.
    let (archive, backup_id) = write_archive(
        &dir,
        vec![named_episode(episode_id, "durable copy")],
        vec![approach_pattern(pattern_id, "durable approach")],
    );

    let durable = Arc::new(
        Stub::new(Behaviour::Empty, Scan::Unsupported).holding(vec![episode_id], vec![pattern_id]),
    );
    let cache = Arc::new(Stub::new(Behaviour::Empty, Scan::Unsupported));
    let memory = memory_over(Arc::clone(&durable), Arc::clone(&cache));

    let preview = restore(&memory, &archive, &backup_id, false, true)
        .await
        .expect("preview");
    assert!(preview.dry_run, "the preview reports itself");
    assert_eq!(
        (preview.episodes_planned, preview.episodes_skipped),
        (0, 1),
        "the durable episode is a conflict"
    );
    assert_eq!(
        (preview.patterns_planned, preview.patterns_skipped),
        (0, 1),
        "the durable pattern is a conflict"
    );

    // The command entry point previews the same way.
    restore_backup(
        &memory,
        &Config::default(),
        OutputFormat::Json,
        archive.clone(),
        backup_id.clone(),
        false,
        true,
    )
    .await
    .expect("preview command");

    // A forced preview plans both records, so a write would show up here.
    let forced = restore(&memory, &archive, &backup_id, true, true)
        .await
        .expect("forced preview");
    assert_eq!(
        (forced.episodes_planned, forced.patterns_planned),
        (1, 1),
        "a forced preview plans the conflicts"
    );

    assert_eq!(
        (
            durable.episode_writes.load(Ordering::SeqCst),
            durable.pattern_writes.load(Ordering::SeqCst)
        ),
        (0, 0),
        "no preview may write to the durable backend"
    );
    assert_eq!(
        (
            cache.episode_writes.load(Ordering::SeqCst),
            cache.pattern_writes.load(Ordering::SeqCst)
        ),
        (0, 0),
        "no preview may backfill the cache from a durable hit"
    );
    assert_eq!(
        (
            durable.episode_reads.load(Ordering::SeqCst),
            durable.pattern_reads.load(Ordering::SeqCst)
        ),
        (3, 3),
        "each of the three previews resolved both records in the durable backend"
    );
    assert_eq!(
        (
            cache.episode_reads.load(Ordering::SeqCst),
            cache.pattern_reads.load(Ordering::SeqCst)
        ),
        (0, 0),
        "the empty cache is not consulted once the durable backend answers"
    );
}

/// Acceptance: a read failure on the last record aborts the restore, and the
/// records planned before it are not written.
///
/// Both record types are undecided reads, so both are checked: an outage on a
/// pattern must authorize nothing any more than one on an episode.
#[tokio::test]
async fn a_failed_preflight_read_aborts_before_the_first_write() {
    let dir = scratch();
    let first = Uuid::new_v4();
    let last = Uuid::new_v4();
    let failed_pattern = Uuid::new_v4();
    let (archive, backup_id) = write_archive(
        &dir,
        vec![
            named_episode(first, "writable"),
            named_episode(last, "unreadable"),
        ],
        vec![approach_pattern(failed_pattern, "unreadable")],
    );

    // An episode lookup fails after the first record was already planned.
    let stub =
        Arc::new(Stub::new(Behaviour::Empty, Scan::Unsupported).unable_to_read_episode(last));
    let memory = memory_with(Arc::clone(&stub));
    let error = restore_backup(
        &memory,
        &Config::default(),
        OutputFormat::Json,
        archive.clone(),
        backup_id.clone(),
        false,
        false,
    )
    .await
    .expect_err("an undecided read must not authorize a write");
    let message = format!("{error:#}");
    assert!(
        message.contains("could not read episode") && message.contains(&last.to_string()),
        "the failure names the record: {message}"
    );
    assert_eq!(
        (
            stub.episode_writes.load(Ordering::SeqCst),
            stub.pattern_writes.load(Ordering::SeqCst)
        ),
        (0, 0),
        "the earlier record was planned, so this pins that planning wrote nothing"
    );
    assert_eq!(
        stub.episode_reads.load(Ordering::SeqCst),
        2,
        "the first record was resolved before the second one failed"
    );
    assert_eq!(
        stub.pattern_reads.load(Ordering::SeqCst),
        0,
        "the episode pass aborted before the pattern pass started"
    );

    // The same failure on the pattern lookup writes the planned episodes too.
    let stub = Arc::new(
        Stub::new(Behaviour::Empty, Scan::Unsupported).unable_to_read_pattern(failed_pattern),
    );
    let memory = memory_with(Arc::clone(&stub));
    let error = restore_backup(
        &memory,
        &Config::default(),
        OutputFormat::Json,
        archive,
        backup_id,
        false,
        false,
    )
    .await
    .expect_err("an undecided pattern read must not authorize a write");
    let message = format!("{error:#}");
    assert!(
        message.contains("could not read pattern") && message.contains(&failed_pattern.to_string()),
        "the failure names the pattern: {message}"
    );
    assert_eq!(
        (
            stub.episode_writes.load(Ordering::SeqCst),
            stub.pattern_writes.load(Ordering::SeqCst)
        ),
        (0, 0),
        "both episodes were planned, so this pins that the pattern abort wrote nothing"
    );
    assert_eq!(
        stub.episode_reads.load(Ordering::SeqCst),
        2,
        "both episodes were resolved before the pattern pass failed"
    );
}

/// Acceptance: an aliased backend handle is one destination, not two.
#[tokio::test]
async fn an_aliased_destination_receives_one_write_per_planned_record() {
    let dir = scratch();
    let (archive, backup_id) = write_archive(&dir, vec![episode()], vec![pattern(Vec::new())]);
    let stub = Arc::new(Stub::new(Behaviour::Empty, Scan::Unsupported));
    let memory = memory_with(Arc::clone(&stub));

    let restored = restore(&memory, &archive, &backup_id, false, false)
        .await
        .expect("restore");
    assert_eq!(
        (restored.episodes_restored, restored.patterns_restored),
        (1, 1),
        "both records are restored once"
    );
    assert_eq!(
        (
            stub.episode_writes.load(Ordering::SeqCst),
            stub.pattern_writes.load(Ordering::SeqCst)
        ),
        (1, 1),
        "the same handle in both slots is written through once"
    );
}

/// The dedupe must not drop a genuinely separate backend.
#[tokio::test]
async fn a_two_handle_destination_receives_each_record_once_per_backend() {
    let dir = scratch();
    let (archive, backup_id) = write_archive(&dir, vec![episode()], vec![pattern(Vec::new())]);
    let durable = Arc::new(Stub::new(Behaviour::Empty, Scan::Unsupported));
    let cache = Arc::new(Stub::new(Behaviour::Empty, Scan::Unsupported));
    let memory = memory_over(Arc::clone(&durable), Arc::clone(&cache));

    let restored = restore(&memory, &archive, &backup_id, false, false)
        .await
        .expect("restore");
    assert_eq!(
        (restored.episodes_restored, restored.patterns_restored),
        (1, 1)
    );
    assert_eq!(
        (
            durable.episode_writes.load(Ordering::SeqCst),
            durable.pattern_writes.load(Ordering::SeqCst)
        ),
        (1, 1),
        "the durable backend is written"
    );
    assert_eq!(
        (
            cache.episode_writes.load(Ordering::SeqCst),
            cache.pattern_writes.load(Ordering::SeqCst)
        ),
        (1, 1),
        "the cache backend is written"
    );
}

/// Requirement: one plan, reported by the preview and then executed.
#[tokio::test]
async fn the_preview_and_the_run_report_the_same_plan() {
    let dir = scratch();
    let held_episode = Uuid::new_v4();
    let held_pattern = Uuid::new_v4();
    let fresh = Uuid::new_v4();
    let (archive, backup_id) = write_archive(
        &dir,
        vec![
            named_episode(held_episode, "already here"),
            named_episode(fresh, "new arrival"),
        ],
        vec![approach_pattern(held_pattern, "already here")],
    );
    let stub = Arc::new(
        Stub::new(Behaviour::Empty, Scan::Unsupported)
            .holding(vec![held_episode], vec![held_pattern]),
    );
    let memory = memory_with(Arc::clone(&stub));

    let preview = restore(&memory, &archive, &backup_id, false, true)
        .await
        .expect("preview");
    assert_eq!(
        (
            preview.episodes_planned,
            preview.episodes_skipped,
            preview.patterns_planned,
            preview.patterns_skipped
        ),
        (1, 1, 0, 1),
        "the preview counts planned and skipped records for both types"
    );

    let run = restore(&memory, &archive, &backup_id, false, false)
        .await
        .expect("restore");
    assert_eq!(
        (
            run.episodes_planned,
            run.episodes_skipped,
            run.patterns_planned,
            run.patterns_skipped
        ),
        (
            preview.episodes_planned,
            preview.episodes_skipped,
            preview.patterns_planned,
            preview.patterns_skipped
        ),
        "the run executes the plan the preview reported"
    );
    assert_eq!(
        (run.episodes_restored, run.patterns_restored),
        (1, 0),
        "only the missing episode is written"
    );
    assert_eq!(
        (
            stub.episode_writes.load(Ordering::SeqCst),
            stub.pattern_writes.load(Ordering::SeqCst)
        ),
        (1, 0),
        "the preview wrote nothing and the run wrote the missing episode once"
    );
}
