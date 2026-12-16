//! Tests for the backup planning steps and their report surfaces.

use std::path::PathBuf;

use do_memory_core::{MemoryConfig, SelfLearningMemory, StorageBackend, TaskContext, TaskType};
use uuid::Uuid;

use super::commands::{plan_create, plan_restore, restore_backup};
use super::types::*;
use crate::config::Config;
use crate::output::OutputFormat;

fn memory() -> SelfLearningMemory {
    SelfLearningMemory::with_config(MemoryConfig {
        quality_threshold: 0.0,
        batch_config: None,
        ..MemoryConfig::default()
    })
}

/// A memory with a real backend: an export reads the store, so a create test
/// without one has nothing to export and would only exercise the error.
async fn attached() -> SelfLearningMemory {
    use std::sync::Arc;

    let storage = Arc::new(
        do_memory_storage_redb::RedbStorage::new(&scratch().join("memory.redb"))
            .await
            .expect("redb storage"),
    );
    let backend = storage as Arc<dyn StorageBackend>;
    SelfLearningMemory::with_storage(
        MemoryConfig {
            quality_threshold: 0.0,
            batch_config: None,
            ..MemoryConfig::default()
        },
        Arc::clone(&backend),
        Arc::clone(&backend),
    )
}

/// A private scratch directory inside the build tree.
///
/// `memory-cli` has no `tempfile` dev-dependency, and the process-wide temp
/// directory is the wrong place for fixtures: the build tree is already
/// git-ignored and unique per checkout.
fn scratch() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("target")
        .join("backup-test-scratch")
        .join(Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

#[tokio::test]
async fn a_preview_writes_no_archive_and_creates_no_parent_directory() {
    let memory = attached().await;
    let dir = scratch();
    let path = dir.join("nested/backup.json");

    let preview = plan_create(
        &memory,
        &Config::default(),
        path.clone(),
        BackupFormat::Json,
        false,
        true,
    )
    .await
    .expect("preview");
    assert!(preview.dry_run);
    assert!(!path.exists(), "a preview must not write the archive");
    assert!(
        !path.parent().expect("parent").exists(),
        "a preview must not create the parent directory"
    );

    let written = plan_create(
        &memory,
        &Config::default(),
        path.clone(),
        BackupFormat::Json,
        false,
        false,
    )
    .await
    .expect("export");
    assert!(!written.dry_run);
    assert!(path.is_file(), "a real export writes the archive");
}

#[tokio::test]
async fn a_conflicting_episode_is_preserved_without_force() {
    // A conflict is a record the *destination backend* already holds, so the
    // test needs a real one: a memory with no storage can never conflict.
    let store = scratch().join("destination.redb");
    let backend: std::sync::Arc<dyn StorageBackend> = std::sync::Arc::new(
        do_memory_storage_redb::RedbStorage::new(&store)
            .await
            .expect("redb storage"),
    );
    let destination = SelfLearningMemory::with_storage(
        MemoryConfig {
            quality_threshold: 0.0,
            batch_config: None,
            ..MemoryConfig::default()
        },
        std::sync::Arc::clone(&backend),
        std::sync::Arc::clone(&backend),
    );

    let seed = memory();
    let id = seed
        .start_episode(
            "seed".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;
    let episode = seed.get_episode(id).await.expect("seed episode");
    backend
        .store_episode(&episode)
        .await
        .expect("seed the destination");
    let dir = scratch();
    let archive = dir.join("backup.json");
    std::fs::write(
        &archive,
        serde_json::json!({ "episodes": [episode] }).to_string(),
    )
    .expect("write archive");

    let kept = plan_restore(
        &destination,
        &Config::default(),
        archive.clone(),
        "backup".to_string(),
        false,
        false,
    )
    .await
    .expect("restore without force");
    assert_eq!(
        (
            kept.episodes_skipped,
            kept.episodes_planned,
            kept.episodes_restored
        ),
        (1, 0, 0),
        "a conflict is preserved by default"
    );

    let forced = plan_restore(
        &destination,
        &Config::default(),
        archive,
        "backup".to_string(),
        true,
        false,
    )
    .await
    .expect("forced restore");
    assert_eq!(
        (forced.episodes_skipped, forced.episodes_planned),
        (0, 1),
        "--force replaces the conflicting record"
    );
    assert_eq!(forced.episodes_restored, 1, "and counts the write");
}

#[tokio::test]
async fn a_preview_reports_but_does_not_import() {
    let memory = memory();
    let dir = scratch();
    let archive = dir.join("empty.json");
    std::fs::write(&archive, serde_json::json!({ "episodes": [] }).to_string())
        .expect("write archive");

    let preview = plan_restore(
        &memory,
        &Config::default(),
        archive,
        "backup".to_string(),
        false,
        true,
    )
    .await
    .expect("preview");
    assert!(preview.dry_run);
    assert_eq!(preview.episodes_restored, 0, "a preview imports nothing");
}

#[tokio::test]
async fn an_archive_without_episodes_fails_before_writing() {
    let memory = memory();
    let dir = scratch();
    let archive = dir.join("malformed.json");
    std::fs::write(&archive, r#"{"patterns": []}"#).expect("write archive");

    let error = plan_restore(
        &memory,
        &Config::default(),
        archive,
        "backup".to_string(),
        false,
        false,
    )
    .await
    .expect_err("an archive without episodes is rejected");
    assert!(
        error.to_string().contains("episodes"),
        "unexpected error: {error}"
    );
}
#[tokio::test]
async fn an_invalid_episode_record_fails_before_any_write() {
    let memory = memory();
    let dir = scratch();
    let archive = dir.join("bad-record.json");
    std::fs::write(
        &archive,
        r#"{"episodes": [{"task_description": "no id, no type"}]}"#,
    )
    .expect("write archive");

    let error = plan_restore(
        &memory,
        &Config::default(),
        archive,
        "backup".to_string(),
        false,
        false,
    )
    .await
    .expect_err("an invalid record is rejected");
    assert!(
        error.to_string().contains("invalid episode record"),
        "unexpected error: {error}"
    );
}

#[tokio::test]
async fn restore_backup_reports_a_preview_without_importing() {
    let memory = memory();
    let dir = scratch();
    let archive = dir.join("preview.json");
    std::fs::write(&archive, serde_json::json!({ "episodes": [] }).to_string())
        .expect("write archive");

    restore_backup(
        &memory,
        &Config::default(),
        OutputFormat::Json,
        archive,
        "backup".to_string(),
        false,
        true,
    )
    .await
    .expect("preview");
}

/// A restore must write through to the attached backend and count the record.
///
/// The counter is what the CLI reports, so a restore that silently stores
/// nothing has to fail here rather than print a successful summary.
#[cfg(feature = "redb")]
#[tokio::test]
async fn a_restore_writes_the_episode_to_the_attached_backend() {
    let dir = scratch();
    let storage = std::sync::Arc::new(
        do_memory_storage_redb::RedbStorage::new(&dir.join("memory.redb"))
            .await
            .expect("redb storage"),
    );
    let backend = storage as std::sync::Arc<dyn StorageBackend>;
    let attached = SelfLearningMemory::with_storage(
        MemoryConfig {
            quality_threshold: 0.0,
            batch_config: None,
            ..MemoryConfig::default()
        },
        std::sync::Arc::clone(&backend),
        std::sync::Arc::clone(&backend),
    );

    let seed = memory();
    let id = seed
        .start_episode(
            "restore me".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;
    let episode = seed.get_episode(id).await.expect("seed episode");
    let archive = dir.join("with-episode.json");
    std::fs::write(
        &archive,
        serde_json::json!({ "episodes": [episode] }).to_string(),
    )
    .expect("write archive");

    let restored = plan_restore(
        &attached,
        &Config::default(),
        archive,
        "backup".to_string(),
        false,
        false,
    )
    .await
    .expect("restore");
    assert_eq!(restored.episodes_restored, 1, "the restore must be counted");
    assert!(
        restored.errors.is_empty(),
        "unexpected errors: {:?}",
        restored.errors
    );
    attached
        .get_episode(id)
        .await
        .expect("the episode is readable from the backend");
}
