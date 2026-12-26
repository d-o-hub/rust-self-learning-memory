//! Storage combination determination and fallback logic.

use super::StorageType;
#[cfg(feature = "turso")]
use super::{ensure_directory_exists, extract_db_path};
use crate::config::types::Config;
use anyhow::Result;
use do_memory_core::{MemoryConfig, SelfLearningMemory, StorageBackend};
use std::sync::Arc;

/// Owns the temporary directory that backs an ephemeral redb cache.
///
/// `TempDir` removes its directory when it is dropped, so this guard must
/// outlive the redb handle it serves and drop after that handle closes:
/// `StorageInitResult` keeps it for exactly that lifetime (issue #1445). An
/// explicitly configured cache path never gets a guard and keeps its current
/// lifecycle.
pub(super) struct TemporaryCacheDir(Option<tempfile::TempDir>);

impl TemporaryCacheDir {
    /// Guard that owns `dir` and removes it when dropped.
    fn new(dir: tempfile::TempDir) -> Self {
        Self(Some(dir))
    }

    /// Guard for a combination that keeps no temporary cache directory.
    fn none() -> Self {
        Self(None)
    }

    /// Directory this guard removes on drop, once it exists.
    #[cfg(test)]
    pub(super) fn path(&self) -> Option<&std::path::Path> {
        self.0.as_ref().map(tempfile::TempDir::path)
    }
}

impl Drop for TemporaryCacheDir {
    fn drop(&mut self) {
        let Some(dir) = self.0.take() else {
            return;
        };
        let path = dir.path().to_path_buf();
        if let Err(e) = dir.close() {
            tracing::warn!(
                "Failed to remove temporary redb cache directory {}: {}",
                path.display(),
                e
            );
        }
    }
}

/// Create the temporary directory of an ephemeral redb cache and open it.
///
/// The returned guard removes the directory once the last handle to the backend
/// is gone.
#[cfg(any(feature = "redb", feature = "turso"))]
async fn ephemeral_redb_cache() -> Result<(Arc<dyn StorageBackend>, TemporaryCacheDir)> {
    let temp_dir = tempfile::Builder::new()
        .prefix("memory-cli-redb-cache-")
        .tempdir()
        .map_err(|e| anyhow::anyhow!("Failed to create temp dir for redb cache: {}", e))?;
    ephemeral_redb_cache_at(temp_dir).await
}

/// Open the redb cache file inside an already created temporary directory.
///
/// A failed open drops the directory with the backend, so neither a returned
/// guard nor an error return can leave it behind.
#[cfg(any(feature = "redb", feature = "turso"))]
pub(super) async fn ephemeral_redb_cache_at(
    temp_dir: tempfile::TempDir,
) -> Result<(Arc<dyn StorageBackend>, TemporaryCacheDir)> {
    let temp_path = temp_dir.path().join("cache.redb");
    let redb = do_memory_storage_redb::RedbStorage::new(&temp_path).await?;
    Ok((Arc::new(redb), TemporaryCacheDir::new(temp_dir)))
}

/// Combination reported when no durable or cache backend is usable.
fn volatile_memory(
    memory_config: MemoryConfig,
) -> (
    StorageType,
    StorageType,
    SelfLearningMemory,
    TemporaryCacheDir,
) {
    (
        StorageType::Memory,
        StorageType::Memory,
        SelfLearningMemory::with_config(memory_config),
        TemporaryCacheDir::none(),
    )
}

pub(super) async fn determine_storage_combination(
    config: &Config,
    turso_storage: Option<Arc<dyn StorageBackend>>,
    redb_storage: Option<Arc<dyn StorageBackend>>,
    _turso_messages: Vec<String>,
    _redb_messages: Vec<String>,
) -> Result<(
    StorageType,
    StorageType,
    SelfLearningMemory,
    TemporaryCacheDir,
)> {
    let memory_config = super::create_memory_config(config);
    let memory_config_clone = memory_config.clone();

    let storage_combination = match (turso_storage, redb_storage) {
        (Some(turso), Some(redb)) => {
            let memory = SelfLearningMemory::with_storage(memory_config, turso, redb);
            (
                StorageType::Turso,
                StorageType::Redb,
                memory,
                TemporaryCacheDir::none(),
            )
        }
        (Some(turso), None) => {
            #[cfg(feature = "redb")]
            {
                // Use a proper temporary file for the ephemeral redb cache.
                // Note: `:memory:` is NOT a special path for redb (unlike SQLite);
                // it would create a literal file named `:memory:` in the current
                // working directory. Using tempfile ensures proper cleanup.
                let (cache, temporary_cache) = ephemeral_redb_cache().await?;
                let memory = SelfLearningMemory::with_storage(memory_config, turso, cache);
                (
                    StorageType::Turso,
                    StorageType::Memory,
                    memory,
                    temporary_cache,
                )
            }
            #[cfg(not(feature = "redb"))]
            {
                // Without a cache backend feature, attach the initialized
                // durable handle to both slots. Dropping it here created a
                // process-local memory instance while still reporting Turso
                // as primary, so writes vanished after the command exited
                // (issue #1329).
                let memory =
                    SelfLearningMemory::with_storage(memory_config, Arc::clone(&turso), turso);
                (
                    StorageType::Turso,
                    StorageType::Turso,
                    memory,
                    TemporaryCacheDir::none(),
                )
            }
        }
        (None, Some(redb)) => {
            #[cfg(feature = "turso")]
            {
                match try_setup_local_sqlite_for_redis(redb.clone(), memory_config_clone.clone())
                    .await
                {
                    Ok((storage_type, memory)) => (
                        storage_type,
                        StorageType::Redb,
                        memory,
                        TemporaryCacheDir::none(),
                    ),
                    Err(_) => {
                        let (primary, cache, memory) =
                            create_redb_only_memory(memory_config_clone, redb);
                        (primary, cache, memory, TemporaryCacheDir::none())
                    }
                }
            }
            #[cfg(not(feature = "turso"))]
            {
                let (primary, cache, memory) = create_redb_only_memory(memory_config_clone, redb);
                (primary, cache, memory, TemporaryCacheDir::none())
            }
        }
        (None, None) => {
            #[cfg(feature = "turso")]
            {
                match try_setup_fallback_storage(memory_config.clone()).await {
                    Ok(combination) => combination,
                    Err(_) => volatile_memory(memory_config_clone),
                }
            }
            #[cfg(not(feature = "turso"))]
            {
                volatile_memory(memory_config_clone)
            }
        }
    };

    Ok(storage_combination)
}

/// Try to set up local SQLite for redb-only configuration
#[cfg(feature = "turso")]
async fn try_setup_local_sqlite_for_redis(
    redb_storage: Arc<dyn StorageBackend>,
    memory_config: MemoryConfig,
) -> Result<(StorageType, SelfLearningMemory)> {
    if let Ok(local_db_url) = std::env::var("LOCAL_DATABASE_URL") {
        if local_db_url.starts_with("sqlite:") || local_db_url.starts_with("file:") {
            let db_path = extract_db_path(&local_db_url);
            ensure_directory_exists(db_path).await?;

            match do_memory_storage_turso::TursoStorage::new(&format!("file:{}", db_path), "").await
            {
                Ok(turso_storage) => {
                    if let Err(e) = turso_storage.initialize_schema().await {
                        eprintln!("Warning: Failed to initialize local SQLite schema: {}", e);
                        Ok(create_redb_only_memory_system(memory_config, redb_storage))
                    } else {
                        eprintln!("Using local SQLite database: {}", db_path);
                        let memory = SelfLearningMemory::with_storage(
                            memory_config,
                            Arc::new(turso_storage),
                            redb_storage,
                        );
                        Ok((StorageType::LocalSqlite, memory))
                    }
                }
                Err(_) => Ok(create_redb_only_memory_system(memory_config, redb_storage)),
            }
        } else {
            Ok(create_redb_only_memory_system(memory_config, redb_storage))
        }
    } else {
        Ok(create_redb_only_memory_system(memory_config, redb_storage))
    }
}

fn create_redb_only_memory(
    memory_config: MemoryConfig,
    redb_storage: Arc<dyn StorageBackend>,
) -> (StorageType, StorageType, SelfLearningMemory) {
    let memory =
        SelfLearningMemory::with_storage(memory_config, Arc::clone(&redb_storage), redb_storage);
    (StorageType::Redb, StorageType::Redb, memory)
}

#[cfg(feature = "turso")]
fn create_redb_only_memory_system(
    memory_config: MemoryConfig,
    redb_storage: Arc<dyn StorageBackend>,
) -> (StorageType, SelfLearningMemory) {
    let (_, _, memory) = create_redb_only_memory(memory_config, redb_storage);
    (StorageType::Redb, memory)
}

/// Try to set up fallback storage when no explicit configuration
#[cfg(feature = "turso")]
async fn create_fallback_with_redb(
    turso_storage: do_memory_storage_turso::TursoStorage,
    memory_config: MemoryConfig,
) -> Result<(
    StorageType,
    StorageType,
    SelfLearningMemory,
    TemporaryCacheDir,
)> {
    let (cache, temporary_cache) = ephemeral_redb_cache().await?;
    let memory = SelfLearningMemory::with_storage(memory_config, Arc::new(turso_storage), cache);
    Ok((
        StorageType::LocalSqlite,
        StorageType::Memory,
        memory,
        temporary_cache,
    ))
}

#[cfg(feature = "turso")]
async fn try_setup_fallback_storage(
    memory_config: MemoryConfig,
) -> Result<(
    StorageType,
    StorageType,
    SelfLearningMemory,
    TemporaryCacheDir,
)> {
    if let Ok(local_db_url) = std::env::var("LOCAL_DATABASE_URL") {
        if local_db_url.starts_with("sqlite:") || local_db_url.starts_with("file:") {
            let db_path = extract_db_path(&local_db_url);
            ensure_directory_exists(db_path).await?;

            match do_memory_storage_turso::TursoStorage::new(&format!("file:{}", db_path), "").await
            {
                Ok(turso_storage) => {
                    if let Err(e) = turso_storage.initialize_schema().await {
                        eprintln!("Warning: Failed to initialize local SQLite schema: {}", e);
                        Ok(volatile_memory(memory_config))
                    } else {
                        eprintln!("Using local SQLite database: {}", db_path);
                        create_fallback_with_redb(turso_storage, memory_config).await
                    }
                }
                Err(_) => Ok(volatile_memory(memory_config)),
            }
        } else {
            Ok(volatile_memory(memory_config))
        }
    } else {
        Ok(volatile_memory(memory_config))
    }
}
