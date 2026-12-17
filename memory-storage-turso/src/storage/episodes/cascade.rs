//! Dependent rows removed with an episode (issue #1382).
//!
//! The schema declares `FOREIGN KEY … ON DELETE CASCADE` on the tables that
//! reference an episode, and on the bundled local engine those cascades do fire:
//! `libsql-ffi` compiles `SQLite` with `-DSQLITE_DEFAULT_FOREIGN_KEYS=1`, so a
//! connection of this store reports `PRAGMA foreign_keys = 1`. Nothing in this
//! crate sets that pragma, which is the point - the guarantee comes from a build
//! flag of the bundled engine, not from anything a deployment controls, and a
//! server or a differently built client could report 0.
//!
//! Two things a cascade can never cover, which is why the deletion does not
//! depend on it:
//!
//! - Embedding rows declare no foreign key at all, so their cleanup is always
//!   explicit.
//! - A retried deletion whose episode row is already gone has no parent delete
//!   left to cascade from, yet its dependents still have to be reclaimed.
//!
//! Every statement below is a no-op when the cascade already removed the rows,
//! so the explicit path costs nothing when the cascade did fire.

use do_memory_core::{Error, Result};
use libsql::Connection;
use uuid::Uuid;

/// Delete every row that references `episode_id`, inside the caller's transaction.
///
/// # Errors
///
/// Returns [`Error::Storage`] naming the table whose rows could not be removed.
/// The caller rolls the transaction back, so a failed deletion leaves the episode
/// and all of its dependents in place for a retry.
pub(crate) async fn delete_episode_dependents(conn: &Connection, episode_id: &Uuid) -> Result<()> {
    let id = episode_id.to_string();

    // Both endpoints: an incoming edge belongs to the deleted episode just as
    // much as an outgoing one, and removing only `from_episode_id` would leave
    // every dependant still resolving to it.
    delete_rows(
        conn,
        "DELETE FROM episode_relationships WHERE from_episode_id = ? OR to_episode_id = ?",
        "episode relationships",
        &id,
    )
    .await?;

    delete_rows(
        conn,
        "DELETE FROM episode_pattern_relationships WHERE episode_id = ?",
        "episode-pattern relationships",
        &id,
    )
    .await?;

    delete_rows(
        conn,
        "DELETE FROM episode_summaries WHERE episode_id = ?",
        "episode summaries",
        &id,
    )
    .await?;

    delete_rows(
        conn,
        "DELETE FROM episode_tags WHERE episode_id = ?",
        "episode tags",
        &id,
    )
    .await?;

    delete_episode_embeddings(conn, &id).await?;

    Ok(())
}

/// Delete the episode's vectors under every key layout the store can hold.
///
/// Two layouts reach these tables. The identity-scoped one written by
/// `EmbeddingStorageAdapter` keys the vector
/// `emb_v1:<provider>#r<revision>:episode:<id>`. The legacy
/// `EmbeddingStorageBackend` one keys it by the bare episode id under
/// `item_type = 'episode'`. A revision bump changes the prefix of the first, so
/// both are matched by shape rather than by one expected suffix.
///
/// Table names come from the schema itself (the dimension-partitioned layout
/// spreads rows over `embeddings_384`, `embeddings_1024`, …), so they are
/// validated against the exact shape this store creates before being interpolated
/// into a statement.
async fn delete_episode_embeddings(conn: &Connection, episode_id: &str) -> Result<()> {
    let scoped_suffix = format!("%:episode:{}", episode_id);
    let sql = |table: &str| format!("DELETE FROM {table} WHERE item_id = ? OR item_id LIKE ?");

    for table in embedding_tables(conn).await? {
        conn.execute(
            &sql(&table),
            libsql::params![episode_id.to_string(), scoped_suffix.clone()],
        )
        .await
        .map_err(|e| {
            Error::Storage(format!(
                "Failed to delete episode embedding for {} from {}: {}",
                episode_id, table, e
            ))
        })?;
    }

    Ok(())
}

/// Names of the embedding tables this schema creates.
async fn embedding_tables(conn: &Connection) -> Result<Vec<String>> {
    const SQL: &str = "SELECT name FROM sqlite_master \
         WHERE type = 'table' AND name LIKE 'embeddings%' ORDER BY name";

    let mut rows = conn
        .query(SQL, ())
        .await
        .map_err(|e| Error::Storage(format!("Failed to list embedding tables: {}", e)))?;

    let mut tables = Vec::new();
    while let Some(row) = rows
        .next()
        .await
        .map_err(|e| Error::Storage(format!("Failed to read embedding table name: {}", e)))?
    {
        let name: String = row
            .get(0)
            .map_err(|e| Error::Storage(format!("Failed to parse embedding table name: {}", e)))?;
        // `embeddings`, or `embeddings_<dimension>`: anything else reached through
        // the LIKE above is not a table this store created, so it is not touched.
        let dimension = name.strip_prefix("embeddings_");
        let known = name == "embeddings"
            || dimension.is_some_and(|suffix| {
                !suffix.is_empty()
                    && suffix
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
            });
        if known {
            tables.push(name);
        }
    }

    Ok(tables)
}

/// Run one dependent-row deletion, naming the table on failure.
async fn delete_rows(conn: &Connection, sql: &str, table: &str, episode_id: &str) -> Result<()> {
    conn.execute(sql, libsql::params![episode_id.to_string()])
        .await
        .map_err(|e| {
            Error::Storage(format!(
                "Failed to delete {} for episode {}: {}",
                table, episode_id, e
            ))
        })?;
    Ok(())
}
