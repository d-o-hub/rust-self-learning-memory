//! Pattern storage operations for redb cache

use crate::{
    EMBEDDINGS_TABLE, EPISODE_PATTERN_RELATIONSHIPS_TABLE, Error, PATTERNS_TABLE, RedbStorage,
};
use do_memory_core::{Pattern, PatternScan, RejectedPattern, Result, episode::PatternId};
use redb::{ReadableDatabase, ReadableTable};
use std::sync::Arc;
use tracing::debug;
use tracing::info;

use crate::episodes::RedbQuery;

impl RedbStorage {
    /// Store a pattern in cache
    pub async fn store_pattern(&self, pattern: &Pattern) -> Result<()> {
        debug!("Storing pattern in cache: {}", pattern.id());
        let db = Arc::clone(&self.db);
        let pattern_id = pattern.id().to_string();
        let pattern_bytes = postcard::to_allocvec(pattern)
            .map_err(|e| Error::Storage(format!("Failed to serialize pattern: {}", e)))?;

        tokio::task::spawn_blocking(move || {
            let write_txn = db
                .begin_write()
                .map_err(|e| Error::Storage(format!("Failed to begin write transaction: {}", e)))?;

            {
                let mut table = write_txn
                    .open_table(PATTERNS_TABLE)
                    .map_err(|e| Error::Storage(format!("Failed to open patterns table: {}", e)))?;

                table
                    .insert(pattern_id.as_str(), pattern_bytes.as_slice())
                    .map_err(|e| Error::Storage(format!("Failed to insert pattern: {}", e)))?;
            }

            write_txn
                .commit()
                .map_err(|e| Error::Storage(format!("Failed to commit transaction: {}", e)))?;

            Ok::<(), Error>(())
        })
        .await
        .map_err(|e| Error::Storage(format!("Task join error: {}", e)))??;

        info!("Successfully cached pattern: {}", pattern.id());
        Ok(())
    }

    /// Retrieve a pattern from cache
    pub async fn get_pattern(&self, pattern_id: PatternId) -> Result<Option<Pattern>> {
        debug!("Retrieving pattern from cache: {}", pattern_id);
        let db = Arc::clone(&self.db);
        let pattern_id_str = pattern_id.to_string();

        tokio::task::spawn_blocking(move || {
            let read_txn = db
                .begin_read()
                .map_err(|e| Error::Storage(format!("Failed to begin read transaction: {}", e)))?;

            let table = read_txn
                .open_table(PATTERNS_TABLE)
                .map_err(|e| Error::Storage(format!("Failed to open patterns table: {}", e)))?;

            match table
                .get(pattern_id_str.as_str())
                .map_err(|e| Error::Storage(format!("Failed to get pattern: {}", e)))?
            {
                Some(bytes_guard) => {
                    let _bytes = bytes_guard.value();
                    let pattern: Pattern =
                        postcard::from_bytes(bytes_guard.value()).map_err(|e| {
                            Error::Storage(format!("Failed to deserialize pattern: {}", e))
                        })?;
                    Ok(Some(pattern))
                }
                None => Ok(None),
            }
        })
        .await
        .map_err(|e| Error::Storage(format!("Task join error: {}", e)))?
    }

    /// Delete a pattern and its derived records from the cache.
    ///
    /// Removes the pattern row, its embedding (`pattern_{id}`), and every
    /// episode-pattern relationship that references the pattern. Deleting a
    /// missing pattern is a no-op.
    pub async fn delete_pattern(&self, pattern_id: PatternId) -> Result<()> {
        debug!("Deleting pattern from cache: {}", pattern_id);
        let db = Arc::clone(&self.db);
        let pattern_id_str = pattern_id.to_string();
        let embedding_key = format!("pattern_{}", pattern_id);

        tokio::task::spawn_blocking(move || {
            let write_txn = db
                .begin_write()
                .map_err(|e| Error::Storage(format!("Failed to begin write transaction: {}", e)))?;

            {
                let mut table = write_txn
                    .open_table(PATTERNS_TABLE)
                    .map_err(|e| Error::Storage(format!("Failed to open patterns table: {}", e)))?;
                table
                    .remove(pattern_id_str.as_str())
                    .map_err(|e| Error::Storage(format!("Failed to remove pattern: {}", e)))?;
            }

            {
                let mut table = write_txn.open_table(EMBEDDINGS_TABLE).map_err(|e| {
                    Error::Storage(format!("Failed to open embeddings table: {}", e))
                })?;
                table
                    .remove(embedding_key.as_str())
                    .map_err(|e| Error::Storage(format!("Failed to remove embedding: {}", e)))?;
            }

            {
                let mut table = write_txn
                    .open_table(EPISODE_PATTERN_RELATIONSHIPS_TABLE)
                    .map_err(|e| {
                        Error::Storage(format!(
                            "Failed to open episode-pattern relationships table: {}",
                            e
                        ))
                    })?;

                let mut stale_keys = Vec::new();
                {
                    let read = table.iter().map_err(|e| {
                        Error::Storage(format!("Failed to iterate relationships: {}", e))
                    })?;
                    for item in read {
                        let (key, value) = item.map_err(|e| {
                            Error::Storage(format!("Failed to read relationship: {}", e))
                        })?;
                        let relationship: do_memory_core::episode::EpisodePatternRelationship =
                            postcard::from_bytes(value.value()).map_err(|e| {
                                Error::Storage(format!("Failed to deserialize relationship: {}", e))
                            })?;
                        if relationship.pattern_id == pattern_id {
                            stale_keys.push(key.value().to_string());
                        }
                    }
                }

                for key in stale_keys {
                    table.remove(key.as_str()).map_err(|e| {
                        Error::Storage(format!("Failed to remove relationship: {}", e))
                    })?;
                }
            }

            write_txn
                .commit()
                .map_err(|e| Error::Storage(format!("Failed to commit transaction: {}", e)))?;

            Ok::<(), Error>(())
        })
        .await
        .map_err(|e| Error::Storage(format!("Task join error: {}", e)))??;

        info!("Successfully deleted pattern from cache: {}", pattern_id);
        Ok(())
    }

    /// Get all patterns from cache (with optional limit).
    ///
    /// Tolerant on purpose: a row this cache cannot decode is skipped so one
    /// stale entry cannot break listing (#831). Callers that must not lose a row
    /// use [`scan_all_patterns`](Self::scan_all_patterns).
    pub async fn get_all_patterns(&self, query: &RedbQuery) -> Result<Vec<Pattern>> {
        let scan = self.scan_all_patterns(query).await?;
        if !scan.rejected.is_empty() {
            debug!(
                "Skipped {} undecodable pattern cache entries",
                scan.rejected.len()
            );
        }
        Ok(scan.patterns)
    }

    /// Every pattern in the cache, plus the rows that could not be decoded.
    ///
    /// The rejected rows name their key and the decode failure, never the stored
    /// bytes. A caller that publishes a copy of this cache — the backup export —
    /// treats a non-empty list as an incomplete read.
    pub async fn scan_all_patterns(&self, query: &RedbQuery) -> Result<PatternScan> {
        debug!("Scanning every pattern in the cache");
        let db = Arc::clone(&self.db);
        let limit = query.limit;

        tokio::task::spawn_blocking(move || {
            let read_txn = db
                .begin_read()
                .map_err(|e| Error::Storage(format!("Failed to begin read transaction: {}", e)))?;

            let table = read_txn
                .open_table(PATTERNS_TABLE)
                .map_err(|e| Error::Storage(format!("Failed to open patterns table: {}", e)))?;

            let mut scan = PatternScan::new();
            let iter = table
                .iter()
                .map_err(|e| Error::Storage(format!("Failed to iterate patterns: {}", e)))?;

            for (count, result) in iter.enumerate() {
                if let Some(max) = limit {
                    if count >= max {
                        break;
                    }
                }

                let (key_guard, bytes_guard) = result
                    .map_err(|e| Error::Storage(format!("Failed to read pattern entry: {}", e)))?;

                // An unreadable row (e.g. pre-v4 internally-tagged postcard) is
                // reported to the caller instead of failing the whole scan: the
                // tolerant list drops it, the strict one hands it back (#831).
                match postcard::from_bytes::<Pattern>(bytes_guard.value()) {
                    Ok(pattern) => scan.patterns.push(pattern),
                    Err(error) => scan
                        .rejected
                        .push(RejectedPattern::new(key_guard.value(), error.to_string())),
                }
            }

            Ok(scan)
        })
        .await
        .map_err(|e| Error::Storage(format!("Task join error: {}", e)))?
    }
}

#[cfg(test)]
mod pattern_persistence_tests {
    use super::*;
    use do_memory_core::StorageBackend;
    use do_memory_core::patterns::PatternEffectiveness;
    use do_memory_core::types::{ComplexityLevel, TaskContext};
    use uuid::Uuid;

    fn sample_pattern() -> Pattern {
        let context = TaskContext {
            language: Some("rust".to_string()),
            framework: Some("tokio".to_string()),
            complexity: ComplexityLevel::Moderate,
            domain: "cli".to_string(),
            tags: vec!["regression".to_string()],
        };
        Pattern::ToolSequence {
            id: Uuid::new_v4(),
            tools: vec!["cargo".to_string(), "test".to_string()],
            context,
            success_rate: 1.0,
            avg_latency: chrono::Duration::milliseconds(10),
            occurrence_count: 1,
            effectiveness: PatternEffectiveness::new(),
        }
    }

    /// Issue #831: patterns must survive postcard serialize + get_all_patterns.
    #[tokio::test]
    async fn store_and_list_patterns_across_trait() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("patterns.redb");
        let storage = RedbStorage::new(&path).await.expect("open redb");

        let pattern = sample_pattern();
        let id = pattern.id();
        storage.store_pattern(&pattern).await.expect("store");

        // Via concrete API
        let listed = storage
            .get_all_patterns(&RedbQuery::default())
            .await
            .expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id(), id);

        // Via StorageBackend trait (what memory-core uses for CLI list)
        let via_trait = StorageBackend::get_all_patterns(&storage)
            .await
            .expect("trait list");
        assert_eq!(via_trait.len(), 1);
        assert_eq!(via_trait[0].id(), id);
    }

    /// Issue #1385: an undecodable row is reported by the strict scan and skipped
    /// by the tolerant list, so a backup can refuse an incomplete read.
    #[tokio::test]
    async fn a_strict_scan_reports_a_row_the_tolerant_list_skips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("patterns.redb");
        let storage = RedbStorage::new(&path).await.expect("open redb");

        let pattern = sample_pattern();
        let id = pattern.id();
        storage.store_pattern(&pattern).await.expect("store");
        store_undecodable_row(&storage, "stale-row").await;

        let listed = storage
            .get_all_patterns(&RedbQuery::default())
            .await
            .expect("the tolerant list still answers");
        assert_eq!(listed.len(), 1, "only the readable row is listed");
        assert_eq!(listed[0].id(), id);

        let scan = storage
            .scan_all_patterns(&RedbQuery::default())
            .await
            .expect("the strict scan still answers");
        assert!(!scan.is_complete(), "the scan must report what it refused");
        assert_eq!(scan.patterns.len(), 1);
        assert_eq!(scan.patterns[0].id(), id);
        assert_eq!(scan.rejected.len(), 1);
        assert_eq!(scan.rejected[0].key, "stale-row");
        assert!(
            !scan.rejected[0].reason.is_empty(),
            "the cause is reported, not just the key"
        );
        assert!(
            !scan.rejected[0].reason.contains("stale-row"),
            "the reason names the failure, not the stored bytes"
        );

        // The trait is the only path the CLI has, so it must answer the same way.
        let via_trait = StorageBackend::scan_all_patterns(&storage)
            .await
            .expect("trait scan");
        assert_eq!(via_trait.rejected.len(), 1);
        assert_eq!(via_trait.patterns.len(), 1);
    }

    /// Deletion must remove the derived embedding and episode-pattern links so a
    /// decayed pattern cannot come back through either path.
    #[tokio::test]
    async fn delete_pattern_removes_pattern_embedding_and_relationship() {
        use do_memory_core::embeddings::EmbeddingStorageBackend;
        use do_memory_core::episode::{
            EpisodePatternRelationship, RelationshipMetadata, RelationshipType,
        };
        use uuid::Uuid;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("delete.redb");
        let storage = RedbStorage::new(&path).await.expect("open redb");

        let pattern = sample_pattern();
        let id = pattern.id();
        storage.store_pattern(&pattern).await.expect("store");
        storage
            .store_pattern_embedding(id, vec![0.1, 0.2, 0.3])
            .await
            .expect("store embedding");

        let episode_id = Uuid::new_v4();
        let relationship = EpisodePatternRelationship::new(
            episode_id,
            id,
            RelationshipType::References,
            RelationshipMetadata::default(),
        );
        storage
            .store_episode_pattern_relationship(&relationship)
            .await
            .expect("store relationship");

        storage.delete_pattern(id).await.expect("delete pattern");

        assert!(storage.get_pattern(id).await.expect("get").is_none());
        assert!(
            storage
                .get_pattern_embedding(id)
                .await
                .expect("get embedding")
                .is_none()
        );
        assert_eq!(
            storage
                .get_episode_pattern_relationships(episode_id)
                .await
                .expect("get relationships")
                .len(),
            0
        );

        // Deleting again is a no-op, so a retried decay succeeds.
        storage.delete_pattern(id).await.expect("idempotent");
    }

    /// Write a patterns row the current `Pattern` layout cannot decode, bypassing
    /// the store path: this is what a pre-v4 row looks like in a live cache.
    async fn store_undecodable_row(storage: &RedbStorage, key: &str) {
        let db = Arc::clone(&storage.db);
        let write_txn = db.begin_write().unwrap();
        {
            let mut table = write_txn.open_table(PATTERNS_TABLE).unwrap();
            table.insert(key, [0xFFu8, 0xFF, 0xFF].as_slice()).unwrap();
        }
        write_txn.commit().unwrap();
    }
}
