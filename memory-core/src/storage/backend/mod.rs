//! Storage backend trait definitions.
//!
//! Unified async interface implemented by Turso, redb, and in-memory backends.
//!
//! Optional operations are gated by [`StorageBackendCapabilities`]: their
//! default implementations return [`Error::CapabilityUnavailable`]
//! instead of a fabricated success, and callers can ask the capability
//! predicate before invoking them.

mod capabilities;
mod pattern_scan;

pub use capabilities::StorageBackendCapabilities;
pub use pattern_scan::{PatternScan, RejectedPattern};

use crate::episode::{
    CleanupResult, Direction, EpisodePatternRelationship, EpisodeRelationship,
    EpisodeRetentionPolicy, PatternId, RelationshipType,
};
use crate::memory::attribution::{
    RecommendationFeedback, RecommendationSession, RecommendationStats,
};
use crate::memory::checkpoint::CheckpointMeta;
use crate::procedural::ProceduralMemory;
use crate::semantic::EpisodeSummary;
use crate::sync::SyncDestination;
use crate::{Episode, Error, Heuristic, Pattern, Result};
use async_trait::async_trait;
use uuid::Uuid;

/// Unified storage backend trait
///
/// Provides a common interface for different storage implementations.
/// All operations are async to support both async (Turso) and sync (redb via `spawn_blocking`).
///
/// Operations that are not universally available are optional methods whose
/// default returns [`Error::CapabilityUnavailable`] rather than a fabricated
/// success. [`StorageBackendCapabilities`] advertises which of them a backend
/// truly persists.
///
/// Implementing this trait therefore also requires
/// [`StorageBackendCapabilities`]: the predicates default to `false`, so an
/// implementor adds `impl StorageBackendCapabilities for T {}` and overrides
/// `true` only for the domains it really persists.
#[async_trait]
pub trait StorageBackend: StorageBackendCapabilities + Send + Sync {
    /// Store an episode.
    async fn store_episode(&self, episode: &Episode) -> Result<()>;

    /// Store a batch of episodes in one call.
    ///
    /// Backends with transactional batching (Turso) override this with a
    /// single-transaction implementation. The default loops over
    /// [`store_episode`](Self::store_episode).
    async fn store_episodes_batch(&self, episodes: &[Episode]) -> Result<()> {
        for episode in episodes {
            self.store_episode(episode).await?;
        }
        Ok(())
    }

    /// Retrieve an episode by ID.
    async fn get_episode(&self, id: Uuid) -> Result<Option<Episode>>;

    /// Bounded liveness probe: one cheap read through the backend's real I/O path (#1085).
    async fn health_check(&self) -> Result<()> {
        self.get_episode(Uuid::nil()).await.map(|_| ())
    }

    /// Delete an episode by ID.
    async fn delete_episode(&self, id: Uuid) -> Result<()>;

    /// Store a pattern.
    async fn store_pattern(&self, pattern: &Pattern) -> Result<()>;

    /// Retrieve a pattern by ID.
    async fn get_pattern(&self, id: PatternId) -> Result<Option<Pattern>>;

    /// Retrieve all stored patterns.
    ///
    /// Backends that persist patterns should override this so that
    /// `pattern list` / `pattern search` work across process boundaries.
    ///
    /// The list is tolerant by design: a backend that stores rows as opaque
    /// bytes skips one it cannot decode (#831). A caller that must not lose a
    /// row uses [`scan_all_patterns`](Self::scan_all_patterns) instead.
    async fn get_all_patterns(&self) -> Result<Vec<Pattern>> {
        Ok(Vec::new())
    }

    /// Every stored pattern, plus any row the backend refused to decode.
    ///
    /// [`get_all_patterns`](Self::get_all_patterns) tolerates an unreadable row
    /// so interactive listing keeps working; the backup export cannot, because
    /// the omitted pattern would leave the archive silently incomplete. The
    /// default answers from the tolerant list and reports nothing refused, which
    /// is the truth for backends whose reads either decode or fail.
    async fn scan_all_patterns(&self) -> Result<PatternScan> {
        Ok(PatternScan {
            patterns: self.get_all_patterns().await?,
            rejected: Vec::new(),
        })
    }

    /// Delete a pattern by ID, including derived embeddings and relationships.
    ///
    /// The default returns [`Error::CapabilityUnavailable`].
    async fn delete_pattern(&self, id: PatternId) -> Result<()> {
        let _ = id;
        Err(Error::capability_unavailable("delete_pattern"))
    }

    /// Store a heuristic.
    async fn store_heuristic(&self, heuristic: &Heuristic) -> Result<()>;

    /// Retrieve a heuristic by ID.
    async fn get_heuristic(&self, id: Uuid) -> Result<Option<Heuristic>>;

    /// Query episodes modified since `since` (default limit: 100, max: 1000).
    async fn query_episodes_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        limit: Option<usize>,
    ) -> Result<Vec<Episode>>;
    /// Query episodes modified at or after `since` using keyset pagination,
    /// ordered ascending by `(modified_at, episode_id)`.
    ///
    /// `cursor` is the last `(modified_at, episode_id)` tuple of the previous
    /// page; when supplied only strictly greater tuples are returned, so
    /// episodes sharing a `modified_at` are neither skipped nor duplicated.
    /// Backends with watermark support override this; the default reports
    /// [`Error::CapabilityUnavailable`] so callers can fall back to the
    /// legacy `query_episodes_since` window.
    async fn query_episodes_modified_since_paged(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<(Episode, chrono::DateTime<chrono::Utc>)>> {
        let _ = (since, cursor, limit);
        Err(Error::capability_unavailable(
            "query_episodes_modified_since_paged",
        ))
    }

    /// Read **every** stored episode in one pass, ordered ascending by
    /// `(modified_at, episode_id)`.
    ///
    /// This is the complete-read capability for a caller that copies the whole
    /// store: `do-memory-cli backup create` writes every episode to one
    /// archive. Paging
    /// [`query_episodes_modified_since_paged`](Self::query_episodes_modified_since_paged)
    /// returns the same rows, but each page re-reads and re-decodes the entire
    /// table, so exporting `n` episodes in pages of `limit` costs
    /// `n * (n / limit + 1)` decodes — ~10.1M for a 100k-episode cache instead
    /// of 100k (issue #1386). A backend that can read its whole episode set
    /// under one snapshot overrides this.
    ///
    /// The default returns [`Error::CapabilityUnavailable`], which is the
    /// instruction to page instead. It is deliberately a separate operation
    /// from the paged query: incremental sync wants one bounded page and keeps
    /// its own watermark semantics, and no existing signature changes.
    ///
    /// # Errors
    ///
    /// Returns error if the storage operation fails. An unreadable or
    /// undecodable row is an error, never a silently skipped row: an archive
    /// missing an episode is worse than no archive.
    async fn scan_all_episodes(&self) -> Result<Vec<Episode>> {
        Err(Error::capability_unavailable("scan_all_episodes"))
    }

    /// Load the durably persisted incremental-sync watermark of `destination`,
    /// if any.
    ///
    /// The watermark is the highest `(modified_at, episode_id)` key that a
    /// synchronizer has fully written to that cache. Persisting it next to the
    /// data lets an interrupted run resume from durable progress instead of
    /// guessing a time window: a window shorter than the downtime re-bases
    /// forward and silently skips modifications.
    ///
    /// It is scoped by [`SyncDestination`] because one source-side figure would
    /// belong to whichever cache wrote it last: a replacement cache attached to
    /// a source that already synced a different cache would inherit progress it
    /// never made and skip everything older than it (issue #1331). Implementations
    /// must key the record by [`SyncDestination::metadata_key`], so the legacy
    /// key is never read for a scoped destination.
    ///
    /// The default returns `Ok(None)` — "no durable progress recorded" — which
    /// makes a caller start from its baseline rather than skip; backends with
    /// durable metadata (Turso, redb) override it. See
    /// [`StorageBackendCapabilities::supports_sync_watermarks`] for the
    /// distinction between "no watermark yet" and "cannot persist one".
    ///
    /// The methods live on `StorageBackend` rather than on the sync-only
    /// [`SyncWatermarkBackend`](crate::storage::SyncWatermarkBackend) because
    /// every caller holds an `Arc<dyn StorageBackend>`; a capability reachable
    /// only through a stricter trait bound forced callers to re-implement
    /// incremental sync with `query_episodes_since` (issue #1330).
    ///
    /// # Errors
    ///
    /// Returns error if the storage operation fails.
    async fn load_sync_watermark(
        &self,
        destination: &SyncDestination,
    ) -> Result<Option<chrono::DateTime<chrono::Utc>>> {
        let _ = destination;
        Ok(None)
    }

    /// Durably persist `destination`'s incremental-sync watermark.
    ///
    /// Called only after a whole page has been written to the cache, so a failed
    /// page leaves the previous watermark intact and is retried by the next run.
    /// The watermark is inclusive: the next run re-reads the boundary instant and
    /// deduplicates it with the idempotent cache write.
    ///
    /// The default is a no-op for backends without durable metadata; the caller's
    /// in-memory watermark still governs the current process.
    ///
    /// # Errors
    ///
    /// Returns error if the storage operation fails.
    async fn save_sync_watermark(
        &self,
        destination: &SyncDestination,
        watermark: chrono::DateTime<chrono::Utc>,
    ) -> Result<()> {
        let _ = (destination, watermark);
        Ok(())
    }

    /// Query episodes matching a metadata key-value pair (default limit: 100, max: 1000).
    async fn query_episodes_by_metadata(
        &self,
        key: &str,
        value: &str,
        limit: Option<usize>,
    ) -> Result<Vec<Episode>>;

    // ========== Embedding Storage Methods ==========

    /// Store embedding vector for an episode or pattern ID.
    async fn store_embedding(&self, id: &str, embedding: Vec<f32>) -> Result<()>;

    /// Retrieve embedding vector by ID.
    async fn get_embedding(&self, id: &str) -> Result<Option<Vec<f32>>>;

    /// Delete embedding by ID (`true` if deleted, `false` if not found).
    async fn delete_embedding(&self, id: &str) -> Result<bool>;

    /// Store multiple `(id, embedding)` pairs in batch.
    async fn store_embeddings_batch(&self, embeddings: Vec<(String, Vec<f32>)>) -> Result<()>;

    /// Retrieve embeddings for multiple IDs (`None` where not found).
    async fn get_embeddings_batch(&self, ids: &[String]) -> Result<Vec<Option<Vec<f32>>>>;

    /// List the IDs of embeddings persisted through [`store_embedding`](Self::store_embedding).
    ///
    /// The default returns [`Error::CapabilityUnavailable`] so similarity search
    /// over a non-enumerating backend never fabricates an empty result.
    async fn list_embedding_ids(&self) -> Result<Vec<String>> {
        Err(Error::CapabilityUnavailable {
            operation: "list_embedding_ids",
        })
    }

    // ========== Relationship Storage Methods ==========

    /// Store a relationship between two episodes.
    /// Optional: see [`StorageBackendCapabilities::supports_relationship_persistence`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn store_relationship(&self, relationship: &EpisodeRelationship) -> Result<()> {
        let _ = relationship;
        Err(Error::capability_unavailable("store_relationship"))
    }

    /// Remove a relationship by ID.
    /// Optional: see [`StorageBackendCapabilities::supports_relationship_persistence`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn remove_relationship(&self, relationship_id: Uuid) -> Result<()> {
        let _ = relationship_id;
        Err(Error::capability_unavailable("remove_relationship"))
    }

    /// Get an episode's relationships filtered by `direction` (Outgoing,
    /// Incoming, or Both).
    /// Optional: see [`StorageBackendCapabilities::supports_relationship_persistence`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn get_relationships(
        &self,
        episode_id: Uuid,
        direction: Direction,
    ) -> Result<Vec<EpisodeRelationship>> {
        let _ = (episode_id, direction);
        Err(Error::capability_unavailable("get_relationships"))
    }

    /// Fetch every relationship across the entire store (WG-150 / WG-151, ADR-055).
    /// Optional: see [`StorageBackendCapabilities::supports_relationship_persistence`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn get_all_relationships(&self) -> Result<Vec<EpisodeRelationship>> {
        Err(Error::capability_unavailable("get_all_relationships"))
    }

    /// Look up a single relationship by its ID (WG-150, ADR-055).
    /// Optional: see [`StorageBackendCapabilities::supports_relationship_persistence`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn get_relationship_by_id(
        &self,
        relationship_id: Uuid,
    ) -> Result<Option<EpisodeRelationship>> {
        let _ = relationship_id;
        Err(Error::capability_unavailable("get_relationship_by_id"))
    }

    /// Check whether a directed relationship of `relationship_type` exists
    /// between two episodes.
    /// Optional: see [`StorageBackendCapabilities::supports_relationship_persistence`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn relationship_exists(
        &self,
        from_episode_id: Uuid,
        to_episode_id: Uuid,
        relationship_type: RelationshipType,
    ) -> Result<bool> {
        let _ = (from_episode_id, to_episode_id, relationship_type);
        Err(Error::capability_unavailable("relationship_exists"))
    }

    /// Store a relationship between an episode and a pattern.
    /// Optional: see [`StorageBackendCapabilities::supports_relationship_persistence`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn store_episode_pattern_relationship(
        &self,
        relationship: &EpisodePatternRelationship,
    ) -> Result<()> {
        let _ = relationship;
        Err(Error::capability_unavailable(
            "store_episode_pattern_relationship",
        ))
    }

    /// Get pattern relationships for an episode.
    /// Optional: see [`StorageBackendCapabilities::supports_relationship_persistence`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn get_episode_pattern_relationships(
        &self,
        episode_id: Uuid,
    ) -> Result<Vec<EpisodePatternRelationship>> {
        let _ = episode_id;
        Err(Error::capability_unavailable(
            "get_episode_pattern_relationships",
        ))
    }

    /// Get weighted neighbors `(target_id, weight, is_pattern)` for an episode.
    /// Optional: see [`StorageBackendCapabilities::supports_relationship_persistence`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn get_weighted_neighbors(&self, episode_id: Uuid) -> Result<Vec<(Uuid, f32, bool)>> {
        let _ = episode_id;
        Err(Error::capability_unavailable("get_weighted_neighbors"))
    }

    // ========== Recommendation Attribution (ADR-044) ==========

    // Recommendation-attribution and ranking-adaptation capabilities are
    // advertised through `StorageBackendCapabilities`.

    /// Persist a recommendation session for durability and analytics.
    async fn store_recommendation_session(&self, session: &RecommendationSession) -> Result<()> {
        let _ = session;
        Ok(())
    }

    /// Retrieve a recommendation session by ID.
    async fn get_recommendation_session(
        &self,
        session_id: Uuid,
    ) -> Result<Option<RecommendationSession>> {
        let _ = session_id;
        Ok(None)
    }

    /// Retrieve the most recent recommendation session for an episode.
    async fn get_recommendation_session_for_episode(
        &self,
        episode_id: Uuid,
    ) -> Result<Option<RecommendationSession>> {
        let _ = episode_id;
        Ok(None)
    }

    /// Persist feedback associated with a recommendation session.
    async fn store_recommendation_feedback(&self, feedback: &RecommendationFeedback) -> Result<()> {
        let _ = feedback;
        Ok(())
    }

    /// Retrieve feedback for a recommendation session.
    async fn get_recommendation_feedback(
        &self,
        session_id: Uuid,
    ) -> Result<Option<RecommendationFeedback>> {
        let _ = session_id;
        Ok(None)
    }

    /// Compute global recommendation statistics.
    async fn get_recommendation_stats(&self) -> Result<RecommendationStats> {
        Ok(RecommendationStats::default())
    }

    /// List persisted `RecommendationSession` (ADR-082); empty by default so
    /// non-capable backends contribute nothing.
    async fn list_recommendation_sessions(&self) -> Result<Vec<RecommendationSession>> {
        Ok(Vec::new())
    }

    /// List persisted `RecommendationFeedback` (ADR-082); empty by default so
    /// non-capable backends contribute nothing.
    async fn list_recommendation_feedback(&self) -> Result<Vec<RecommendationFeedback>> {
        Ok(Vec::new())
    }

    // ========== Episode GC/TTL (WG-075) ==========

    /// Clean up expired episodes based on `policy` (WG-075).
    /// Optional: see [`StorageBackendCapabilities::supports_episode_cleanup`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn cleanup_episodes(&self, policy: &EpisodeRetentionPolicy) -> Result<CleanupResult> {
        let _ = policy;
        Err(Error::capability_unavailable("cleanup_episodes"))
    }

    /// Count episodes `policy` would clean up without deleting (dry run).
    /// Optional: see [`StorageBackendCapabilities::supports_episode_cleanup`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn count_cleanup_candidates(&self, policy: &EpisodeRetentionPolicy) -> Result<usize> {
        let _ = policy;
        Err(Error::capability_unavailable("count_cleanup_candidates"))
    }

    // ========== Procedural Memory Methods ==========

    /// Store a procedural memory.
    /// Optional: see [`StorageBackendCapabilities::supports_procedural_memory`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn store_procedural(&self, procedural: &ProceduralMemory) -> Result<()> {
        let _ = procedural;
        Err(Error::capability_unavailable("store_procedural"))
    }

    /// Retrieve a procedural memory by ID.
    /// Optional: see [`StorageBackendCapabilities::supports_procedural_memory`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn get_procedural(&self, id: Uuid) -> Result<Option<ProceduralMemory>> {
        let _ = id;
        Err(Error::capability_unavailable("get_procedural"))
    }

    /// Delete a procedural memory by ID.
    /// Optional: see [`StorageBackendCapabilities::supports_procedural_memory`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn delete_procedural(&self, id: Uuid) -> Result<()> {
        let _ = id;
        Err(Error::capability_unavailable("delete_procedural"))
    }

    /// Query procedural memories.
    /// Optional: see [`StorageBackendCapabilities::supports_procedural_memory`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn query_procedural(&self, limit: Option<usize>) -> Result<Vec<ProceduralMemory>> {
        let _ = limit;
        Err(Error::capability_unavailable("query_procedural"))
    }

    // ========== Episode Summary Methods ==========

    /// Store a semantic summary for an episode.
    /// Optional: see [`StorageBackendCapabilities::supports_episode_summaries`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn store_episode_summary(&self, summary: &EpisodeSummary) -> Result<()> {
        let _ = summary;
        Err(Error::capability_unavailable("store_episode_summary"))
    }

    /// Retrieve a semantic summary for an episode by ID.
    /// Optional: see [`StorageBackendCapabilities::supports_episode_summaries`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn get_episode_summary(&self, episode_id: Uuid) -> Result<Option<EpisodeSummary>> {
        let _ = episode_id;
        Err(Error::capability_unavailable("get_episode_summary"))
    }

    // ========== Checkpoint Methods ==========

    /// Retrieve only the checkpoint list of an episode.
    ///
    /// A projection query: backends whose checkpoint payloads live in a
    /// dedicated column answer without deserializing the full episode.
    /// Optional: see [`StorageBackendCapabilities::supports_checkpoints_query`];
    /// the default returns [`Error::CapabilityUnavailable`].
    async fn get_checkpoints(&self, episode_id: Uuid) -> Result<Option<Vec<CheckpointMeta>>> {
        let _ = episode_id;
        Err(Error::capability_unavailable("get_checkpoints"))
    }
}

#[cfg(test)]
#[path = "backend_default_tests.rs"]
pub(crate) mod backend_default_tests;
