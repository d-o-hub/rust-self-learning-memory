use async_trait::async_trait;
use do_memory_core::episode::{CleanupResult, EpisodeRetentionPolicy, PatternId};
use do_memory_core::memory::attribution::{
    RecommendationFeedback, RecommendationSession, RecommendationStats,
};
use do_memory_core::procedural::ProceduralMemory;
use do_memory_core::semantic::EpisodeSummary;
use do_memory_core::{
    Episode, Error, Heuristic, Pattern, PatternScan, Result, StorageBackend,
    StorageBackendCapabilities, SyncWatermarkBackend,
};
use uuid::Uuid;

use crate::RedbStorage;

#[async_trait]
impl StorageBackend for RedbStorage {
    async fn store_episode(&self, episode: &Episode) -> Result<()> {
        self.store_episode(episode).await
    }

    async fn store_episodes_batch(&self, episodes: &[Episode]) -> Result<()> {
        self.store_episodes_batch(episodes).await
    }

    async fn get_episode(&self, id: Uuid) -> Result<Option<Episode>> {
        self.get_episode(id).await
    }

    /// A read transaction against the open database file: an unusable cache fails the probe
    /// instead of reporting itself healthy because a path existed (#1085). The message is
    /// fixed, so no filesystem detail reaches health output.
    async fn health_check(&self) -> Result<()> {
        if RedbStorage::health_check(self).await? {
            Ok(())
        } else {
            Err(Error::Storage(
                "redb health probe could not open a read".to_string(),
            ))
        }
    }

    async fn delete_episode(&self, id: Uuid) -> Result<()> {
        self.delete_episode(id).await
    }

    async fn store_pattern(&self, pattern: &Pattern) -> Result<()> {
        self.store_pattern(pattern).await
    }

    async fn get_pattern(&self, id: PatternId) -> Result<Option<Pattern>> {
        self.get_pattern(id).await
    }

    async fn get_all_patterns(&self) -> Result<Vec<Pattern>> {
        self.get_all_patterns(&crate::episodes::RedbQuery::default())
            .await
    }

    async fn scan_all_patterns(&self) -> Result<PatternScan> {
        self.scan_all_patterns(&crate::episodes::RedbQuery::default())
            .await
    }

    async fn delete_pattern(&self, id: PatternId) -> Result<()> {
        self.delete_pattern(id).await
    }

    async fn store_heuristic(&self, heuristic: &Heuristic) -> Result<()> {
        self.store_heuristic(heuristic).await
    }

    async fn get_heuristic(&self, id: Uuid) -> Result<Option<Heuristic>> {
        self.get_heuristic(id).await
    }

    async fn query_episodes_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        self.query_episodes_since(since, limit).await
    }

    async fn query_episodes_by_metadata(
        &self,
        key: &str,
        value: &str,
        limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        self.query_episodes_by_metadata(key, value, limit).await
    }

    async fn store_embedding(&self, id: &str, embedding: Vec<f32>) -> Result<()> {
        self.store_embedding_impl(id, embedding).await
    }

    async fn get_embedding(&self, id: &str) -> Result<Option<Vec<f32>>> {
        self.get_embedding_impl(id).await
    }

    async fn delete_embedding(&self, id: &str) -> Result<bool> {
        self.delete_embedding_impl(id).await
    }

    async fn store_embeddings_batch(&self, embeddings: Vec<(String, Vec<f32>)>) -> Result<()> {
        self.store_embeddings_batch_impl(embeddings).await
    }

    async fn get_embeddings_batch(&self, ids: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        self.get_embeddings_batch_impl(ids).await
    }

    async fn list_embedding_ids(&self) -> Result<Vec<String>> {
        self.list_embedding_ids_impl().await
    }

    async fn store_relationship(
        &self,
        relationship: &do_memory_core::episode::EpisodeRelationship,
    ) -> Result<()> {
        self.store_relationship(relationship).await
    }

    async fn remove_relationship(&self, relationship_id: Uuid) -> Result<()> {
        self.remove_relationship(relationship_id).await
    }

    async fn get_relationships(
        &self,
        episode_id: Uuid,
        direction: do_memory_core::episode::Direction,
    ) -> Result<Vec<do_memory_core::episode::EpisodeRelationship>> {
        self.get_relationships(episode_id, direction).await
    }

    async fn relationship_exists(
        &self,
        from_episode_id: Uuid,
        to_episode_id: Uuid,
        relationship_type: do_memory_core::episode::RelationshipType,
    ) -> Result<bool> {
        self.relationship_exists(from_episode_id, to_episode_id, relationship_type)
            .await
    }

    async fn store_episode_pattern_relationship(
        &self,
        relationship: &do_memory_core::episode::EpisodePatternRelationship,
    ) -> Result<()> {
        self.store_episode_pattern_relationship(relationship).await
    }

    async fn get_episode_pattern_relationships(
        &self,
        episode_id: Uuid,
    ) -> Result<Vec<do_memory_core::episode::EpisodePatternRelationship>> {
        self.get_episode_pattern_relationships(episode_id).await
    }

    async fn remove_episode_pattern_relationship(&self, relationship_id: Uuid) -> Result<()> {
        self.remove_episode_pattern_relationship(relationship_id)
            .await
    }

    async fn get_weighted_neighbors(&self, episode_id: Uuid) -> Result<Vec<(Uuid, f32, bool)>> {
        self.get_weighted_neighbors(episode_id).await
    }

    async fn get_all_relationships(
        &self,
    ) -> Result<Vec<do_memory_core::episode::EpisodeRelationship>> {
        self.get_all_relationships().await
    }

    async fn get_relationship_by_id(
        &self,
        relationship_id: Uuid,
    ) -> Result<Option<do_memory_core::episode::EpisodeRelationship>> {
        self.get_relationship_by_id(relationship_id).await
    }

    async fn store_recommendation_session(&self, session: &RecommendationSession) -> Result<()> {
        RedbStorage::store_recommendation_session(self, session).await
    }

    async fn get_recommendation_session(
        &self,
        session_id: Uuid,
    ) -> Result<Option<RecommendationSession>> {
        RedbStorage::get_recommendation_session(self, session_id).await
    }

    async fn get_recommendation_session_for_episode(
        &self,
        episode_id: Uuid,
    ) -> Result<Option<RecommendationSession>> {
        RedbStorage::get_recommendation_session_for_episode(self, episode_id).await
    }

    async fn store_recommendation_feedback(&self, feedback: &RecommendationFeedback) -> Result<()> {
        RedbStorage::store_recommendation_feedback(self, feedback).await
    }

    async fn get_recommendation_feedback(
        &self,
        session_id: Uuid,
    ) -> Result<Option<RecommendationFeedback>> {
        RedbStorage::get_recommendation_feedback(self, session_id).await
    }

    async fn get_recommendation_stats(&self) -> Result<RecommendationStats> {
        RedbStorage::get_recommendation_stats(self).await
    }

    async fn list_recommendation_sessions(&self) -> Result<Vec<RecommendationSession>> {
        RedbStorage::list_recommendation_sessions(self).await
    }

    async fn list_recommendation_feedback(&self) -> Result<Vec<RecommendationFeedback>> {
        RedbStorage::list_recommendation_feedback(self).await
    }

    async fn store_procedural(&self, procedural: &ProceduralMemory) -> Result<()> {
        self.store_procedural(procedural).await
    }

    async fn get_procedural(&self, id: Uuid) -> Result<Option<ProceduralMemory>> {
        self.get_procedural(id).await
    }

    async fn delete_procedural(&self, id: Uuid) -> Result<()> {
        self.delete_procedural(id).await
    }

    async fn query_procedural(&self, limit: Option<usize>) -> Result<Vec<ProceduralMemory>> {
        self.query_procedural(limit).await
    }

    async fn store_episode_summary(&self, summary: &EpisodeSummary) -> Result<()> {
        self.store_episode_summary(summary).await
    }

    async fn get_episode_summary(&self, episode_id: Uuid) -> Result<Option<EpisodeSummary>> {
        self.get_episode_summary(episode_id).await
    }

    async fn cleanup_episodes(&self, policy: &EpisodeRetentionPolicy) -> Result<CleanupResult> {
        self.cleanup_episodes(policy).await
    }

    async fn count_cleanup_candidates(&self, policy: &EpisodeRetentionPolicy) -> Result<usize> {
        self.count_cleanup_candidates(policy).await
    }
    async fn query_episodes_modified_since_paged(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<(Episode, chrono::DateTime<chrono::Utc>)>> {
        self.query_episodes_modified_since(since, cursor, limit)
            .await
    }

    /// The whole cache read under one snapshot: a backup copies the whole
    /// store, so paging it would re-decode every row once per page (#1386).
    async fn scan_all_episodes(&self) -> Result<Vec<Episode>> {
        RedbStorage::scan_all_episodes(self).await
    }

    async fn load_sync_watermark(
        &self,
        destination: &do_memory_core::SyncDestination,
    ) -> Result<Option<chrono::DateTime<chrono::Utc>>> {
        // One metadata key per destination cache (issue #1331): a replacement
        // redb file must not inherit the progress of the file it replaces.
        let Some(raw) = self.get_metadata(&destination.metadata_key()).await? else {
            return Ok(None);
        };

        let ms: i64 = raw.parse().map_err(|e| {
            do_memory_core::Error::Storage(format!("Invalid persisted sync watermark {raw}: {e}"))
        })?;
        Ok(chrono::DateTime::from_timestamp_millis(ms))
    }

    async fn save_sync_watermark(
        &self,
        destination: &do_memory_core::SyncDestination,
        watermark: chrono::DateTime<chrono::Utc>,
    ) -> Result<()> {
        self.store_metadata(
            &destination.metadata_key(),
            &watermark.timestamp_millis().to_string(),
        )
        .await
    }
}

/// Capability matrix for the redb cache backend (ADR-081): the trait impl is
/// split so one block states what this backend can actually honor.
///
/// redb persists episode↔episode relationships, episode↔pattern relationships,
/// procedural memory, episode summaries, and retention cleanup in its own tables
/// (`src/relationships.rs`, `src/procedural.rs`, `src/episodes_summaries.rs`,
/// `src/episodes.rs`), and stores recommendation-attribution history
/// (`src/recommendations.rs`).
impl StorageBackendCapabilities for RedbStorage {
    fn supports_recommendation_attribution(&self) -> bool {
        true
    }

    fn supports_ranking_adaptation(&self) -> bool {
        true
    }

    fn supports_relationship_persistence(&self) -> bool {
        true
    }

    fn supports_procedural_memory(&self) -> bool {
        true
    }

    fn supports_episode_summaries(&self) -> bool {
        true
    }

    fn supports_episode_cleanup(&self) -> bool {
        true
    }

    fn supports_sync_watermarks(&self) -> bool {
        true
    }
}

#[async_trait]
impl SyncWatermarkBackend for RedbStorage {
    async fn query_episodes_modified_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<(Episode, chrono::DateTime<chrono::Utc>)>> {
        self.query_episodes_modified_since(since, cursor, limit)
            .await
    }
}
