//! Episode modification and deletion watermark bookkeeping.
//!
//! Live writes advance `episode_revisions`; deletes advance the independent
//! `episode_tombstones` row and remove the live revision. Both tables share one
//! monotonic sequence so a recreate always sorts after the delete it follows.

use do_memory_core::{Error, Result};

pub(crate) const EPISODE_REVISION_SELECT: &str = r#"SELECT e.episode_id, e.task_type, e.task_description, e.context,
                   e.start_time, e.end_time, e.steps, e.outcome, e.reward,
                   e.reflection, e.patterns, e.heuristics,
                   COALESCE(e.checkpoints, '[]') AS checkpoints,
                   e.metadata, e.domain, e.language,
                   e.archived_at,
                   COALESCE(e.applied_patterns, '[]') AS applied_patterns,
                   e.salient_features,
                   r.modified_at_ms"#;

/// Build and parameterize a revision keyset query from a base SQL template.
pub(crate) fn revision_keyset_query(
    base_sql: &str,
    since: chrono::DateTime<chrono::Utc>,
    cursor: Option<(chrono::DateTime<chrono::Utc>, uuid::Uuid)>,
    effective_limit: usize,
    watermark_column: &str,
    episode_id_column: &str,
) -> (String, Vec<libsql::Value>) {
    apply_revision_keyset(
        base_sql.to_string(),
        since.timestamp_millis(),
        cursor,
        effective_limit,
        watermark_column,
        episode_id_column,
    )
}

/// Run a keyset query on a pooled connection and pass its rows to `f`.
pub(crate) async fn with_revision_rows<T, F>(
    storage: &crate::TursoStorage,
    sql: &str,
    params: Vec<libsql::Value>,
    query_label: &str,
    f: F,
) -> Result<T>
where
    F: AsyncFnOnce(&libsql::Connection, libsql::Rows) -> Result<T>,
{
    storage
        .with_connection(async |conn| {
            let rows = conn
                .query(sql, libsql::params_from_iter(params))
                .await
                .map_err(|e| Error::Storage(format!("Failed to query {query_label}: {e}")))?;
            f(conn, rows).await
        })
        .await
}

pub(crate) fn apply_revision_keyset(
    mut sql: String,
    since_ms: i64,
    cursor: Option<(chrono::DateTime<chrono::Utc>, uuid::Uuid)>,
    effective_limit: usize,
    watermark_column: &str,
    episode_id_column: &str,
) -> (String, Vec<libsql::Value>) {
    let mut params_vec: Vec<libsql::Value> = vec![since_ms.into()];
    if let Some((cursor_at, cursor_id)) = cursor {
        let cursor_ms = cursor_at.timestamp_millis();
        sql.push_str(&format!(
            " AND ({watermark_column} > ? OR ({watermark_column} = ? AND {episode_id_column} > ?))"
        ));
        params_vec.push(cursor_ms.into());
        params_vec.push(cursor_ms.into());
        params_vec.push(cursor_id.to_string().into());
    }
    sql.push_str(&format!(
        " ORDER BY {watermark_column} ASC, {episode_id_column} ASC LIMIT ?"
    ));
    params_vec.push((effective_limit as i64).into());
    (sql, params_vec)
}

pub(crate) const RECORD_EPISODE_REVISION_SQL: &str = r#"
    INSERT INTO episode_revisions (episode_id, modified_at_ms)
    VALUES (
        ?,
        MAX(
            ?,
            MAX(
                COALESCE((SELECT MAX(modified_at_ms) FROM episode_revisions), 0),
                COALESCE((SELECT MAX(deleted_at_ms) FROM episode_tombstones), 0)
            ) + 1
        )
    )
    ON CONFLICT(episode_id) DO UPDATE SET modified_at_ms = excluded.modified_at_ms
"#;

pub(crate) const RECORD_EPISODE_TOMBSTONE_SQL: &str = r#"
    INSERT INTO episode_tombstones (episode_id, deleted_at_ms)
    VALUES (
        ?,
        MAX(
            ?,
            MAX(
                COALESCE((SELECT MAX(modified_at_ms) FROM episode_revisions), 0),
                COALESCE((SELECT MAX(deleted_at_ms) FROM episode_tombstones), 0)
            ) + 1
        )
    )
    ON CONFLICT(episode_id) DO UPDATE SET deleted_at_ms = excluded.deleted_at_ms
"#;

/// Insert or refresh the modification watermark for a live episode.
pub(crate) async fn record_episode_revision(
    conn: &libsql::Connection,
    episode_id: &str,
    modified_at_ms: i64,
) -> Result<()> {
    conn.execute(
        RECORD_EPISODE_REVISION_SQL,
        libsql::params![episode_id, modified_at_ms],
    )
    .await
    .map_err(|e| Error::Storage(format!("Failed to record episode revision: {}", e)))?;
    Ok(())
}

/// Record a deletion without discarding it when the same id is recreated.
pub(crate) async fn record_episode_tombstone(
    conn: &libsql::Connection,
    episode_id: &str,
    deleted_at_ms: i64,
) -> Result<()> {
    conn.execute(
        RECORD_EPISODE_TOMBSTONE_SQL,
        libsql::params![episode_id, deleted_at_ms],
    )
    .await
    .map_err(|e| Error::Storage(format!("Failed to record episode tombstone: {}", e)))?;
    Ok(())
}

/// Remove the live revision after its deletion tombstone is durable.
pub(crate) async fn forget_episode_revision(
    conn: &libsql::Connection,
    episode_id: &str,
) -> Result<()> {
    const SQL: &str = "DELETE FROM episode_revisions WHERE episode_id = ?";

    conn.execute(SQL, libsql::params![episode_id])
        .await
        .map_err(|e| Error::Storage(format!("Failed to remove episode revision: {}", e)))?;
    Ok(())
}

/// Commit the ordered deletion half of the change stream.
pub(crate) async fn record_episode_deletion(
    conn: &libsql::Connection,
    episode_id: &str,
    deleted_at_ms: i64,
) -> Result<()> {
    record_episode_tombstone(conn, episode_id, deleted_at_ms).await?;
    forget_episode_revision(conn, episode_id).await
}
