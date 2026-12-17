//! Table clearing operations for RedbStorage
//!
//! Clearing is split into an *explicit* operator action
//! ([`RedbStorage::reset_all_tables`]) and the single internal implementation
//! ([`RedbStorage::clear_all_tables`]) it delegates to. Nothing in the open or
//! schema-inspection path clears data any more (issue #1069).

use super::super::{
    EMBEDDINGS_TABLE, EPISODE_PATTERN_RELATIONSHIPS_TABLE, EPISODE_REVISIONS_TABLE, EPISODES_TABLE,
    HEURISTICS_TABLE, METADATA_TABLE, PATTERNS_TABLE, PROCEDURAL_TABLE,
    RECOMMENDATION_EPISODE_INDEX_TABLE, RECOMMENDATION_FEEDBACK_TABLE,
    RECOMMENDATION_SESSIONS_TABLE, RELATIONSHIPS_TABLE, SUMMARIES_TABLE, with_db_timeout,
};
use crate::RedbStorage;
use do_memory_core::{Error, Result};
use redb::ReadableTable;
use std::sync::Arc;
use tracing::{info, warn};

impl RedbStorage {
    /// **Destructive, explicit operator action.**
    ///
    /// Erases every row from every table (episodes, patterns, heuristics,
    /// embeddings, metadata, summaries, relationships, recommendation sessions,
    /// feedback and episode index, procedural data), clears the in-memory
    /// cache, then records the current schema version and rebuilds the derived
    /// indexes.
    ///
    /// All user data is permanently lost. This is the only supported path that
    /// clears every table; it is never invoked implicitly by opening a
    /// database. Call it deliberately, after taking a backup, when a schema
    /// mismatch must be resolved by discarding data.
    pub async fn reset_all_tables(&self) -> Result<()> {
        warn!(
            path = %self.path.display(),
            "reset_all_tables: permanently erasing every table (explicit operator reset)"
        );

        self.clear_all_tables().await?;
        self.store_schema_version().await?;
        self.rebuild_indexes().await?;

        info!("Explicit reset complete; database now records the current schema version");
        Ok(())
    }

    /// Clear all tables (internal implementation used only by explicit resets).
    pub(super) async fn clear_all_tables(&self) -> Result<()> {
        info!("Clearing all tables (explicit reset)");

        let db = Arc::clone(&self.db);

        with_db_timeout(move || {
            let write_txn = db
                .begin_write()
                .map_err(|e| Error::Storage(format!("Failed to begin write transaction: {}", e)))?;

            {
                // Clear each table by removing all entries
                Self::clear_table_entries(&write_txn, EPISODES_TABLE, "episodes")?;
                {
                    // `episode_revisions` is `(&str, i64)`, so it needs its own
                    // clearing pass rather than `clear_table_entries`.
                    let mut revisions =
                        write_txn.open_table(EPISODE_REVISIONS_TABLE).map_err(|e| {
                            Error::Storage(format!("Failed to open episode_revisions table: {}", e))
                        })?;
                    let keys = Self::collect_keys(
                        "episode_revisions",
                        revisions.iter().map_err(|e| {
                            Error::Storage(format!("Failed to iterate episode_revisions: {}", e))
                        })?,
                        |(key, _value)| key.value().to_string(),
                    )?;
                    for key in keys {
                        revisions.remove(key.as_str()).map_err(|e| {
                            Error::Storage(format!("Failed to remove episode_revisions key: {}", e))
                        })?;
                    }
                }
                Self::clear_table_entries(&write_txn, PATTERNS_TABLE, "patterns")?;
                Self::clear_table_entries(&write_txn, HEURISTICS_TABLE, "heuristics")?;
                Self::clear_table_entries(&write_txn, EMBEDDINGS_TABLE, "embeddings")?;
                Self::clear_table_entries(&write_txn, METADATA_TABLE, "metadata")?;
                Self::clear_table_entries(&write_txn, SUMMARIES_TABLE, "summaries")?;
                Self::clear_table_entries(&write_txn, RELATIONSHIPS_TABLE, "relationships")?;
                Self::clear_table_entries(
                    &write_txn,
                    EPISODE_PATTERN_RELATIONSHIPS_TABLE,
                    "episode_pattern_relationships",
                )?;
                Self::clear_table_entries(
                    &write_txn,
                    RECOMMENDATION_SESSIONS_TABLE,
                    "recommendation_sessions",
                )?;
                Self::clear_table_entries(
                    &write_txn,
                    RECOMMENDATION_FEEDBACK_TABLE,
                    "recommendation_feedback",
                )?;
                Self::clear_table_entries_str(
                    &write_txn,
                    RECOMMENDATION_EPISODE_INDEX_TABLE,
                    "recommendation_episode_index",
                )?;
                Self::clear_table_entries(&write_txn, PROCEDURAL_TABLE, "procedural")?;
            }

            write_txn
                .commit()
                .map_err(|e| Error::Storage(format!("Failed to commit transaction: {}", e)))?;

            Ok::<(), Error>(())
        })
        .await?;

        // Also clear the in-memory cache
        self.cache.clear().await;

        info!("Successfully cleared all tables");
        Ok(())
    }

    /// **Destructive.** Clear all cached data (use with caution!).
    ///
    /// Retained for backward compatibility; it delegates to the same single
    /// clearing implementation as [`RedbStorage::reset_all_tables`], so it
    /// erases every table, not just cached rows. Prefer `reset_all_tables`,
    /// which also records the current schema version.
    pub async fn clear_all(&self) -> Result<()> {
        info!("Clearing all cached data from redb");
        self.clear_all_tables().await?;
        info!("Successfully cleared all cached data");
        Ok(())
    }

    /// Every key `items` yields, or the first error with the table named.
    ///
    /// Collecting the keys *before* touching the table means a read that fails
    /// halfway aborts the transaction instead of committing a half-cleared one
    /// (issue #1391): redb runs an iterator error through the item, not through
    /// the `iter()` call, so the items must be handled fallibly too.
    fn collect_keys<K, E>(
        table_name: &str,
        items: impl Iterator<Item = std::result::Result<K, E>>,
        key_of: impl Fn(K) -> String,
    ) -> Result<Vec<String>>
    where
        E: std::fmt::Display,
    {
        items
            .map(|item| {
                let entry = item.map_err(|e| {
                    Error::Storage(format!("Failed to read {} entry: {}", table_name, e))
                })?;
                Ok(key_of(entry))
            })
            .collect::<Result<Vec<String>>>()
    }

    /// Helper to clear all entries from a table with string key and byte value
    fn clear_table_entries(
        write_txn: &redb::WriteTransaction,
        table_def: redb::TableDefinition<&str, &[u8]>,
        table_name: &str,
    ) -> Result<()> {
        let mut table = write_txn
            .open_table(table_def)
            .map_err(|e| Error::Storage(format!("Failed to open {} table: {}", table_name, e)))?;
        let keys = Self::collect_keys(
            table_name,
            table
                .iter()
                .map_err(|e| Error::Storage(format!("Failed to iterate {}: {}", table_name, e)))?,
            |(key, _value)| key.value().to_string(),
        )?;
        for key in keys {
            table.remove(key.as_str()).map_err(|e| {
                Error::Storage(format!("Failed to remove {} key: {}", table_name, e))
            })?;
        }
        Ok(())
    }

    /// Helper to clear all entries from a table with string key and string value
    fn clear_table_entries_str(
        write_txn: &redb::WriteTransaction,
        table_def: redb::TableDefinition<&str, &str>,
        table_name: &str,
    ) -> Result<()> {
        let mut table = write_txn
            .open_table(table_def)
            .map_err(|e| Error::Storage(format!("Failed to open {} table: {}", table_name, e)))?;
        let keys = Self::collect_keys(
            table_name,
            table
                .iter()
                .map_err(|e| Error::Storage(format!("Failed to iterate {}: {}", table_name, e)))?,
            |(key, _value)| key.value().to_string(),
        )?;
        for key in keys {
            table.remove(key.as_str()).map_err(|e| {
                Error::Storage(format!("Failed to remove {} key: {}", table_name, e))
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue #1391: an iterator error is a read failure, not an entry to skip.
    /// The collector names the table so the operator can see which pass failed,
    /// and it fails on the first one instead of returning a short key list the
    /// caller would clear around.
    #[test]
    fn collect_keys_propagates_an_item_error_with_the_table_name() {
        let items = vec![
            Ok(("first", ())),
            Err(Error::Storage("simulated read failure".to_string())),
            Ok(("third", ())),
        ];
        let error =
            RedbStorage::collect_keys("patterns", items.into_iter(), |(key, ())| key.to_string())
                .expect_err("an unreadable entry must fail the collection");
        let message = error.to_string();
        assert!(message.contains("patterns"), "table not named: {message}");
        assert!(
            message.contains("simulated read failure"),
            "cause not carried: {message}"
        );
    }

    #[test]
    fn collect_keys_returns_every_key_in_order_when_the_read_succeeds() {
        let items: Vec<std::result::Result<(&str, ()), Error>> =
            vec![Ok(("first", ())), Ok(("second", ()))];
        let keys =
            RedbStorage::collect_keys("metadata", items.into_iter(), |(key, ())| key.to_string())
                .expect("a healthy read collects");
        assert_eq!(keys, vec!["first".to_string(), "second".to_string()]);
    }

    /// The clearing pass collects every key before it removes one, so a failure
    /// aborts the transaction. This pins the guarantee that an aborted clear
    /// leaves the earlier tables untouched (issue #1391, acceptance 2).
    #[tokio::test]
    async fn an_aborted_clear_transaction_keeps_the_rows_it_had_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("abort.redb");
        let storage = RedbStorage::new(&path).await.expect("open redb");
        let episode = do_memory_core::Episode::new(
            "kept".to_string(),
            do_memory_core::TaskContext::default(),
            do_memory_core::TaskType::Testing,
        );
        storage.store_episode(&episode).await.expect("seed");

        {
            let db = Arc::clone(&storage.db);
            let outcome: Result<()> = tokio::task::spawn_blocking(move || {
                let write_txn = db
                    .begin_write()
                    .map_err(|e| Error::Storage(format!("begin: {e}")))?;
                {
                    let mut table = write_txn
                        .open_table(EPISODES_TABLE)
                        .map_err(|e| Error::Storage(format!("open: {e}")))?;
                    let keys = RedbStorage::collect_keys(
                        "episodes",
                        table
                            .iter()
                            .map_err(|e| Error::Storage(format!("iterate: {e}")))?,
                        |(key, _value)| key.value().to_string(),
                    )?;
                    for key in keys {
                        table
                            .remove(key.as_str())
                            .map_err(|e| Error::Storage(format!("remove: {e}")))?;
                    }
                }
                // A later table fails to read: the pass returns before the commit.
                Err::<(), Error>(Error::Storage(
                    "simulated failure after the episodes table was cleared".to_string(),
                ))
            })
            .await
            .expect("join");
            assert!(outcome.is_err(), "the pass must fail");
        }

        let survived = storage
            .get_episode(episode.episode_id)
            .await
            .expect("read after the aborted clear");
        assert!(
            survived.is_some(),
            "an uncommitted clear must not erase the rows it removed"
        );
    }

    /// Both public paths still clear populated storage and leave it usable
    /// (issue #1391, acceptance 3).
    #[tokio::test]
    async fn both_public_clear_paths_empty_populated_storage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clear.redb");
        let storage = RedbStorage::new(&path).await.expect("open redb");
        let episode = do_memory_core::Episode::new(
            "cleared".to_string(),
            do_memory_core::TaskContext::default(),
            do_memory_core::TaskType::Testing,
        );
        storage.store_episode(&episode).await.expect("seed");

        storage.reset_all_tables().await.expect("explicit reset");
        assert!(
            storage
                .get_episode(episode.episode_id)
                .await
                .expect("read after reset")
                .is_none(),
            "reset must erase the episode"
        );

        storage.store_episode(&episode).await.expect("seed again");
        storage.clear_all().await.expect("legacy clear");
        assert!(
            storage
                .get_episode(episode.episode_id)
                .await
                .expect("read after clear")
                .is_none(),
            "the legacy path clears the same tables"
        );
        // The store stays usable after both paths.
        storage
            .store_episode(&episode)
            .await
            .expect("usable after clear");
    }
}
