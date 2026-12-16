//! Restore-plan tests: what a restore decides before it writes anything.
//!
//! The round-trip file covers the happy paths against a real store. This one
//! pins the decision itself — conflicts are preserved for episodes *and*
//! patterns, `--force` replaces them, a preview writes nothing (not even the
//! cache backfill a durable hit used to trigger), an undecided read aborts the
//! whole restore, and an aliased handle is written through once.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use do_memory_core::{
    Episode, MemoryConfig, Pattern, PatternEffectiveness, SelfLearningMemory, StorageBackend,
    TaskContext, TaskType,
};
use uuid::Uuid;

use super::archive::Archive;
use super::commands::{plan_restore, restore_backup};
use super::tests_archive::pattern;
use super::tests_backend_stub::{Behaviour, Stub, memory_over, memory_with, record, scratch};
use super::types::{BackupFormat, RestoreResult};
use crate::config::Config;
use crate::output::OutputFormat;

async fn redb(path: &Path) -> Arc<dyn StorageBackend> {
    let storage = do_memory_storage_redb::RedbStorage::new(path)
        .await
        .expect("redb storage");
    Arc::new(storage)
}

/// A memory whose durable and cache slots are the same redb handle, which is
/// how a redb-only deployment is built.
fn attached(backend: &Arc<dyn StorageBackend>) -> SelfLearningMemory {
    SelfLearningMemory::with_storage(
        MemoryConfig {
            quality_threshold: 0.0,
            batch_config: None,
            ..MemoryConfig::default()
        },
        Arc::clone(backend),
        Arc::clone(backend),
    )
}

/// Write an archive holding `episodes` and `patterns`, and return its path and
/// the ID its envelope advertises.
fn write_archive(dir: &Path, episodes: Vec<Episode>, patterns: Vec<Pattern>) -> (PathBuf, String) {
    let archive = Archive::new(
        Uuid::new_v4(),
        BackupFormat::Json,
        false,
        episodes,
        patterns,
    );
    let id = archive.header.as_ref().expect("envelope").backup_id;
    let path = dir.join(format!("backup_{id}.json"));
    std::fs::write(
        &path,
        archive
            .encode(BackupFormat::Json, false)
            .expect("encode archive"),
    )
    .expect("write archive");
    (path, id.to_string())
}

fn episode(id: Uuid, task: &str) -> Episode {
    let mut episode = Episode::new(task.to_string(), TaskContext::default(), TaskType::Testing);
    episode.episode_id = id;
    episode
}

fn approach_pattern(id: Uuid, approach: &str) -> Pattern {
    Pattern::ContextPattern {
        id,
        context_features: vec!["rust".to_string()],
        recommended_approach: approach.to_string(),
        evidence: Vec::new(),
        success_rate: 0.5,
        effectiveness: PatternEffectiveness::default(),
    }
}

fn approach(pattern: &Pattern) -> &str {
    match pattern {
        Pattern::ContextPattern {
            recommended_approach,
            ..
        } => recommended_approach,
        other => panic!("unexpected pattern variant: {other:?}"),
    }
}

async fn restore(
    memory: &SelfLearningMemory,
    archive: &Path,
    backup_id: &str,
    force: bool,
    dry_run: bool,
) -> anyhow::Result<RestoreResult> {
    plan_restore(
        memory,
        &Config::default(),
        archive.to_path_buf(),
        backup_id.to_string(),
        force,
        dry_run,
    )
    .await
}

/// Reopen `store` and read back what it now holds under both IDs.
///
/// Reopening is the point: the assertions then describe what reached disk, not
/// what the restore reported.
async fn contents(store: &Path, episode_id: Uuid, pattern_id: Uuid) -> (String, String) {
    let destination = redb(store).await;
    let episode = destination
        .get_episode(episode_id)
        .await
        .expect("read episode")
        .expect("the destination holds the episode");
    let pattern = destination
        .get_pattern(pattern_id)
        .await
        .expect("read pattern")
        .expect("the destination holds the pattern");
    (episode.task_description, approach(&pattern).to_string())
}

/// Acceptance: seed different contents under matching episode and pattern IDs,
/// then confirm the destination keeps both originals by default and replaces
/// both under `--force`.
#[tokio::test]
async fn matching_ids_keep_both_originals_until_force_replaces_them() {
    let dir = scratch("backup-restore-plan");
    let store = dir.join("destination.redb");
    let episode_id = Uuid::new_v4();
    let pattern_id = Uuid::new_v4();

    {
        let destination = redb(&store).await;
        destination
            .store_episode(&episode(episode_id, "destination copy"))
            .await
            .expect("seed destination episode");
        destination
            .store_pattern(&approach_pattern(pattern_id, "destination approach"))
            .await
            .expect("seed destination pattern");
    }

    let (archive, backup_id) = write_archive(
        &dir,
        vec![episode(episode_id, "archive copy")],
        vec![approach_pattern(pattern_id, "archive approach")],
    );

    // Without `--force` both records are conflicts, so both are kept.
    {
        let destination = redb(&store).await;
        let kept = restore(&attached(&destination), &archive, &backup_id, false, false)
            .await
            .expect("restore without force");
        assert_eq!(
            (kept.episodes_planned, kept.episodes_skipped),
            (0, 1),
            "the conflicting episode is skipped"
        );
        assert_eq!(
            (kept.patterns_planned, kept.patterns_skipped),
            (0, 1),
            "the conflicting pattern is skipped too"
        );
        assert_eq!(
            (kept.episodes_restored, kept.patterns_restored),
            (0, 0),
            "a skipped record is not written"
        );
        assert!(kept.errors.is_empty(), "unexpected: {:?}", kept.errors);
    }

    assert_eq!(
        contents(&store, episode_id, pattern_id).await,
        (
            "destination copy".to_string(),
            "destination approach".to_string()
        ),
        "both originals survive a restore that was not forced"
    );

    // `--force` plans both conflicts for real and replaces them.
    {
        let destination = redb(&store).await;
        let forced = restore(&attached(&destination), &archive, &backup_id, true, false)
            .await
            .expect("forced restore");
        assert_eq!(
            (forced.episodes_planned, forced.episodes_skipped),
            (1, 0),
            "the episode is planned under --force"
        );
        assert_eq!(
            (forced.patterns_planned, forced.patterns_skipped),
            (1, 0),
            "the pattern is planned under --force"
        );
        assert_eq!((forced.episodes_restored, forced.patterns_restored), (1, 1));
        assert!(forced.errors.is_empty(), "unexpected: {:?}", forced.errors);
    }

    assert_eq!(
        contents(&store, episode_id, pattern_id).await,
        ("archive copy".to_string(), "archive approach".to_string()),
        "both records change under --force"
    );
}

/// Acceptance: durable data over an empty cache, every preview mode writes
/// nothing — no import, no `reconcile_episode`, no cache backfill.
#[tokio::test]
async fn a_preview_over_a_durable_hit_writes_nothing_into_the_cache() {
    let dir = scratch("backup-restore-plan");
    let episode_id = Uuid::new_v4();
    let pattern_id = Uuid::new_v4();
    // The archive offers records the durable store already holds; the cache is
    // empty, which is exactly the read path that used to backfill it.
    let (archive, backup_id) = write_archive(
        &dir,
        vec![episode(episode_id, "durable copy")],
        vec![approach_pattern(pattern_id, "durable approach")],
    );

    let durable = Arc::new(Stub::new(Behaviour::Empty).holding(vec![episode_id], vec![pattern_id]));
    let cache = Arc::new(Stub::new(Behaviour::Empty));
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
        (durable.episode_writes(), durable.pattern_writes()),
        (0, 0),
        "no preview may write to the durable backend"
    );
    assert_eq!(
        (cache.episode_writes(), cache.pattern_writes()),
        (0, 0),
        "no preview may backfill the cache from a durable hit"
    );
    assert_eq!(
        (durable.episode_reads(), durable.pattern_reads()),
        (3, 3),
        "each of the three previews resolved both records in the durable backend"
    );
    assert_eq!(
        (cache.episode_reads(), cache.pattern_reads()),
        (0, 0),
        "the empty cache is not consulted once the durable backend answers"
    );
}

/// Acceptance: a read failure on the last record aborts the restore, and the
/// records planned before it are not written.
#[tokio::test]
async fn a_failed_preflight_read_aborts_before_the_first_write() {
    let dir = scratch("backup-restore-plan");
    let first = Uuid::new_v4();
    let last = Uuid::new_v4();
    let (archive, backup_id) = write_archive(
        &dir,
        vec![episode(first, "writable"), episode(last, "unreadable")],
        vec![pattern(Vec::new())],
    );
    let stub = Arc::new(Stub::new(Behaviour::Empty).unable_to_read_episode(last));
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
    .expect_err("an undecided read must not authorize a write");
    let message = format!("{error:#}");
    assert!(
        message.contains("could not read episode") && message.contains(&last.to_string()),
        "the failure names the record: {message}"
    );
    assert_eq!(
        (stub.episode_writes(), stub.pattern_writes()),
        (0, 0),
        "the earlier record was planned, so this pins that planning wrote nothing"
    );
    assert_eq!(
        stub.episode_reads(),
        2,
        "the first record was resolved before the second one failed"
    );
}

/// Acceptance: an aliased backend handle is one destination, not two.
#[tokio::test]
async fn an_aliased_destination_receives_one_write_per_planned_record() {
    let dir = scratch("backup-restore-plan");
    let (archive, backup_id) = write_archive(&dir, vec![record()], vec![pattern(Vec::new())]);
    let stub = Arc::new(Stub::new(Behaviour::Empty));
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
        (stub.episode_writes(), stub.pattern_writes()),
        (1, 1),
        "the same handle in both slots is written through once"
    );
}

/// The dedupe must not drop a genuinely separate backend.
#[tokio::test]
async fn a_two_handle_destination_receives_each_record_once_per_backend() {
    let dir = scratch("backup-restore-plan");
    let (archive, backup_id) = write_archive(&dir, vec![record()], vec![pattern(Vec::new())]);
    let durable = Arc::new(Stub::new(Behaviour::Empty));
    let cache = Arc::new(Stub::new(Behaviour::Empty));
    let memory = memory_over(Arc::clone(&durable), Arc::clone(&cache));

    let restored = restore(&memory, &archive, &backup_id, false, false)
        .await
        .expect("restore");
    assert_eq!(
        (restored.episodes_restored, restored.patterns_restored),
        (1, 1)
    );
    assert_eq!(
        (durable.episode_writes(), durable.pattern_writes()),
        (1, 1),
        "the durable backend is written"
    );
    assert_eq!(
        (cache.episode_writes(), cache.pattern_writes()),
        (1, 1),
        "the cache backend is written"
    );
}

/// Requirement: one plan, reported by the preview and then executed.
#[tokio::test]
async fn the_preview_and_the_run_report_the_same_plan() {
    let dir = scratch("backup-restore-plan");
    let held_episode = Uuid::new_v4();
    let held_pattern = Uuid::new_v4();
    let fresh = Uuid::new_v4();
    let (archive, backup_id) = write_archive(
        &dir,
        vec![
            episode(held_episode, "already here"),
            episode(fresh, "new arrival"),
        ],
        vec![approach_pattern(held_pattern, "already here")],
    );
    let stub =
        Arc::new(Stub::new(Behaviour::Empty).holding(vec![held_episode], vec![held_pattern]));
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
        (stub.episode_writes(), stub.pattern_writes()),
        (1, 0),
        "the preview wrote nothing and the run wrote the missing episode once"
    );
}
