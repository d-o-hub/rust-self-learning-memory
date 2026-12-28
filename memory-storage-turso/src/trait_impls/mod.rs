//! Trait implementations for TursoStorage.
//!
//! This module contains the StorageBackend and MonitoringStorageBackend
//! trait implementations to keep lib.rs under 500 LOC.

use async_trait::async_trait;
use do_memory_core::memory::attribution::{
    RecommendationFeedback, RecommendationSession, RecommendationStats,
};
use do_memory_core::{Error, Result, StorageBackend, SyncDestination, SyncWatermarkBackend};

mod capabilities;

/// Storage statistics
#[derive(Debug, Clone)]
pub struct StorageStatistics {
    pub episode_count: usize,
    pub pattern_count: usize,
    pub heuristic_count: usize,
}

/// Implement the unified StorageBackend trait for TursoStorage
#[async_trait]
impl StorageBackend for super::TursoStorage {
    async fn store_episode(&self, episode: &do_memory_core::Episode) -> Result<()> {
        super::TursoStorage::store_episode(self, episode).await
    }

    async fn store_episodes_batch(&self, episodes: &[do_memory_core::Episode]) -> Result<()> {
        super::TursoStorage::store_episodes_batch(self, episodes.to_vec()).await
    }

    async fn get_episode(&self, id: uuid::Uuid) -> Result<Option<do_memory_core::Episode>> {
        super::TursoStorage::get_episode(self, id).await
    }

    /// The native `SELECT 1` ping: a configured-but-unreachable database must report a failed
    /// probe rather than look connected (#1085). The message is fixed so no backend detail,
    /// URL or driver error reaches health output.
    async fn health_check(&self) -> Result<()> {
        if super::TursoStorage::health_check(self).await? {
            Ok(())
        } else {
            Err(Error::Storage(
                "Turso health probe did not complete".to_string(),
            ))
        }
    }

    async fn delete_episode(&self, id: uuid::Uuid) -> Result<()> {
        super::TursoStorage::delete_episode(self, id).await
    }

    async fn store_pattern(&self, pattern: &do_memory_core::Pattern) -> Result<()> {
        super::TursoStorage::store_pattern(self, pattern).await
    }

    async fn get_pattern(
        &self,
        id: do_memory_core::episode::PatternId,
    ) -> Result<Option<do_memory_core::Pattern>> {
        super::TursoStorage::get_pattern(self, id).await
    }

    async fn get_all_patterns(&self) -> Result<Vec<do_memory_core::Pattern>> {
        super::TursoStorage::get_all_patterns(self).await
    }

    async fn delete_pattern(&self, id: do_memory_core::episode::PatternId) -> Result<()> {
        super::TursoStorage::delete_pattern(self, id).await
    }

    async fn store_heuristic(&self, heuristic: &do_memory_core::Heuristic) -> Result<()> {
        super::TursoStorage::store_heuristic(self, heuristic).await
    }

    async fn get_heuristic(&self, id: uuid::Uuid) -> Result<Option<do_memory_core::Heuristic>> {
        super::TursoStorage::get_heuristic(self, id).await
    }

    async fn query_episodes_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        limit: Option<usize>,
    ) -> Result<Vec<do_memory_core::Episode>> {
        super::TursoStorage::query_episodes_since(self, since, limit).await
    }

    async fn query_episodes_by_metadata(
        &self,
        key: &str,
        value: &str,
        limit: Option<usize>,
    ) -> Result<Vec<do_memory_core::Episode>> {
        super::TursoStorage::query_episodes_by_metadata(self, key, value, limit).await
    }

    async fn store_embedding(&self, id: &str, embedding: Vec<f32>) -> Result<()> {
        super::TursoStorage::store_embedding_backend(self, id, embedding).await
    }

    async fn get_embedding(&self, id: &str) -> Result<Option<Vec<f32>>> {
        super::TursoStorage::get_embedding_backend(self, id).await
    }

    async fn delete_embedding(&self, id: &str) -> Result<bool> {
        super::TursoStorage::delete_embedding_backend(self, id).await
    }

    async fn store_embeddings_batch(&self, embeddings: Vec<(String, Vec<f32>)>) -> Result<()> {
        super::TursoStorage::store_embeddings_batch_backend(self, embeddings).await
    }

    async fn get_embeddings_batch(&self, ids: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        super::TursoStorage::get_embeddings_batch_backend(self, ids).await
    }

    async fn list_embedding_ids(&self) -> Result<Vec<String>> {
        super::TursoStorage::list_embedding_ids_backend(self).await
    }

    // ========== Relationship Storage Methods ==========

    async fn store_relationship(
        &self,
        relationship: &do_memory_core::episode::EpisodeRelationship,
    ) -> Result<()> {
        super::TursoStorage::store_relationship(self, relationship).await
    }

    async fn remove_relationship(&self, relationship_id: uuid::Uuid) -> Result<()> {
        super::TursoStorage::remove_relationship(self, relationship_id).await
    }

    async fn get_relationships(
        &self,
        episode_id: uuid::Uuid,
        direction: do_memory_core::episode::Direction,
    ) -> Result<Vec<do_memory_core::episode::EpisodeRelationship>> {
        super::TursoStorage::get_relationships(self, episode_id, direction).await
    }

    async fn get_all_relationships(
        &self,
    ) -> Result<Vec<do_memory_core::episode::EpisodeRelationship>> {
        super::TursoStorage::get_all_relationships(self).await
    }

    async fn get_relationship_by_id(
        &self,
        relationship_id: uuid::Uuid,
    ) -> Result<Option<do_memory_core::episode::EpisodeRelationship>> {
        super::TursoStorage::get_relationship_by_id(self, relationship_id).await
    }

    async fn relationship_exists(
        &self,
        from_episode_id: uuid::Uuid,
        to_episode_id: uuid::Uuid,
        relationship_type: do_memory_core::episode::RelationshipType,
    ) -> Result<bool> {
        super::TursoStorage::relationship_exists(
            self,
            from_episode_id,
            to_episode_id,
            relationship_type,
        )
        .await
    }

    async fn store_episode_pattern_relationship(
        &self,
        relationship: &do_memory_core::episode::EpisodePatternRelationship,
    ) -> Result<()> {
        super::TursoStorage::store_episode_pattern_relationship(self, relationship).await
    }

    async fn get_episode_pattern_relationships(
        &self,
        episode_id: uuid::Uuid,
    ) -> Result<Vec<do_memory_core::episode::EpisodePatternRelationship>> {
        super::TursoStorage::get_episode_pattern_relationships(self, episode_id).await
    }

    async fn remove_episode_pattern_relationship(&self, relationship_id: uuid::Uuid) -> Result<()> {
        super::TursoStorage::remove_episode_pattern_relationship(self, relationship_id).await
    }

    async fn get_weighted_neighbors(
        &self,
        episode_id: uuid::Uuid,
    ) -> Result<Vec<(uuid::Uuid, f32, bool)>> {
        super::TursoStorage::get_weighted_neighbors(self, episode_id).await
    }

    async fn store_recommendation_session(&self, session: &RecommendationSession) -> Result<()> {
        super::TursoStorage::store_recommendation_session(self, session).await
    }

    async fn get_recommendation_session(
        &self,
        session_id: uuid::Uuid,
    ) -> Result<Option<RecommendationSession>> {
        super::TursoStorage::get_recommendation_session(self, session_id).await
    }

    async fn get_recommendation_session_for_episode(
        &self,
        episode_id: uuid::Uuid,
    ) -> Result<Option<RecommendationSession>> {
        super::TursoStorage::get_recommendation_session_for_episode(self, episode_id).await
    }

    async fn store_recommendation_feedback(&self, feedback: &RecommendationFeedback) -> Result<()> {
        super::TursoStorage::store_recommendation_feedback(self, feedback).await
    }

    async fn get_recommendation_feedback(
        &self,
        session_id: uuid::Uuid,
    ) -> Result<Option<RecommendationFeedback>> {
        super::TursoStorage::get_recommendation_feedback(self, session_id).await
    }

    async fn get_recommendation_stats(&self) -> Result<RecommendationStats> {
        super::TursoStorage::get_recommendation_stats(self).await
    }

    async fn list_recommendation_sessions(&self) -> Result<Vec<RecommendationSession>> {
        super::TursoStorage::list_recommendation_sessions(self).await
    }

    async fn list_recommendation_feedback(&self) -> Result<Vec<RecommendationFeedback>> {
        super::TursoStorage::list_recommendation_feedback(self).await
    }

    async fn store_procedural(
        &self,
        procedural: &do_memory_core::procedural::ProceduralMemory,
    ) -> Result<()> {
        super::TursoStorage::store_procedural_memory(self, procedural).await
    }

    async fn get_procedural(
        &self,
        id: uuid::Uuid,
    ) -> Result<Option<do_memory_core::procedural::ProceduralMemory>> {
        super::TursoStorage::get_procedural_memory(self, id).await
    }

    async fn delete_procedural(&self, id: uuid::Uuid) -> Result<()> {
        super::TursoStorage::delete_procedural_memory(self, id).await
    }

    async fn query_procedural(
        &self,
        limit: Option<usize>,
    ) -> Result<Vec<do_memory_core::procedural::ProceduralMemory>> {
        super::TursoStorage::query_procedural_memories(self, limit).await
    }

    async fn store_episode_summary(
        &self,
        summary: &do_memory_core::semantic::EpisodeSummary,
    ) -> Result<()> {
        super::TursoStorage::store_summary(self, summary.episode_id, summary).await
    }

    async fn get_episode_summary(
        &self,
        episode_id: uuid::Uuid,
    ) -> Result<Option<do_memory_core::semantic::EpisodeSummary>> {
        super::TursoStorage::get_summary(self, episode_id).await
    }

    async fn get_checkpoints(
        &self,
        episode_id: uuid::Uuid,
    ) -> Result<Option<Vec<do_memory_core::memory::checkpoint::CheckpointMeta>>> {
        super::TursoStorage::get_episode_checkpoints(self, episode_id).await
    }

    async fn cleanup_episodes(
        &self,
        policy: &do_memory_core::episode::EpisodeRetentionPolicy,
    ) -> Result<do_memory_core::episode::CleanupResult> {
        super::TursoStorage::cleanup_episodes(self, policy).await
    }

    async fn count_cleanup_candidates(
        &self,
        policy: &do_memory_core::episode::EpisodeRetentionPolicy,
    ) -> Result<usize> {
        super::TursoStorage::count_cleanup_candidates(self, policy).await
    }
    async fn query_episodes_modified_since_paged(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, uuid::Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<(do_memory_core::Episode, chrono::DateTime<chrono::Utc>)>> {
        super::TursoStorage::query_episodes_modified_since(self, since, cursor, limit).await
    }

    async fn query_episode_changes_since_paged(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, uuid::Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<do_memory_core::sync::EpisodeSyncChange>> {
        super::TursoStorage::query_episode_changes_since(self, since, cursor, limit).await
    }

    async fn load_sync_watermark(
        &self,
        destination: &SyncDestination,
    ) -> Result<Option<chrono::DateTime<chrono::Utc>>> {
        use crate::storage::metadata::get_metadata;

        // One key per destination cache, so an empty cache never inherits
        // another cache's progress (issue #1331).
        let key = destination.metadata_key();
        let raw = self
            .with_connection(async |conn| get_metadata(conn, &key).await)
            .await?;
        let Some(raw) = raw else {
            return Ok(None);
        };

        let ms: i64 = raw
            .parse()
            .map_err(|e| Error::Storage(format!("Invalid persisted sync watermark {raw}: {e}")))?;
        Ok(chrono::DateTime::from_timestamp_millis(ms))
    }

    async fn save_sync_watermark(
        &self,
        destination: &SyncDestination,
        watermark: chrono::DateTime<chrono::Utc>,
    ) -> Result<()> {
        use crate::storage::metadata::store_metadata;

        let key = destination.metadata_key();
        let stored = watermark.timestamp_millis().to_string();
        self.with_connection(async |conn| store_metadata(conn, &key, &stored).await)
            .await
    }
}

/// Implement the MonitoringStorageBackend trait for TursoStorage
#[async_trait]
impl do_memory_core::monitoring::storage::MonitoringStorageBackend for super::TursoStorage {
    async fn store_execution_record(
        &self,
        record: &do_memory_core::monitoring::types::ExecutionRecord,
    ) -> Result<()> {
        super::TursoStorage::store_execution_record(self, record)
            .await
            .map_err(|e| Error::Storage(format!("Storage error: {}", e)))
    }

    async fn store_agent_metrics(
        &self,
        metrics: &do_memory_core::monitoring::types::AgentMetrics,
    ) -> Result<()> {
        super::TursoStorage::store_agent_metrics(self, metrics)
            .await
            .map_err(|e| Error::Storage(format!("Storage error: {}", e)))
    }

    async fn store_task_metrics(
        &self,
        metrics: &do_memory_core::monitoring::types::TaskMetrics,
    ) -> Result<()> {
        super::TursoStorage::store_task_metrics(self, metrics)
            .await
            .map_err(|e| Error::Storage(format!("Storage error: {}", e)))
    }

    async fn load_agent_metrics(
        &self,
        agent_name: &str,
    ) -> Result<Option<do_memory_core::monitoring::types::AgentMetrics>> {
        super::TursoStorage::load_agent_metrics(self, agent_name)
            .await
            .map_err(|e| Error::Storage(format!("Storage error: {}", e)))
    }

    async fn load_execution_records(
        &self,
        agent_name: Option<&str>,
        limit: usize,
    ) -> Result<Vec<do_memory_core::monitoring::types::ExecutionRecord>> {
        super::TursoStorage::load_execution_records(self, agent_name, limit)
            .await
            .map_err(|e| Error::Storage(format!("Storage error: {}", e)))
    }

    async fn load_task_metrics(
        &self,
        task_type: &str,
    ) -> Result<Option<do_memory_core::monitoring::types::TaskMetrics>> {
        super::TursoStorage::load_task_metrics(self, task_type)
            .await
            .map_err(|e| Error::Storage(format!("Storage error: {}", e)))
    }
}

/// Implement the incremental-sync watermark capabilities for TursoStorage.
#[async_trait]
impl SyncWatermarkBackend for super::TursoStorage {
    async fn query_episodes_modified_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, uuid::Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<(do_memory_core::Episode, chrono::DateTime<chrono::Utc>)>> {
        super::TursoStorage::query_episodes_modified_since(self, since, cursor, limit).await
    }

    async fn query_episode_changes_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, uuid::Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<do_memory_core::sync::EpisodeSyncChange>> {
        super::TursoStorage::query_episode_changes_since(self, since, cursor, limit).await
    }
}
