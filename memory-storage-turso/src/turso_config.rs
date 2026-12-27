//! Turso storage configuration and schema initialization.
//!
//! This module provides schema initialization methods to keep lib.rs under 500 LOC.

use crate::{Result, TursoStorage, schema};
use tracing::{debug, info};

/// Episode columns introduced after the initial schema, with the `ALTER TABLE`
/// statement that adds each one. Order matters only in that all of them must
/// run before any read that selects the column.
const EPISODE_COLUMN_MIGRATIONS: &[(&str, &str)] = &[
    ("checkpoints", schema::ADD_EPISODES_CHECKPOINTS_COLUMN),
    (
        "applied_patterns",
        schema::ADD_EPISODES_APPLIED_PATTERNS_COLUMN,
    ),
    (
        "salient_features",
        schema::ADD_EPISODES_SALIENT_FEATURES_COLUMN,
    ),
];

impl TursoStorage {
    /// Initialize the database schema
    ///
    /// Creates tables and indexes if they don't exist.
    /// Safe to call multiple times.
    pub async fn initialize_schema(&self) -> Result<()> {
        self.with_connection(async |conn| {
            info!("Initializing Turso database schema");

            // Enable WAL mode for better concurrent access
            let _ = self.execute_pragmas(conn).await;

            // Create tables
            self.execute_with_retry(conn, schema::CREATE_EPISODES_TABLE)
                .await?;
            self.ensure_episodes_columns(conn).await?;
            self.execute_with_retry(conn, schema::CREATE_EPISODE_REVISIONS_TABLE)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_EPISODE_REVISIONS_WATERMARK_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_EPISODE_TOMBSTONES_TABLE)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_EPISODE_TOMBSTONES_WATERMARK_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_PATTERNS_TABLE)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_HEURISTICS_TABLE)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_RECOMMENDATION_SESSIONS_TABLE)
                .await?;
            self.ensure_recommendation_session_timestamp_precision(conn)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_RECOMMENDATION_FEEDBACK_TABLE)
                .await?;

            // Create legacy embeddings table only when multi-dimension feature is NOT enabled
            #[cfg(not(feature = "turso_multi_dimension"))]
            self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_TABLE)
                .await?;

            // Create monitoring tables
            self.execute_with_retry(conn, schema::CREATE_EXECUTION_RECORDS_TABLE)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_AGENT_METRICS_TABLE)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_TASK_METRICS_TABLE)
                .await?;

            // Create indexes
            self.execute_with_retry(conn, schema::CREATE_EPISODES_TASK_TYPE_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_EPISODES_TIMESTAMP_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_EPISODES_DOMAIN_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_EPISODES_ARCHIVED_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_PATTERNS_CONTEXT_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_HEURISTICS_CONFIDENCE_INDEX)
                .await?;
            // Replace the pre-#1065 `(episode_id, timestamp DESC)` index with the
            // deterministic `(episode_id, timestamp DESC, session_id DESC)` index.
            self.execute_with_retry(
                conn,
                schema::DROP_LEGACY_RECOMMENDATION_SESSIONS_EPISODE_INDEX,
            )
            .await?;
            self.execute_with_retry(conn, schema::CREATE_RECOMMENDATION_SESSIONS_EPISODE_INDEX)
                .await?;

            // Create legacy embeddings indexes
            #[cfg(not(feature = "turso_multi_dimension"))]
            {
                self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_ITEM_INDEX)
                    .await?;
                self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_VECTOR_INDEX)
                    .await?;
            }

            // Create monitoring indexes
            self.execute_with_retry(conn, schema::CREATE_EXECUTION_RECORDS_TIME_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_EXECUTION_RECORDS_AGENT_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_AGENT_METRICS_TYPE_INDEX)
                .await?;

            // Create Phase 2 (GENESIS) tables and indexes
            self.execute_with_retry(conn, schema::CREATE_EPISODE_SUMMARIES_TABLE)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_SUMMARIES_CREATED_AT_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_METADATA_TABLE)
                .await?;
            self.ensure_episode_revisions_backfill(conn).await?;

            // Durable capacity-eviction cleanup outbox (issue #1070)
            self.execute_with_retry(
                conn,
                crate::storage::capacity_intents::CREATE_CAPACITY_EVICTION_INTENTS_TABLE,
            )
            .await?;

            // Create Episode Tags tables and indexes
            self.execute_with_retry(conn, schema::CREATE_EPISODE_TAGS_TABLE)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_EPISODE_TAGS_TAG_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_EPISODE_TAGS_EPISODE_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_TAG_METADATA_TABLE)
                .await?;

            // Create Episode Relationships table and indexes
            self.execute_with_retry(conn, schema::CREATE_EPISODE_RELATIONSHIPS_TABLE)
                .await?;
            self.ensure_relationships_weight_column(conn).await?;
            self.execute_with_retry(conn, schema::CREATE_EPISODE_PATTERN_RELATIONSHIPS_TABLE)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_EPISODE_PATTERN_REL_EPISODE_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_EPISODE_PATTERN_REL_PATTERN_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_PROCEDURAL_MEMORY_TABLE)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_PROCEDURAL_MEMORY_NAME_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_PROCEDURAL_MEMORY_UPDATED_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_RELATIONSHIPS_FROM_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_RELATIONSHIPS_TO_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_RELATIONSHIPS_TYPE_INDEX)
                .await?;
            self.execute_with_retry(conn, schema::CREATE_RELATIONSHIPS_BIDIRECTIONAL_INDEX)
                .await?;

            // Create FTS5 tables for hybrid search (feature-gated)
            #[cfg(feature = "hybrid_search")]
            self.initialize_fts5_schema(conn).await?;

            // Create dimension-specific vector tables (Phase 0)
            #[cfg(feature = "turso_multi_dimension")]
            self.initialize_vector_tables(conn).await?;

            info!("Schema initialization complete");
            Ok(())
        })
        .await
    }

    /// Initialize FTS5 schema for hybrid search
    #[cfg(feature = "hybrid_search")]
    async fn initialize_fts5_schema(&self, conn: &libsql::Connection) -> Result<()> {
        use crate::fts5_schema;
        info!("Initializing FTS5 schema for hybrid search");
        self.execute_with_retry(conn, fts5_schema::CREATE_EPISODES_FTS_TABLE)
            .await?;
        self.execute_with_retry(conn, fts5_schema::CREATE_PATTERNS_FTS_TABLE)
            .await?;
        self.execute_with_retry(conn, fts5_schema::CREATE_EPISODES_FTS_TRIGGERS)
            .await?;
        self.execute_with_retry(conn, fts5_schema::CREATE_PATTERNS_FTS_TRIGGERS)
            .await?;
        info!("FTS5 schema initialization complete");
        Ok(())
    }

    #[cfg(not(feature = "hybrid_search"))]
    #[allow(dead_code)] // Feature-gated stub: empty implementation when hybrid_search disabled
    #[expect(clippy::unused_async, clippy::unused_async_trait_impl)]
    async fn initialize_fts5_schema(&self, _conn: &libsql::Connection) -> Result<()> {
        Ok(())
    }

    /// Initialize dimension-specific vector tables
    #[cfg(feature = "turso_multi_dimension")]
    async fn initialize_vector_tables(&self, conn: &libsql::Connection) -> Result<()> {
        info!("Initializing dimension-specific vector tables");

        // Create tables
        self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_384_TABLE)
            .await?;
        self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_1024_TABLE)
            .await?;
        self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_1536_TABLE)
            .await?;
        self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_3072_TABLE)
            .await?;
        self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_OTHER_TABLE)
            .await?;

        // Create vector indexes
        self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_384_VECTOR_INDEX)
            .await?;
        self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_1024_VECTOR_INDEX)
            .await?;
        self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_1536_VECTOR_INDEX)
            .await?;
        self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_3072_VECTOR_INDEX)
            .await?;

        // Create item indexes
        self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_384_ITEM_INDEX)
            .await?;
        self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_1024_ITEM_INDEX)
            .await?;
        self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_1536_ITEM_INDEX)
            .await?;
        self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_3072_ITEM_INDEX)
            .await?;
        self.execute_with_retry(conn, schema::CREATE_EMBEDDINGS_OTHER_ITEM_INDEX)
            .await?;

        info!("Dimension-specific vector tables initialized");
        Ok(())
    }

    #[cfg(not(feature = "turso_multi_dimension"))]
    #[allow(dead_code)] // Feature-gated stub: empty implementation when turso_multi_dimension disabled
    #[expect(clippy::unused_async, clippy::unused_async_trait_impl)]
    async fn initialize_vector_tables(&self, _conn: &libsql::Connection) -> Result<()> {
        Ok(())
    }

    /// Backfill modification watermarks for episodes written before
    /// `episode_revisions` existed.
    ///
    /// Without this, the sync query's INNER JOIN hides every pre-existing
    /// episode from incremental sync until it is rewritten. Runs once, guarded
    /// by a metadata flag so startup does not rescan the episodes table.
    async fn ensure_episode_revisions_backfill(&self, conn: &libsql::Connection) -> Result<()> {
        use crate::storage::metadata::{
            EPISODE_REVISIONS_BACKFILL_KEY, get_metadata, store_metadata,
        };

        if get_metadata(conn, EPISODE_REVISIONS_BACKFILL_KEY)
            .await?
            .is_some()
        {
            return Ok(());
        }

        const BACKFILL: &str = r#"
            INSERT OR IGNORE INTO episode_revisions (episode_id, modified_at_ms)
            SELECT episode_id, start_time * 1000 FROM episodes
        "#;

        conn.execute(BACKFILL, ()).await.map_err(|e| {
            do_memory_core::Error::Storage(format!("Failed to backfill episode revisions: {e}"))
        })?;

        store_metadata(conn, EPISODE_REVISIONS_BACKFILL_KEY, "1").await?;

        debug!("Backfilled episode_revisions for pre-existing episodes");
        Ok(())
    }

    /// Ensure every episode column added after the first release exists.
    ///
    /// `CREATE TABLE IF NOT EXISTS` never touches an existing table, so columns
    /// introduced later (`checkpoints`, then `applied_patterns` and
    /// `salient_features` in issue #1420) are added here. Inspecting the table
    /// once keeps this idempotent and makes a new column a one-line addition to
    /// [`EPISODE_COLUMN_MIGRATIONS`].
    async fn ensure_episodes_columns(&self, conn: &libsql::Connection) -> Result<()> {
        let present = self.episode_column_names(conn).await?;

        for (column, sql) in EPISODE_COLUMN_MIGRATIONS {
            if present.iter().any(|name| name == column) {
                continue;
            }
            debug!("Adding missing episodes.{} column", column);
            self.execute_with_retry(conn, sql).await?;
        }

        Ok(())
    }

    /// Column names currently declared on the `episodes` table.
    async fn episode_column_names(&self, conn: &libsql::Connection) -> Result<Vec<String>> {
        let mut rows = conn
            .query("PRAGMA table_info(episodes)", ())
            .await
            .map_err(|e| {
                do_memory_core::Error::Storage(format!("Failed to inspect episodes schema: {}", e))
            })?;

        let mut columns = Vec::new();
        while let Some(row) = rows.next().await.map_err(|e| {
            do_memory_core::Error::Storage(format!("Failed to read episodes schema row: {}", e))
        })? {
            let column_name: String = row.get(1).map_err(|e| {
                do_memory_core::Error::Storage(format!(
                    "Failed to parse episodes schema column name: {}",
                    e
                ))
            })?;
            columns.push(column_name);
        }

        Ok(columns)
    }

    /// Ensure the episode_relationships.weight column exists.
    async fn ensure_relationships_weight_column(&self, conn: &libsql::Connection) -> Result<()> {
        let mut rows = conn
            .query("PRAGMA table_info(episode_relationships)", ())
            .await
            .map_err(|e| {
                do_memory_core::Error::Storage(format!(
                    "Failed to inspect episode_relationships schema: {}",
                    e
                ))
            })?;

        let mut has_weight = false;
        while let Some(row) = rows.next().await.map_err(|e| {
            do_memory_core::Error::Storage(format!(
                "Failed to read episode_relationships schema row: {}",
                e
            ))
        })? {
            let column_name: String = row.get(1).map_err(|e| {
                do_memory_core::Error::Storage(format!(
                    "Failed to parse episode_relationships schema column name: {}",
                    e
                ))
            })?;

            if column_name == "weight" {
                has_weight = true;
                break;
            }
        }

        if !has_weight {
            debug!("Adding missing episode_relationships.weight column");
            self.execute_with_retry(conn, schema::ADD_RELATIONSHIPS_WEIGHT_COLUMN)
                .await?;
        }

        Ok(())
    }

    /// Backfill legacy second-resolution recommendation-session timestamps to
    /// epoch milliseconds (#1065).
    ///
    /// Rows written before the millisecond write path stored
    /// `DateTime::timestamp()` seconds; this converts them in place so the
    /// `timestamp` ordering column never mixes units. Idempotent.
    async fn ensure_recommendation_session_timestamp_precision(
        &self,
        conn: &libsql::Connection,
    ) -> Result<()> {
        debug!("Backfilling recommendation session timestamps to milliseconds");
        self.execute_with_retry(
            conn,
            schema::BACKFILL_RECOMMENDATION_SESSION_TIMESTAMP_MILLIS,
        )
        .await
    }
}
