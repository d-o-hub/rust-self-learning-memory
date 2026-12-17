//! CRUD operations for episodes.

use crate::TursoStorage;
use crate::storage::tag_operations::{get_episode_tags, save_episode_tags};
use do_memory_core::memory::checkpoint::CheckpointMeta;
use do_memory_core::{Episode, Error, Result, semantic::EpisodeSummary};
use tracing::{debug, error, info};
use uuid::Uuid;

/// Best-effort rollback of an open Turso transaction.
///
/// The caller keeps the original error; a failed rollback is logged because the
/// connection is about to be dropped, which also aborts the transaction.
async fn rollback(conn: &libsql::Connection) {
    if let Err(e) = conn.execute("ROLLBACK", ()).await {
        error!("Failed to rollback episode transaction: {}", e);
    }
}

impl TursoStorage {
    /// Store an episode
    pub async fn store_episode(&self, episode: &Episode) -> Result<()> {
        debug!("Storing episode: {}", episode.episode_id);
        self.with_connection_with_id(async |conn, conn_id| {
            const SQL: &str = r#"
            INSERT INTO episodes (
                episode_id, task_type, task_description, context,
                start_time, end_time, steps, outcome, reward,
                reflection, patterns, heuristics, checkpoints, metadata,
                domain, language
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(episode_id) DO UPDATE SET
                task_type = excluded.task_type,
                task_description = excluded.task_description,
                context = excluded.context,
                start_time = excluded.start_time,
                end_time = excluded.end_time,
                steps = excluded.steps,
                outcome = excluded.outcome,
                reward = excluded.reward,
                reflection = excluded.reflection,
                patterns = excluded.patterns,
                heuristics = excluded.heuristics,
                checkpoints = excluded.checkpoints,
                metadata = excluded.metadata,
                domain = excluded.domain,
                language = excluded.language
        "#;

            let context_json =
                serde_json::to_string(&episode.context).map_err(Error::Serialization)?;
            let steps_json = serde_json::to_string(&episode.steps).map_err(Error::Serialization)?;
            let outcome_json =
                serde_json::to_string(&episode.outcome).map_err(Error::Serialization)?;
            let reward_json =
                serde_json::to_string(&episode.reward).map_err(Error::Serialization)?;
            let reflection_json =
                serde_json::to_string(&episode.reflection).map_err(Error::Serialization)?;
            let patterns_json =
                serde_json::to_string(&episode.patterns).map_err(Error::Serialization)?;
            let heuristics_json =
                serde_json::to_string(&episode.heuristics).map_err(Error::Serialization)?;
            let checkpoints_json =
                serde_json::to_string(&episode.checkpoints).map_err(Error::Serialization)?;
            let metadata_json =
                serde_json::to_string(&episode.metadata).map_err(Error::Serialization)?;

            let stmt = self
                .prepared_cache
                .get_or_prepare_with_id(conn_id, conn, SQL)
                .await
                .map_err(|e| Error::Storage(format!("Failed to prepare statement: {}", e)))?;

            // The episode row and its revision must commit together: the sync query
            // INNER JOINs `episode_revisions`, so a revision-less episode would be
            // invisible to incremental sync forever.
            conn.execute("BEGIN TRANSACTION", ()).await.map_err(|e| {
                Error::Storage(format!("Failed to begin episode transaction: {}", e))
            })?;

            if let Err(e) = stmt
                .execute(libsql::params![
                    episode.episode_id.to_string(),
                    episode.task_type.to_string(),
                    episode.task_description.clone(),
                    context_json,
                    episode.start_time.timestamp(),
                    episode.end_time.map(|t| t.timestamp()),
                    steps_json,
                    outcome_json,
                    reward_json,
                    reflection_json,
                    patterns_json,
                    heuristics_json,
                    checkpoints_json,
                    metadata_json,
                    episode.context.domain.clone(),
                    episode.context.language.clone(),
                ])
                .await
            {
                rollback(conn).await;
                return Err(Error::Storage(format!("Failed to store episode: {}", e)));
            }

            // Refresh the modification watermark; this is what incremental sync
            // observes, independently of the episode's (possibly old) start_time.
            if let Err(e) = crate::storage::episodes::revision::record_episode_revision(
                conn,
                &episode.episode_id.to_string(),
                chrono::Utc::now().timestamp_millis(),
            )
            .await
            {
                rollback(conn).await;
                return Err(e);
            }

            conn.execute("COMMIT", ()).await.map_err(|e| {
                Error::Storage(format!("Failed to commit episode transaction: {}", e))
            })?;

            // Store tags if any
            if !episode.tags.is_empty() {
                save_episode_tags(conn, &episode.episode_id, &episode.tags).await?;
            }

            info!("Successfully stored episode: {}", episode.episode_id);
            Ok(())
        })
        .await
    }

    /// Run a primary-key SELECT that returns only the first matching row.
    ///
    /// Shared by `get_episode` and `get_episode_checkpoints` so the
    /// prepare/query/first-row boilerplate exists once.
    async fn query_first_row_by_id(
        &self,
        conn: &libsql::Connection,
        conn_id: crate::pool::ConnectionId,
        sql: &str,
        id: Uuid,
        what: &str,
    ) -> Result<Option<libsql::Row>> {
        let stmt = self
            .prepared_cache
            .get_or_prepare_with_id(conn_id, conn, sql)
            .await
            .map_err(|e| Error::Storage(format!("Failed to prepare statement: {}", e)))?;

        let mut rows = stmt
            .query(libsql::params![id.to_string()])
            .await
            .map_err(|e| Error::Storage(format!("Failed to query {what}: {}", e)))?;

        rows.next()
            .await
            .map_err(|e| Error::Storage(format!("Failed to fetch {what} row: {}", e)))
    }

    /// Retrieve an episode by ID
    pub async fn get_episode(&self, id: Uuid) -> Result<Option<Episode>> {
        debug!("Retrieving episode: {}", id);
        self.with_connection_with_id(async |conn, conn_id| {
            let row = self
                .query_first_row_by_id(
                    conn,
                    conn_id,
                    &format!(
                        "SELECT {} FROM episodes WHERE episode_id = ?",
                        super::raw_query::EPISODE_SELECT_COLUMNS
                    ),
                    id,
                    "episode",
                )
                .await?;

            match row {
                Some(row) => {
                    let mut episode = super::row::row_to_episode(&row)?;

                    // Load tags
                    episode.tags = get_episode_tags(conn, &id).await?;

                    Ok(Some(episode))
                }
                None => Ok(None),
            }
        })
        .await
    }

    /// Retrieve only the checkpoint list of an episode (HY-03 projection).
    ///
    /// The `checkpoints` column is queried directly, so the episode's steps,
    /// metrics, and context are never deserialized. Returns `Ok(None)` when
    /// the episode row does not exist so callers can fall back to their other
    /// tiers.
    pub async fn get_episode_checkpoints(&self, id: Uuid) -> Result<Option<Vec<CheckpointMeta>>> {
        debug!("Retrieving episode checkpoints: {}", id);
        self.with_connection_with_id(async |conn, conn_id| {
            const SQL: &str =
                "SELECT COALESCE(checkpoints, '[]') FROM episodes WHERE episode_id = ?";

            let row = self
                .query_first_row_by_id(conn, conn_id, SQL, id, "checkpoints")
                .await?;

            match row {
                Some(row) => {
                    let json: String = row.get(0).map_err(|e| {
                        Error::Storage(format!("Failed to read checkpoints: {}", e))
                    })?;
                    let list = serde_json::from_str(&json).map_err(|e| {
                        Error::Storage(format!("Failed to decode checkpoints: {}", e))
                    })?;
                    Ok(Some(list))
                }
                None => Ok(None),
            }
        })
        .await
    }

    /// Delete an episode by ID, with its revision, dependents and embeddings.
    ///
    /// One transaction (issue #1382); a rollback keeps them together for a retry.
    pub async fn delete_episode(&self, id: Uuid) -> Result<()> {
        debug!("Deleting episode: {}", id);
        self.with_connection_with_id(async |conn, conn_id| {
            const SQL: &str = "DELETE FROM episodes WHERE episode_id = ?";

            let stmt = self
                .prepared_cache
                .get_or_prepare_with_id(conn_id, conn, SQL)
                .await
                .map_err(|e| Error::Storage(format!("Failed to prepare statement: {}", e)))?;

            conn.execute("BEGIN TRANSACTION", ()).await.map_err(|e| {
                Error::Storage(format!("Failed to begin delete transaction: {}", e))
            })?;

            if let Err(e) = stmt.execute(libsql::params![id.to_string()]).await {
                rollback(conn).await;
                return Err(Error::Storage(format!("Failed to delete episode: {}", e)));
            }

            if let Err(e) =
                crate::storage::episodes::revision::forget_episode_revision(conn, &id.to_string())
                    .await
            {
                rollback(conn).await;
                return Err(e);
            }

            // Relationship, pattern-link, summary and tag rows: the cascades the
            // schema declares never run, so they are removed here or they leak.
            if let Err(e) =
                crate::storage::episodes::cascade::delete_episode_dependents(conn, &id).await
            {
                rollback(conn).await;
                return Err(e);
            }

            conn.execute("COMMIT", ()).await.map_err(|e| {
                Error::Storage(format!("Failed to commit delete transaction: {}", e))
            })?;

            info!("Successfully deleted episode: {}", id);
            Ok(())
        })
        .await
    }

    /// Store a semantic summary for an episode
    pub async fn store_summary(&self, episode_id: Uuid, summary: &EpisodeSummary) -> Result<()> {
        debug!("Storing summary for episode: {}", episode_id);
        self.with_connection_with_id(async |conn, conn_id| {
            const SQL: &str = r#"
            INSERT OR REPLACE INTO episode_summaries (
                episode_id, summary_text, key_concepts, key_steps, summary_embedding
            ) VALUES (?, ?, ?, ?, ?)
        "#;

            let key_concepts_json =
                serde_json::to_string(&summary.key_concepts).map_err(Error::Serialization)?;
            let key_steps_json =
                serde_json::to_string(&summary.key_steps).map_err(Error::Serialization)?;

            // Convert f32 vector to bytes for BLOB storage
            let embedding_bytes = summary.summary_embedding.as_ref().map(|vec| {
                let mut bytes = Vec::with_capacity(vec.len() * 4);
                for &f in vec {
                    bytes.extend_from_slice(&f.to_le_bytes());
                }
                bytes
            });

            let stmt = self
                .prepared_cache
                .get_or_prepare_with_id(conn_id, conn, SQL)
                .await
                .map_err(|e| Error::Storage(format!("Failed to prepare statement: {}", e)))?;

            stmt.execute(libsql::params![
                episode_id.to_string(),
                summary.summary_text.clone(),
                key_concepts_json,
                key_steps_json,
                embedding_bytes,
            ])
            .await
            .map_err(|e| Error::Storage(format!("Failed to store summary: {}", e)))?;

            info!("Successfully stored summary for episode: {}", episode_id);
            Ok(())
        })
        .await
    }

    /// Retrieve a semantic summary by episode ID
    pub async fn get_summary(&self, episode_id: Uuid) -> Result<Option<EpisodeSummary>> {
        debug!("Retrieving summary for episode: {}", episode_id);
        self.with_connection_with_id(async |conn, conn_id| {
            const SQL: &str = r#"
            SELECT episode_id, summary_text, key_concepts, key_steps, summary_embedding
            FROM episode_summaries WHERE episode_id = ?
        "#;

            let stmt = self
                .prepared_cache
                .get_or_prepare_with_id(conn_id, conn, SQL)
                .await
                .map_err(|e| Error::Storage(format!("Failed to prepare statement: {}", e)))?;

            let mut rows = stmt
                .query(libsql::params![episode_id.to_string()])
                .await
                .map_err(|e| Error::Storage(format!("Failed to query summary: {}", e)))?;

            if let Some(row) = rows
                .next()
                .await
                .map_err(|e| Error::Storage(format!("Failed to fetch summary row: {}", e)))?
            {
                Ok(Some(super::row::row_to_summary(&row)?))
            } else {
                Ok(None)
            }
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TursoStorage;
    use do_memory_core::{Episode, TaskContext, TaskType};
    use tempfile::TempDir;

    async fn create_test_storage() -> Result<(TursoStorage, TempDir)> {
        let dir = tempfile::tempdir().map_err(|e| Error::Storage(e.to_string()))?;
        let db_path = dir.path().join("test.db");
        let path_str = format!("file:{}", db_path.to_string_lossy());
        let storage = TursoStorage::new(&path_str, "").await?;
        storage.initialize_schema().await?;
        Ok((storage, dir))
    }

    #[tokio::test]
    #[ignore = "Memory corruption bug in libsql native library - malloc_consolidate() unaligned fastbin chunk in CI - see ADR-027"]
    async fn test_store_and_get_episode() -> Result<()> {
        let (storage, _dir) = create_test_storage().await?;
        let mut episode = Episode::new(
            "Test task".to_string(),
            TaskContext::default(),
            TaskType::CodeGeneration,
        );
        episode.add_tag("test".to_string()).unwrap();

        storage.store_episode(&episode).await?;

        let retrieved = storage.get_episode(episode.episode_id).await?;
        assert!(retrieved.is_some());
        let retrieved = retrieved.unwrap();
        assert_eq!(retrieved.episode_id, episode.episode_id);
        assert_eq!(retrieved.task_description, episode.task_description);
        assert!(retrieved.has_tag("test"));

        Ok(())
    }

    #[tokio::test]
    #[ignore = "Memory corruption bug in libsql native library - malloc_consolidate() unaligned fastbin chunk in CI - see ADR-027"]
    async fn test_delete_episode() -> Result<()> {
        let (storage, _dir) = create_test_storage().await?;
        let episode = Episode::new(
            "Test task".to_string(),
            TaskContext::default(),
            TaskType::CodeGeneration,
        );

        storage.store_episode(&episode).await?;
        storage.delete_episode(episode.episode_id).await?;

        let retrieved = storage.get_episode(episode.episode_id).await?;
        assert!(retrieved.is_none());

        Ok(())
    }

    #[tokio::test]
    #[ignore = "Memory corruption bug in libsql native library - malloc_consolidate() unaligned fastbin chunk in CI - see ADR-027"]
    async fn test_store_and_get_summary() -> Result<()> {
        let (storage, _dir) = create_test_storage().await?;
        let episode_id = Uuid::new_v4();
        let summary = EpisodeSummary {
            episode_id,
            summary_text: "Test summary".to_string(),
            key_concepts: vec!["concept1".to_string()],
            key_steps: vec!["step1".to_string()],
            summary_embedding: Some(vec![0.1, 0.2, 0.3]),
            created_at: chrono::Utc::now(),
        };

        // Note: foreign key constraint requires episode to exist
        let episode = Episode {
            episode_id,
            ..Episode::new(
                "Test".to_string(),
                TaskContext::default(),
                TaskType::CodeGeneration,
            )
        };
        storage.store_episode(&episode).await?;

        storage.store_summary(episode_id, &summary).await?;

        let retrieved = storage.get_summary(episode_id).await?;
        assert!(retrieved.is_some());
        let retrieved = retrieved.unwrap();
        assert_eq!(retrieved.summary_text, summary.summary_text);
        assert_eq!(retrieved.key_concepts, summary.key_concepts);
        assert_eq!(retrieved.key_steps, summary.key_steps);
        assert!(retrieved.summary_embedding.is_some());
        let emb = retrieved.summary_embedding.unwrap();
        assert_eq!(emb.len(), 3);
        assert!((emb[0] - 0.1).abs() < f32::EPSILON);

        Ok(())
    }

    #[tokio::test]
    #[ignore = "Memory corruption bug in libsql native library - malloc_consolidate() unaligned fastbin chunk in CI - see ADR-027"]
    async fn test_get_episode_checkpoints_projection() -> Result<()> {
        let (storage, _dir) = create_test_storage().await?;
        let episode_id = Uuid::new_v4();

        let mut episode = episode_fixture(episode_id, TaskType::CodeGeneration);
        let meta = do_memory_core::memory::checkpoint::CheckpointMeta::new(
            episode_id,
            "pause".to_string(),
            2,
            Some("note".to_string()),
            None,
        );
        episode.checkpoints.push(meta.clone());
        storage.store_episode(&episode).await?;

        // Projection answers for an existing episode
        let projected = storage.get_episode_checkpoints(episode_id).await?;
        assert_eq!(projected, Some(vec![meta]));

        // Projection answers empty for an episode without checkpoints
        let bare_id = Uuid::new_v4();
        storage
            .store_episode(&episode_fixture(bare_id, TaskType::Testing))
            .await?;
        assert_eq!(
            storage.get_episode_checkpoints(bare_id).await?,
            Some(vec![])
        );

        // Projection answers None for a missing episode
        assert_eq!(storage.get_episode_checkpoints(Uuid::new_v4()).await?, None);

        Ok(())
    }

    /// Foreign-key-compatible `episodes` row for the projection test.
    fn episode_fixture(id: Uuid, task_type: TaskType) -> Episode {
        let mut episode = Episode::new("Test".to_string(), TaskContext::default(), task_type);
        episode.episode_id = id;
        episode
    }
}
