#![allow(unsafe_code)]

use super::*;
use do_memory_core::{TaskContext, TaskType};
use serial_test::serial;
use tempfile::tempdir;

struct LocalDatabaseUrlGuard {
    original: Option<String>,
}

impl LocalDatabaseUrlGuard {
    fn set_invalid() -> Self {
        let original = std::env::var("LOCAL_DATABASE_URL").ok();
        unsafe {
            std::env::set_var("LOCAL_DATABASE_URL", "invalid://redb-only-test");
        }
        Self { original }
    }
}

impl Drop for LocalDatabaseUrlGuard {
    fn drop(&mut self) {
        unsafe {
            if let Some(value) = &self.original {
                std::env::set_var("LOCAL_DATABASE_URL", value);
            } else {
                std::env::remove_var("LOCAL_DATABASE_URL");
            }
        }
    }
}

#[cfg(feature = "redb")]
#[tokio::test]
#[serial]
async fn redb_only_storage_reports_redb_backends() {
    let _guard = LocalDatabaseUrlGuard::set_invalid();
    let tmp = tempdir().expect("failed to create tempdir");
    let redb_path = tmp.path().join("memory.redb");

    let mut config = Config::default();
    config.database.turso_url = None;
    config.database.turso_token = None;
    config.database.redb_path = Some(redb_path.display().to_string());

    let storage = initialize_storage(&config)
        .await
        .expect("failed to initialize redb-only storage");

    assert!(matches!(
        storage.storage_info.primary_storage,
        StorageType::Redb
    ));
    assert!(matches!(
        storage.storage_info.cache_storage,
        StorageType::Redb
    ));
    assert!(storage.memory.has_turso_storage());
    assert!(storage.memory.has_cache_storage());
}

#[cfg(feature = "redb")]
#[tokio::test]
#[serial]
async fn redb_only_storage_persists_across_reinitialization() {
    let _guard = LocalDatabaseUrlGuard::set_invalid();
    let tmp = tempdir().expect("failed to create tempdir");
    let redb_path = tmp.path().join("persist.redb");

    let mut config = Config::default();
    config.database.turso_url = None;
    config.database.turso_token = None;
    config.database.redb_path = Some(redb_path.display().to_string());

    let episode_id = {
        let storage = initialize_storage(&config)
            .await
            .expect("failed to initialize first memory instance");
        let id = storage
            .memory
            .start_episode(
                "persist me".to_string(),
                TaskContext::default(),
                TaskType::Testing,
            )
            .await;
        drop(storage);
        id
    };

    let storage = initialize_storage(&config)
        .await
        .expect("failed to initialize second memory instance");
    let episode = storage
        .memory
        .get_episode(episode_id)
        .await
        .expect("expected episode to persist in redb storage");

    assert_eq!(episode.task_description, "persist me");
}

#[test]
fn test_extract_db_path_from_file_url() {
    assert_eq!(super::extract_db_path("file:/tmp/test.db"), "/tmp/test.db");
}

#[test]
fn test_extract_db_path_plain_path() {
    assert_eq!(super::extract_db_path("/tmp/test.db"), "/tmp/test.db");
}

#[test]
fn test_create_memory_config_defaults() {
    let config = Config::default();
    let mc = super::create_memory_config(&config);
    // Should not panic and produce a valid MemoryConfig
    assert!(mc.enable_summarization);
    assert!(mc.enable_spatiotemporal_indexing);
}

#[test]
fn test_storage_type_debug() {
    // Cover Debug impl for StorageType
    assert_eq!(format!("{:?}", StorageType::Turso), "Turso");
    assert_eq!(format!("{:?}", StorageType::Memory), "Memory");
    assert_eq!(format!("{:?}", StorageType::Redb), "Redb");
    assert_eq!(format!("{:?}", StorageType::None), "None");
}

#[test]
fn test_storage_type_clone() {
    // Cover Clone impl for StorageType
    let s = StorageType::LocalSqlite;
    let s2 = s.clone();
    assert!(matches!(s2, StorageType::LocalSqlite));
}

#[tokio::test]
#[serial]
async fn memory_only_fallback_when_no_storage_configured() {
    let _guard = LocalDatabaseUrlGuard::set_invalid();
    let mut config = Config::default();
    config.database.turso_url = None;
    config.database.turso_token = None;
    config.database.redb_path = None;

    let storage = initialize_storage(&config)
        .await
        .expect("should fall back to memory storage");

    assert!(matches!(
        storage.storage_info.primary_storage,
        StorageType::Memory
    ));
}

/// Issue #1329: with the `turso` feature but no `redb` feature, the
/// constructor used to drop the initialized Turso handle and silently build a
/// process-local memory instance while reporting Turso as primary.
#[cfg(all(feature = "turso", not(feature = "redb")))]
#[tokio::test]
#[serial]
async fn turso_only_build_persists_episodes_across_reinitialization() {
    let _guard = LocalDatabaseUrlGuard::set_invalid();
    let tmp = tempdir().expect("failed to create tempdir");
    let db_path = tmp.path().join("memory.db");

    let mut config = Config::default();
    config.database.turso_url = None;
    config.database.turso_token = None;
    config.database.storage_mode = Some("local".to_string());
    config.database.db_path = Some(db_path.display().to_string());
    config.database.redb_path = None;

    let storage = initialize_storage(&config)
        .await
        .expect("Turso-only storage should initialize");
    assert!(matches!(
        storage.storage_info.primary_storage,
        StorageType::Turso
    ));
    assert!(
        storage.memory.has_turso_storage(),
        "the initialized durable handle must stay attached"
    );

    let episode_id = storage
        .memory
        .start_episode(
            "turso-only persistence".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;
    storage
        .memory
        .complete_episode(
            episode_id,
            do_memory_core::TaskOutcome::Success {
                verdict: "ok".to_string(),
                artifacts: Vec::new(),
            },
        )
        .await
        .expect("completing the episode should persist it");
    drop(storage);

    let reopened = initialize_storage(&config)
        .await
        .expect("second initialization should succeed");
    let episode = reopened
        .memory
        .get_episode(episode_id)
        .await
        .expect("the episode must survive a new process");
    assert_eq!(episode.task_description, "turso-only persistence");
}

#[tokio::test]
#[serial]
async fn explicit_local_mode_fails_when_database_paths_are_directories() {
    let _guard = LocalDatabaseUrlGuard::set_invalid();
    let tmp = tempdir().expect("failed to create tempdir");
    // A directory cannot be opened as either a SQLite database or a redb file.
    let directory = tmp.path().display().to_string();

    let mut config = Config::default();
    config.database.turso_url = None;
    config.database.turso_token = None;
    config.database.storage_mode = Some("local".to_string());
    config.database.db_path = Some(directory.clone());
    config.database.redb_path = Some(directory.clone());

    let error = initialize_storage(&config)
        .await
        .err()
        .expect("explicit local mode must not acknowledge a write it cannot persist");

    let message = format!("{error:#}");
    assert!(
        message.contains(&directory),
        "error should name the requested path: {message}"
    );
}

#[tokio::test]
#[serial]
async fn automatic_mode_still_falls_back_when_redb_path_cannot_be_opened() {
    let _guard = LocalDatabaseUrlGuard::set_invalid();
    let tmp = tempdir().expect("failed to create tempdir");
    let directory = tmp.path().display().to_string();

    let mut config = Config::default();
    config.database.turso_url = None;
    config.database.turso_token = None;
    config.database.storage_mode = None;
    config.database.redb_path = Some(directory);

    let storage = initialize_storage(&config)
        .await
        .expect("automatic selection keeps its in-memory fallback");

    assert!(matches!(
        storage.storage_info.primary_storage,
        StorageType::Memory
    ));
}

#[cfg(feature = "turso")]
#[tokio::test]
#[serial]
async fn explicit_remote_mode_without_url_fails() {
    let _guard = LocalDatabaseUrlGuard::set_invalid();
    let mut config = Config::default();
    config.database.turso_url = None;
    config.database.turso_token = None;
    config.database.storage_mode = Some("remote".to_string());

    let error = initialize_storage(&config)
        .await
        .err()
        .expect("explicit remote mode without a URL must fail");

    assert!(
        format!("{error:#}").contains("remote"),
        "error should explain the missing remote configuration: {error:#}"
    );
}

#[cfg(not(feature = "turso"))]
#[tokio::test]
#[serial]
async fn explicit_local_mode_without_any_backend_fails() {
    let _guard = LocalDatabaseUrlGuard::set_invalid();
    let mut config = Config::default();
    config.database.turso_url = None;
    config.database.turso_token = None;
    config.database.storage_mode = Some("local".to_string());
    config.database.redb_path = None;

    let error = initialize_storage(&config)
        .await
        .err()
        .expect("explicit local mode with no backend must fail");

    assert!(
        format!("{error:#}").contains("no usable backend"),
        "unexpected error: {error:#}"
    );
}

#[cfg(all(feature = "redb", not(feature = "turso")))]
#[tokio::test]
#[serial]
async fn explicit_local_mode_fails_when_redb_parent_is_a_file() {
    let _guard = LocalDatabaseUrlGuard::set_invalid();
    let tmp = tempdir().expect("failed to create tempdir");
    let parent_file = tmp.path().join("not-a-directory");
    std::fs::write(&parent_file, b"x").expect("failed to create the parent file");
    let redb_path = parent_file.join("cache.redb");

    let mut config = Config::default();
    config.database.turso_url = None;
    config.database.turso_token = None;
    config.database.storage_mode = Some("local".to_string());
    config.database.redb_path = Some(redb_path.display().to_string());

    let error = initialize_storage(&config)
        .await
        .err()
        .expect("explicit local mode must fail when redb cannot create its directory");

    assert!(
        format!("{error:#}").contains("redb"),
        "error should name the backend: {error:#}"
    );
}
