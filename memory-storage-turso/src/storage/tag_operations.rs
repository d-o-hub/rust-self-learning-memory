//! Tag operations for episode management
//!
//! Provides functions for managing episode tags including CRUD operations,
//! tag-based queries, and tag statistics.

use crate::storage::transaction_scope::transactional;
use crate::{Error, Result};
use do_memory_core::{Episode, apply_query_limit};
use libsql::Connection;
use std::collections::HashMap;
use uuid::Uuid;

/// Maximum number of tags allowed in a single query to prevent performance issues
const MAX_TAGS_PER_QUERY: usize = 100;

/// Tag statistics
#[derive(Debug, Clone)]
pub struct TagStats {
    pub tag: String,
    pub usage_count: i64,
    pub first_used: i64,
    pub last_used: i64,
}

/// Replace an episode's tags with `tags`, inside the caller's transaction.
///
/// Deletes every existing row for the episode and inserts the new set (plus the
/// `tag_metadata` counters), leaving transaction control to the caller: episode
/// writes run this in the same transaction that commits the episode row and its
/// revision, so a failing tag write rolls all three back (issue #1418, mirroring
/// #1088's rollback contract for the standalone helper).
///
/// An empty `tags` slice therefore *clears* the tag set - a successful episode
/// write always defines the complete set.
///
/// Note: a duplicated tag in `tags` violates the `episode_tags` primary key and
/// fails the whole replacement; callers pass the tag set of one episode, so
/// duplicates are treated as invalid input rather than silently deduplicated.
pub(crate) async fn replace_episode_tags(
    conn: &Connection,
    episode_id: &Uuid,
    tags: &[String],
) -> Result<()> {
    let episode_id_str = episode_id.to_string();

    conn.execute(
        "DELETE FROM episode_tags WHERE episode_id = ?",
        libsql::params![episode_id_str.clone()],
    )
    .await
    .map_err(|e| Error::Storage(format!("Failed to delete existing tags: {}", e)))?;

    let now = chrono::Utc::now().timestamp();
    for tag in tags {
        conn.execute(
            "INSERT INTO episode_tags (episode_id, tag, created_at) VALUES (?, ?, ?)",
            libsql::params![episode_id_str.clone(), tag.clone(), now],
        )
        .await
        .map_err(|e| Error::Storage(format!("Failed to insert tag: {}", e)))?;

        conn.execute(
            r#"
                INSERT INTO tag_metadata (tag, usage_count, first_used, last_used)
                VALUES (?, 1, ?, ?)
                ON CONFLICT(tag) DO UPDATE SET
                    usage_count = usage_count + 1,
                    last_used = ?
                "#,
            libsql::params![tag.clone(), now, now, now],
        )
        .await
        .map_err(|e| Error::Storage(format!("Failed to update tag metadata: {}", e)))?;
    }

    Ok(())
}

/// Save tags for an episode (replaces existing tags)
///
/// This function:
/// 1. Deletes all existing tags for the episode
/// 2. Inserts new tags
/// 3. Updates tag metadata (usage counts, timestamps)
///
/// All statements run inside a single transaction scope
/// (`crate::storage::transaction_scope::transactional`): they are committed together,
/// and any failing statement - or any `?` early return - rolls the whole replacement
/// back so the previous tag set stays intact and the connection is left with no open
/// transaction.
///
/// Note: a duplicated tag in `tags` violates the `episode_tags` primary key and fails
/// the whole replacement; callers pass the tag set of one episode, so duplicates are
/// treated as invalid input rather than silently deduplicated.
pub async fn save_episode_tags(
    conn: &Connection,
    episode_id: &Uuid,
    tags: &[String],
) -> Result<()> {
    transactional(conn, replace_episode_tags(conn, episode_id, tags)).await
}

/// Get all tags for an episode
pub async fn get_episode_tags(conn: &Connection, episode_id: &Uuid) -> Result<Vec<String>> {
    let episode_id_str = episode_id.to_string();

    let stmt = conn
        .prepare("SELECT tag FROM episode_tags WHERE episode_id = ? ORDER BY tag")
        .await
        .map_err(|e| Error::Storage(format!("Failed to prepare query: {}", e)))?;

    let mut rows = stmt
        .query(libsql::params![episode_id_str])
        .await
        .map_err(|e| Error::Storage(format!("Failed to query tags: {}", e)))?;

    let mut tags = Vec::new();
    while let Some(row) = rows
        .next()
        .await
        .map_err(|e| Error::Storage(format!("Failed to fetch row: {}", e)))?
    {
        let tag: String = row
            .get(0)
            .map_err(|e| Error::Storage(format!("Failed to get tag: {}", e)))?;
        tags.push(tag);
    }

    Ok(tags)
}

/// Tags for every requested episode id, keyed by id.
///
/// One bounded query per chunk of ids (the SQLite variable limit is 999, and a
/// modification page may hold up to 1000 episodes), so paged and batch reads
/// hydrate tags without one round trip per episode (issue #1419).
///
/// Ids without tags are absent from the map. A tag-read failure is returned as an
/// error: an empty tag set must never stand in for a failed read.
pub(crate) async fn episode_tags_for_ids(
    conn: &Connection,
    ids: &[Uuid],
) -> Result<HashMap<Uuid, Vec<String>>> {
    const MAX_IDS_PER_QUERY: usize = 500;

    let mut tags_by_id: HashMap<Uuid, Vec<String>> = HashMap::new();
    for chunk in ids.chunks(MAX_IDS_PER_QUERY) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let sql = format!(
            "SELECT episode_id, tag FROM episode_tags WHERE episode_id IN ({placeholders}) ORDER BY episode_id, tag"
        );
        let params: Vec<libsql::Value> = chunk
            .iter()
            .map(|id| libsql::Value::Text(id.to_string()))
            .collect();

        let mut rows = conn
            .query(&sql, libsql::params_from_iter(params))
            .await
            .map_err(|e| Error::Storage(format!("Failed to query episode tags: {}", e)))?;

        while let Some(row) = rows
            .next()
            .await
            .map_err(|e| Error::Storage(format!("Failed to fetch episode tag row: {}", e)))?
        {
            let episode_id: String = row
                .get(0)
                .map_err(|e| Error::Storage(format!("Failed to read tag episode id: {}", e)))?;
            let tag: String = row
                .get(1)
                .map_err(|e| Error::Storage(format!("Failed to read tag: {}", e)))?;
            let episode_id = Uuid::parse_str(&episode_id).map_err(|e| {
                Error::Storage(format!(
                    "Failed to parse tag episode id '{}': {}",
                    episode_id, e
                ))
            })?;
            tags_by_id.entry(episode_id).or_default().push(tag);
        }
    }

    Ok(tags_by_id)
}

/// Assign every episode's normalized tags in place (issue #1419).
///
/// One bounded lookup for the whole slice, then a per-episode assignment, so a
/// page or batch read costs the same number of queries regardless of its size.
pub(crate) async fn hydrate_episode_tags(
    conn: &Connection,
    episodes: &mut [Episode],
) -> Result<()> {
    let ids: Vec<Uuid> = episodes.iter().map(|episode| episode.episode_id).collect();
    let mut tags_by_id = episode_tags_for_ids(conn, &ids).await?;
    for episode in episodes.iter_mut() {
        episode.tags = tags_by_id.remove(&episode.episode_id).unwrap_or_default();
    }
    Ok(())
}

/// Delete specific tags from an episode
///
/// Runs in its own transaction scope, so a failing statement can neither remove part of
/// the requested tag set nor leave the connection in an open transaction.
///
/// The caller must not hold an open transaction on `conn` (SQLite rejects the nested
/// `BEGIN`), which matches every call site in this crate.
pub async fn delete_episode_tags(
    conn: &Connection,
    episode_id: &Uuid,
    tags: &[String],
) -> Result<()> {
    if tags.is_empty() {
        return Ok(());
    }

    let episode_id_str = episode_id.to_string();

    // Build placeholders for IN clause
    let placeholders = tags.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let query = format!(
        "DELETE FROM episode_tags WHERE episode_id = ? AND tag IN ({})",
        placeholders
    );

    // Build params: episode_id + tags
    let mut params: Vec<libsql::Value> = vec![episode_id_str.into()];
    params.extend(tags.iter().map(|t| t.clone().into()));

    transactional(conn, async move {
        conn.execute(&query, libsql::params_from_iter(params))
            .await
            .map_err(|e| Error::Storage(format!("Failed to delete tags: {}", e)))?;

        // Note: We don't decrement usage_count in tag_metadata to keep historical stats

        Ok(())
    })
    .await
}

/// Find episodes that have any of the specified tags (OR logic)
pub async fn find_episodes_by_tags_or(
    conn: &Connection,
    tags: &[String],
    limit: Option<usize>,
) -> Result<Vec<Uuid>> {
    if tags.is_empty() {
        return Ok(Vec::new());
    }

    // Safety: limit the number of tags to prevent extremely large queries
    let tags = if tags.len() > MAX_TAGS_PER_QUERY {
        &tags[..MAX_TAGS_PER_QUERY]
    } else {
        tags
    };

    let placeholders = tags.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let effective_limit = apply_query_limit(limit);

    let query = format!(
        "SELECT DISTINCT episode_id FROM episode_tags WHERE tag IN ({}) ORDER BY created_at DESC LIMIT ?",
        placeholders
    );

    // Build params: tags + limit
    let mut params: Vec<libsql::Value> = tags.iter().map(|t| t.clone().into()).collect();
    params.push((effective_limit as i64).into());

    let stmt = conn
        .prepare(&query)
        .await
        .map_err(|e| Error::Storage(format!("Failed to prepare query: {}", e)))?;

    let mut rows = stmt
        .query(libsql::params_from_iter(params))
        .await
        .map_err(|e| Error::Storage(format!("Failed to query episodes: {}", e)))?;

    let mut episode_ids = Vec::new();
    while let Some(row) = rows
        .next()
        .await
        .map_err(|e| Error::Storage(format!("Failed to fetch row: {}", e)))?
    {
        let id_str: String = row
            .get(0)
            .map_err(|e| Error::Storage(format!("Failed to get episode_id: {}", e)))?;
        let id =
            Uuid::parse_str(&id_str).map_err(|e| Error::Storage(format!("Invalid UUID: {}", e)))?;
        episode_ids.push(id);
    }

    Ok(episode_ids)
}

/// Find episodes that have all of the specified tags (AND logic)
pub async fn find_episodes_by_tags_and(
    conn: &Connection,
    tags: &[String],
    limit: Option<usize>,
) -> Result<Vec<Uuid>> {
    if tags.is_empty() {
        return Ok(Vec::new());
    }

    // Safety: limit the number of tags
    let tags = if tags.len() > MAX_TAGS_PER_QUERY {
        &tags[..MAX_TAGS_PER_QUERY]
    } else {
        tags
    };

    let tag_count = tags.len();
    let placeholders = tags.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let effective_limit = apply_query_limit(limit);

    // Query: Find episodes that have all specified tags
    let query = format!(
        r#"
        SELECT episode_id
        FROM episode_tags
        WHERE tag IN ({})
        GROUP BY episode_id
        HAVING COUNT(DISTINCT tag) = ?
        ORDER BY MAX(created_at) DESC
        LIMIT ?
        "#,
        placeholders
    );

    let mut params: Vec<libsql::Value> = tags.iter().map(|t| t.clone().into()).collect();
    params.push((tag_count as i64).into());
    params.push((effective_limit as i64).into());

    let stmt = conn
        .prepare(&query)
        .await
        .map_err(|e| Error::Storage(format!("Failed to prepare query: {}", e)))?;

    let mut rows = stmt
        .query(libsql::params_from_iter(params))
        .await
        .map_err(|e| Error::Storage(format!("Failed to query episodes: {}", e)))?;

    let mut episode_ids = Vec::new();
    while let Some(row) = rows
        .next()
        .await
        .map_err(|e| Error::Storage(format!("Failed to fetch row: {}", e)))?
    {
        let id_str: String = row
            .get(0)
            .map_err(|e| Error::Storage(format!("Failed to get episode_id: {}", e)))?;
        let id =
            Uuid::parse_str(&id_str).map_err(|e| Error::Storage(format!("Invalid UUID: {}", e)))?;
        episode_ids.push(id);
    }

    Ok(episode_ids)
}

/// Get all unique tags in the system
pub async fn get_all_tags(conn: &Connection) -> Result<Vec<String>> {
    let stmt = conn
        .prepare("SELECT tag FROM tag_metadata ORDER BY tag")
        .await
        .map_err(|e| Error::Storage(format!("Failed to prepare query: {}", e)))?;

    let mut rows = stmt
        .query(())
        .await
        .map_err(|e| Error::Storage(format!("Failed to query tags: {}", e)))?;

    let mut tags = Vec::new();
    while let Some(row) = rows
        .next()
        .await
        .map_err(|e| Error::Storage(format!("Failed to fetch row: {}", e)))?
    {
        let tag: String = row
            .get(0)
            .map_err(|e| Error::Storage(format!("Failed to get tag: {}", e)))?;
        tags.push(tag);
    }

    Ok(tags)
}

/// Get statistics for all tags
pub async fn get_tag_statistics(conn: &Connection) -> Result<HashMap<String, TagStats>> {
    let stmt = conn
        .prepare("SELECT tag, usage_count, first_used, last_used FROM tag_metadata ORDER BY usage_count DESC")
        .await
        .map_err(|e| Error::Storage(format!("Failed to prepare query: {}", e)))?;

    let mut rows = stmt
        .query(())
        .await
        .map_err(|e| Error::Storage(format!("Failed to query tag statistics: {}", e)))?;

    let mut stats = HashMap::new();
    while let Some(row) = rows
        .next()
        .await
        .map_err(|e| Error::Storage(format!("Failed to fetch row: {}", e)))?
    {
        let tag: String = row
            .get(0)
            .map_err(|e| Error::Storage(format!("Failed to get tag: {}", e)))?;
        let usage_count: i64 = row
            .get(1)
            .map_err(|e| Error::Storage(format!("Failed to get usage_count: {}", e)))?;
        let first_used: i64 = row
            .get(2)
            .map_err(|e| Error::Storage(format!("Failed to get first_used: {}", e)))?;
        let last_used: i64 = row
            .get(3)
            .map_err(|e| Error::Storage(format!("Failed to get last_used: {}", e)))?;

        stats.insert(
            tag.clone(),
            TagStats {
                tag,
                usage_count,
                first_used,
                last_used,
            },
        );
    }

    Ok(stats)
}

#[cfg(test)]
#[path = "tag_operations_tests.rs"]
mod tests;
