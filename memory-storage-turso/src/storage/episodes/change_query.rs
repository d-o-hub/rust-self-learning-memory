//! Ordered episode change queries, including durable deletion tombstones.

use chrono::{DateTime, Utc};
use do_memory_core::sync::EpisodeSyncChange;
use do_memory_core::{Error, Result, apply_query_limit};
use tracing::{debug, info};
use uuid::Uuid;

use crate::TursoStorage;

impl TursoStorage {
    /// Query live revisions and durable deletion tombstones in one keyset.
    ///
    /// Tombstones are retained when an id is recreated, so a delete and its
    /// later upsert both replay in order, including during a full rebuild.
    pub async fn query_episode_changes_since(
        &self,
        since: DateTime<Utc>,
        cursor: Option<(DateTime<Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<EpisodeSyncChange>> {
        let effective_limit = apply_query_limit(limit);
        let since_ms = since.timestamp_millis();
        let mut sql = String::from(
            r#"
            SELECT * FROM (
                SELECT e.episode_id, e.task_type, e.task_description, e.context,
                       e.start_time, e.end_time, e.steps, e.outcome, e.reward,
                       e.reflection, e.patterns, e.heuristics,
                       COALESCE(e.checkpoints, '[]') AS checkpoints,
                       e.metadata, e.domain, e.language,
                       e.archived_at,
                       COALESCE(e.applied_patterns, '[]') AS applied_patterns,
                       e.salient_features,
                       r.modified_at_ms, r.episode_id AS change_episode_id
                FROM episode_revisions r
                JOIN episodes e ON e.episode_id = r.episode_id
                UNION ALL
                SELECT NULL, NULL, NULL, NULL, NULL,
                       NULL, NULL, NULL, NULL, NULL,
                       NULL, NULL, NULL, NULL, NULL,
                       NULL, NULL, NULL, NULL,
                       t.deleted_at_ms, t.episode_id AS change_episode_id
                FROM episode_tombstones t
            ) AS episode_changes
            WHERE modified_at_ms >= ?
        "#,
        );
        let mut params_vec: Vec<libsql::Value> = vec![since_ms.into()];

        if let Some((cursor_at, cursor_id)) = cursor {
            let cursor_ms = cursor_at.timestamp_millis();
            sql.push_str(
                " AND (modified_at_ms > ? OR (modified_at_ms = ? AND change_episode_id > ?))",
            );
            params_vec.push(cursor_ms.into());
            params_vec.push(cursor_ms.into());
            params_vec.push(cursor_id.to_string().into());
        }

        sql.push_str(" ORDER BY modified_at_ms ASC, change_episode_id ASC LIMIT ?");
        params_vec.push((effective_limit as i64).into());
        debug!(
            "Querying episode changes since {} (limit: {}, cursor: {:?})",
            since, effective_limit, cursor
        );

        self.with_connection(async |conn| {
            let mut rows = conn
                .query(&sql, libsql::params_from_iter(params_vec))
                .await
                .map_err(|e| Error::Storage(format!("Failed to query episode changes: {}", e)))?;
            let mut page = Vec::new();
            let mut episodes = Vec::new();
            let mut upsert_indices = Vec::new();
            let mut row_index = 0usize;

            while let Some(row) = rows
                .next()
                .await
                .map_err(|e| Error::Storage(format!("Failed to fetch episode change: {}", e)))?
            {
                let modified_at_ms: i64 = row.get(19).map_err(|e| {
                    Error::Storage(format!("Failed to read change watermark: {}", e))
                })?;
                let modified_at = DateTime::from_timestamp_millis(modified_at_ms);
                let live_episode_id: Option<String> = row.get(0).map_err(|e| {
                    Error::Storage(format!("Failed to read live episode id: {}", e))
                })?;

                if live_episode_id.is_none() {
                    let raw_id: String = row.get(20).map_err(|e| {
                        Error::Storage(format!("Failed to read tombstone episode id: {}", e))
                    })?;
                    let episode_id = Uuid::parse_str(&raw_id).map_err(|e| {
                        Error::Storage(format!("Invalid tombstone episode id {raw_id}: {e}"))
                    })?;
                    page.push(EpisodeSyncChange::Delete {
                        episode_id,
                        deleted_at: modified_at.ok_or_else(|| {
                            Error::Storage(format!("Invalid change watermark {modified_at_ms}"))
                        })?,
                    });
                    row_index += 1;
                    continue;
                }

                let episode = self.row_to_episode(&row).await.map_err(|e| {
                    Error::Storage(format!("Failed to decode change row {row_index}: {e}"))
                })?;
                upsert_indices.push(page.len());
                episodes.push(episode.clone());
                page.push(EpisodeSyncChange::Upsert {
                    modified_at: modified_at.unwrap_or(episode.start_time),
                    episode: Box::new(episode),
                });
                row_index += 1;
            }

            crate::storage::tag_operations::hydrate_episode_tags(conn, &mut episodes).await?;
            for (index, hydrated) in upsert_indices.into_iter().zip(episodes) {
                if let EpisodeSyncChange::Upsert { episode, .. } = &mut page[index] {
                    episode.tags = hydrated.tags;
                }
            }

            info!("Found {} episode changes since {}", page.len(), since);
            Ok(page)
        })
        .await
    }
}
