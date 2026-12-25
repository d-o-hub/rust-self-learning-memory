//! Issue #1445: an ephemeral redb cache must not outlive the storage that uses
//! it, while an explicitly configured cache path keeps its current lifecycle.

#[cfg(all(feature = "turso", feature = "redb"))]
#[tokio::test]
#[serial_test::serial]
async fn turso_only_temporary_cache_is_removed_after_each_initialization() {
    use super::test_support::{LocalDatabaseUrlGuard, TempRootGuard, cache_files_under};
    use super::*;
    use do_memory_core::{Episode, TaskContext, TaskType};

    let _local_url = LocalDatabaseUrlGuard::set_invalid();
    let temp_root = TempRootGuard::new();
    let durable_dir = temp_root.path().join("durable");
    std::fs::create_dir_all(&durable_dir).expect("failed to create the durable directory");

    let mut config = Config::default();
    config.database.turso_url = None;
    config.database.turso_token = None;
    config.database.storage_mode = Some("local".to_string());
    config.database.db_path = Some(durable_dir.join("memory.db").display().to_string());
    config.database.redb_path = None;

    for round in 0..2 {
        let storage = initialize_storage(&config)
            .await
            .expect("Turso-only storage should initialize");
        assert!(matches!(
            storage.storage_info.primary_storage,
            StorageType::Turso
        ));
        assert!(matches!(
            storage.storage_info.cache_storage,
            StorageType::Memory
        ));

        let (_, cache) = storage.memory.storage_backends();
        let cache = cache.expect("the ephemeral redb cache must stay attached");
        let episode = Episode::new(
            format!("cache round {round}"),
            TaskContext::default(),
            TaskType::Testing,
        );
        let episode_id = episode.episode_id;
        cache
            .store_episode(&episode)
            .await
            .expect("the ephemeral cache must accept writes");
        let cached = cache
            .get_episode(episode_id)
            .await
            .expect("the ephemeral cache must serve reads")
            .expect("the written episode must be readable through the cache");
        assert_eq!(cached.task_description, format!("cache round {round}"));

        assert_eq!(
            cache_files_under(temp_root.path()).len(),
            1,
            "round {round}: the ephemeral cache must live in the isolated root"
        );

        drop(cache);
        drop(storage);
        assert!(
            cache_files_under(temp_root.path()).is_empty(),
            "round {round}: the temporary cache directory must be removed"
        );
    }
}

#[cfg(feature = "redb")]
#[tokio::test]
#[serial_test::serial]
async fn explicit_cache_path_survives_teardown() {
    use super::test_support::LocalDatabaseUrlGuard;
    use super::*;

    let _local_url = LocalDatabaseUrlGuard::set_invalid();
    let tmp = tempfile::tempdir().expect("failed to create tempdir");
    let redb_path = tmp.path().join("explicit.redb");

    let mut config = Config::default();
    config.database.turso_url = None;
    config.database.turso_token = None;
    config.database.redb_path = Some(redb_path.display().to_string());

    let storage = initialize_storage(&config)
        .await
        .expect("redb-only storage should initialize");
    drop(storage);

    assert!(
        redb_path.exists(),
        "an explicitly configured cache path must never be removed"
    );
}

#[cfg(any(feature = "redb", feature = "turso"))]
#[tokio::test]
#[serial_test::serial]
async fn temporary_cache_guard_removes_its_directory_on_drop() {
    use super::test_support::TempRootGuard;

    let temp_root = TempRootGuard::new();
    let temp_dir = tempfile::Builder::new()
        .prefix("ownership-")
        .tempdir_in(temp_root.path())
        .expect("failed to create the cache directory");
    let cache_dir = temp_dir.path().to_path_buf();

    let (cache, guard) = super::combination::ephemeral_redb_cache_at(temp_dir)
        .await
        .expect("the ephemeral cache should open");
    assert!(cache_dir.join("cache.redb").exists());

    drop(cache);
    drop(guard);
    assert!(
        !cache_dir.exists(),
        "dropping the guard must remove the cache directory"
    );
}

#[cfg(any(feature = "redb", feature = "turso"))]
#[tokio::test]
#[serial_test::serial]
async fn failed_cache_open_leaves_no_directory_behind() {
    use super::test_support::TempRootGuard;

    let temp_root = TempRootGuard::new();
    let temp_dir = tempfile::Builder::new()
        .prefix("failing-")
        .tempdir_in(temp_root.path())
        .expect("failed to create the cache directory");
    let cache_dir = temp_dir.path().to_path_buf();
    std::fs::create_dir(cache_dir.join("cache.redb"))
        .expect("failed to occupy the cache file path");

    let outcome = super::combination::ephemeral_redb_cache_at(temp_dir).await;
    assert!(
        outcome.is_err(),
        "a directory at the cache file path must fail the open"
    );
    assert!(
        !cache_dir.exists(),
        "a failed cache open must not leave its directory behind"
    );
}
