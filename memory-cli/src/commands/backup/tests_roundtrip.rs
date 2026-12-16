//! Archive round-trip and identity tests for `memory-cli backup`.
//!
//! These exercise the contract the commands advertise: a page of records past
//! the query window, an episode older than a year, learned patterns with their
//! evidence, both encodings, gzip, legacy files, and the directory + ID form
//! that `list`, `verify` and `restore` share.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use do_memory_core::patterns::Pattern;
use do_memory_core::{
    MemoryConfig, PatternEffectiveness, SelfLearningMemory, StorageBackend, TaskContext, TaskType,
};
use uuid::Uuid;

use super::commands::{collect_backups, plan_create, plan_restore, verify_backup};
use super::types::{BackupFormat, RestoreResult};
use crate::config::Config;
use crate::output::OutputFormat;

fn config() -> MemoryConfig {
    MemoryConfig {
        quality_threshold: 0.0,
        batch_config: None,
        ..MemoryConfig::default()
    }
}

fn scratch() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("target")
        .join("backup-archive-scratch")
        .join(Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

fn blank() -> SelfLearningMemory {
    SelfLearningMemory::with_config(config())
}

async fn redb(dir: &Path, name: &str) -> Arc<dyn StorageBackend> {
    let storage = do_memory_storage_redb::RedbStorage::new(&dir.join(name))
        .await
        .expect("redb storage");
    Arc::new(storage)
}

fn attached(backend: &Arc<dyn StorageBackend>) -> SelfLearningMemory {
    SelfLearningMemory::with_storage(config(), Arc::clone(backend), Arc::clone(backend))
}

async fn seed(blank: &SelfLearningMemory, task: &str) -> do_memory_core::Episode {
    let id = blank
        .start_episode(task.to_string(), TaskContext::default(), TaskType::Testing)
        .await;
    blank.get_episode(id).await.expect("seeded episode")
}

/// More records than the query window, one older than a year, plus a pattern
/// whose evidence names an episode.
#[tokio::test]
async fn a_full_archive_round_trips_every_record() {
    let dir = scratch();
    let source = redb(&dir, "source.redb").await;
    let blank = blank();
    let mut episodes = Vec::new();
    for index in 0..1_005 {
        let mut episode = seed(&blank, &format!("task {index}")).await;
        if index == 0 {
            episode.start_time = chrono::Utc::now() - chrono::Duration::days(400);
        }
        episodes.push(episode);
    }
    source
        .store_episodes_batch(&episodes)
        .await
        .expect("seed episodes");
    let mut sorted_seed: Vec<Uuid> = episodes.iter().map(|episode| episode.episode_id).collect();
    sorted_seed.sort_unstable();

    let pattern = Pattern::ContextPattern {
        id: Uuid::new_v4(),
        context_features: vec!["rust".to_string(), "backup".to_string()],
        recommended_approach: "page through the store".to_string(),
        evidence: vec![episodes[0].episode_id],
        success_rate: 0.75,
        effectiveness: PatternEffectiveness::default(),
    };
    source.store_pattern(&pattern).await.expect("seed pattern");

    let memory = attached(&source);
    let created = plan_create(
        &memory,
        &Config::default(),
        dir.clone(),
        BackupFormat::Json,
        false,
        false,
    )
    .await
    .expect("export");
    assert_eq!(created.episodes_count, 1_005, "every episode is exported");
    assert_eq!(created.patterns_count, 1, "learned patterns are exported");

    let destination_store = redb(&dir, "destination.redb").await;
    let destination = attached(&destination_store);
    let restored = plan_restore(
        &destination,
        &Config::default(),
        dir.clone(),
        created.backup_id.clone(),
        false,
        false,
    )
    .await
    .expect("restore");
    assert_eq!(restored.episodes_restored, 1_005);
    assert_eq!(restored.patterns_restored, 1);
    assert!(restored.errors.is_empty(), "errors: {:?}", restored.errors);

    let restored_episodes = super::export::episodes(&destination_store)
        .await
        .expect("read restored episodes");
    let mut sorted_restored: Vec<Uuid> = restored_episodes
        .iter()
        .map(|episode| episode.episode_id)
        .collect();
    sorted_restored.sort_unstable();
    assert_eq!(sorted_restored, sorted_seed, "sorted episode IDs match");

    let original = destination
        .get_episode(episodes[0].episode_id)
        .await
        .expect("old episode survives the round trip");
    assert_eq!(original.task_description, episodes[0].task_description);
    assert_eq!(original.start_time, episodes[0].start_time);

    let restored_patterns = destination_store
        .get_all_patterns()
        .await
        .expect("read restored patterns");
    assert_eq!(restored_patterns.len(), 1);
    assert_eq!(
        restored_patterns[0].id(),
        pattern.id(),
        "the pattern keeps its identity"
    );
    match &restored_patterns[0] {
        Pattern::ContextPattern {
            evidence,
            success_rate,
            recommended_approach,
            ..
        } => {
            assert_eq!(evidence, &vec![episodes[0].episode_id], "links survive");
            assert_eq!(*success_rate, 0.75, "the payload survives");
            assert_eq!(recommended_approach, "page through the store");
        }
        other => panic!("unexpected pattern variant: {other:?}"),
    }
}

#[tokio::test]
async fn jsonl_and_gzip_archives_restore() {
    let dir = scratch();
    let source = redb(&dir, "source.redb").await;
    let blank = blank();
    let episode = seed(&blank, "gzip me").await;
    source.store_episode(&episode).await.expect("seed episode");

    let memory = attached(&source);
    for (format, compressed) in [
        (BackupFormat::Jsonl, false),
        (BackupFormat::Json, true),
        (BackupFormat::Jsonl, true),
    ] {
        let created = plan_create(
            &memory,
            &Config::default(),
            dir.clone(),
            format,
            compressed,
            false,
        )
        .await
        .expect("export");
        assert_eq!(created.compressed, compressed, "{format:?} compression");
        assert_eq!(created.episodes_count, 1);
        if compressed {
            assert!(created.path.ends_with(".gz"), "path: {}", created.path);
        }

        let destination_store = redb(&dir, &format!("dest-{format:?}-{compressed}.redb")).await;
        let destination = attached(&destination_store);
        let restored: RestoreResult = plan_restore(
            &destination,
            &Config::default(),
            dir.clone(),
            created.backup_id.clone(),
            false,
            false,
        )
        .await
        .expect("restore");
        assert_eq!(restored.episodes_restored, 1, "{format:?} {compressed}");
    }
}

#[tokio::test]
async fn a_legacy_json_archive_is_readable_and_reported() {
    let dir = scratch();
    let blank = blank();
    let episode = seed(&blank, "legacy").await;
    let archive = dir.join("backup_legacy.json");
    std::fs::write(
        &archive,
        serde_json::json!({ "episodes": [episode] }).to_string(),
    )
    .expect("write legacy archive");

    let destination_store = redb(&dir, "legacy-dest.redb").await;
    let destination = attached(&destination_store);
    let restored = plan_restore(
        &destination,
        &Config::default(),
        archive,
        "legacy".to_string(),
        false,
        false,
    )
    .await
    .expect("legacy archives still restore");
    assert_eq!(restored.episodes_restored, 1);

    let (backups, _) = collect_backups(&dir).await.expect("list");
    let legacy = backups
        .iter()
        .find(|backup| backup.id == "legacy")
        .expect("legacy archive is listed");
    assert_eq!(legacy.episodes_count, 1, "list reports its real contents");
}

#[tokio::test]
async fn directory_and_id_resolution_agrees_across_commands() {
    let dir = scratch();
    let source = redb(&dir, "source.redb").await;
    let blank = blank();
    source
        .store_episode(&seed(&blank, "resolve me").await)
        .await
        .expect("seed episode");
    let memory = attached(&source);

    let created = plan_create(
        &memory,
        &Config::default(),
        dir.clone(),
        BackupFormat::Json,
        false,
        false,
    )
    .await
    .expect("export");

    let (backups, _) = collect_backups(&dir).await.expect("list");
    let listed = backups
        .iter()
        .find(|backup| backup.id == created.backup_id)
        .expect("create then list agree on the ID");
    assert_eq!(listed.episodes_count, 1);
    assert_eq!(listed.format, "json");
    assert_eq!(listed.timestamp.len(), "2026-12-05 12:00".len());

    verify_backup(
        &memory,
        &Config::default(),
        OutputFormat::Json,
        dir.clone(),
        created.backup_id.clone(),
    )
    .await
    .expect("create then verify agree");

    let destination_store = redb(&dir, "dest.redb").await;
    let destination = attached(&destination_store);
    plan_restore(
        &destination,
        &Config::default(),
        dir,
        created.backup_id,
        false,
        false,
    )
    .await
    .expect("create then restore agree");
}

#[tokio::test]
async fn identity_errors_name_the_available_backups() {
    let dir = scratch();
    let source = redb(&dir, "source.redb").await;
    let blank = blank();
    source
        .store_episode(&seed(&blank, "identity").await)
        .await
        .expect("seed episode");
    let memory = attached(&source);
    let created = plan_create(
        &memory,
        &Config::default(),
        dir.clone(),
        BackupFormat::Json,
        false,
        false,
    )
    .await
    .expect("export");

    let unknown = plan_restore(
        &memory,
        &Config::default(),
        dir.clone(),
        Uuid::new_v4().to_string(),
        false,
        false,
    )
    .await
    .expect_err("an unknown ID is an error");
    assert!(
        unknown.to_string().contains(&created.backup_id),
        "the error lists what is available: {unknown}"
    );

    let file = PathBuf::from(&created.path);
    let mismatched = plan_restore(
        &memory,
        &Config::default(),
        file,
        Uuid::new_v4().to_string(),
        false,
        false,
    )
    .await
    .expect_err("a mismatched ID on a direct file is an error");
    assert!(
        mismatched.to_string().contains("holds backup"),
        "unexpected error: {mismatched}"
    );
}

#[tokio::test]
async fn verify_rejects_unusable_archives_and_accepts_an_empty_one() {
    let dir = scratch();
    let memory = blank();

    let malformed = dir.join("malformed.json");
    std::fs::write(&malformed, "{ not json").expect("write malformed");
    verify_backup(
        &memory,
        &Config::default(),
        OutputFormat::Json,
        malformed,
        "anything".to_string(),
    )
    .await
    .expect_err("malformed JSON is invalid");

    let unrelated = dir.join("notes.txt");
    std::fs::write(&unrelated, "shopping list").expect("write unrelated");
    verify_backup(
        &memory,
        &Config::default(),
        OutputFormat::Json,
        dir.clone(),
        "anything".to_string(),
    )
    .await
    .expect_err("a directory of unrelated files has no such backup");

    let empty = dir.join("empty.json");
    let empty_archive = super::archive::Archive::new(
        Uuid::new_v4(),
        BackupFormat::Json,
        false,
        Vec::new(),
        Vec::new(),
    );
    std::fs::write(
        &empty,
        empty_archive.encode(BackupFormat::Json, false).unwrap(),
    )
    .expect("write empty archive");
    verify_backup(
        &memory,
        &Config::default(),
        OutputFormat::Json,
        empty,
        empty_archive.header.as_ref().unwrap().backup_id.to_string(),
    )
    .await
    .expect("a genuine empty archive is valid");
}

#[tokio::test]
async fn a_failed_export_preserves_an_existing_archive() {
    let dir = scratch();
    let source = redb(&dir, "source.redb").await;
    let blank = blank();
    source
        .store_episode(&seed(&blank, "keep me").await)
        .await
        .expect("seed episode");
    let memory = attached(&source);

    let good = dir.join("good.json");
    std::fs::write(&good, "precious").expect("write existing archive");

    // The parent of the requested path is a file, so the export cannot stage.
    let blocked = dir.join("blocked").join("nested").join("archive.json");
    std::fs::write(dir.join("blocked"), "not a directory").expect("write blocker");
    plan_create(
        &memory,
        &Config::default(),
        blocked,
        BackupFormat::Json,
        false,
        false,
    )
    .await
    .expect_err("the export cannot proceed");

    assert_eq!(
        std::fs::read_to_string(&good).expect("existing archive survives"),
        "precious"
    );
}

#[tokio::test]
async fn an_empty_store_round_trips_through_create_verify_and_restore() {
    // The issue's symptom: `backup create` on an empty store wrote a header-only
    // JSONL archive that `verify` and `restore` then refused (issue #1383).
    for format in [BackupFormat::Json, BackupFormat::Jsonl] {
        let dir = scratch();
        let backend = redb(&dir, "empty.redb").await;
        let memory = attached(&backend);

        let created = plan_create(
            &memory,
            &Config::default(),
            dir.clone(),
            format,
            false,
            false,
        )
        .await
        .expect("create from an empty store");
        assert_eq!(created.episodes_count, 0);
        assert_eq!(created.patterns_count, 0);

        verify_backup(
            &memory,
            &Config::default(),
            OutputFormat::Json,
            dir.clone(),
            created.backup_id.clone(),
        )
        .await
        .expect("an empty archive verifies");

        let restored = plan_restore(
            &memory,
            &Config::default(),
            dir,
            created.backup_id,
            false,
            false,
        )
        .await
        .expect("an empty archive restores");
        assert_eq!(restored.episodes_planned, 0);
        assert_eq!(restored.episodes_restored, 0);
    }
}
