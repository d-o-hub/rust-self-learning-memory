//! Restore-plan tests against a real store: what a restore decides before it
//! writes anything.
//!
//! The fixtures here are shared with [`super::tests_restore_plan`], which pins
//! the same decisions against the scripted backend double. This file keeps the
//! end-to-end case: seed different contents under matching episode and pattern
//! IDs, restore, then reopen redb and check what actually reached disk.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use do_memory_core::{
    Episode, MemoryConfig, Pattern, PatternEffectiveness, SelfLearningMemory, StorageBackend,
    TaskContext, TaskType,
};
use uuid::Uuid;

use super::archive::Archive;
use super::commands::plan_restore;
use super::tests_backend_stub::scratch;
use super::types::{BackupFormat, RestoreResult};
use crate::config::Config;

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
pub(super) fn write_archive(
    dir: &Path,
    episodes: Vec<Episode>,
    patterns: Vec<Pattern>,
) -> (PathBuf, String) {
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

/// The episode `id` names, with a task description the assertions can read.
pub(super) fn named_episode(id: Uuid, task: &str) -> Episode {
    let mut episode = Episode::new(task.to_string(), TaskContext::default(), TaskType::Testing);
    episode.episode_id = id;
    episode
}

/// The pattern `id` names, with an approach the assertions can read.
pub(super) fn approach_pattern(id: Uuid, approach: &str) -> Pattern {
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

/// Restore (or preview) `archive` into `memory`, as the command would.
pub(super) async fn restore(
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
    let dir = scratch();
    let store = dir.join("destination.redb");
    let episode_id = Uuid::new_v4();
    let pattern_id = Uuid::new_v4();

    {
        let destination = redb(&store).await;
        destination
            .store_episode(&named_episode(episode_id, "destination copy"))
            .await
            .expect("seed destination episode");
        destination
            .store_pattern(&approach_pattern(pattern_id, "destination approach"))
            .await
            .expect("seed destination pattern");
    }

    let (archive, backup_id) = write_archive(
        &dir,
        vec![named_episode(episode_id, "archive copy")],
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
