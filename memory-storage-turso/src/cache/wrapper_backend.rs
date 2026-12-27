//! StorageBackend trait implementation for CachedTursoStorage
//!
//! Delegates all operations to the underlying cached/storage methods.

use super::wrapper::CachedTursoStorage;
use async_trait::async_trait;
use do_memory_core::memory::attribution::{
    RecommendationFeedback, RecommendationSession, RecommendationStats,
};
use do_memory_core::{
    Episode, Error, Heuristic, Pattern, Result, StorageBackend, SyncDestination,
    SyncWatermarkBackend, episode::PatternId,
};
use uuid::Uuid;

#[async_trait]
impl StorageBackend for CachedTursoStorage {
    async fn store_episode(&self, episode: &Episode) -> Result<()> {
        self.store_episode_cached(episode)
            .await
            .map_err(|e| Error::Storage(format!("Cache store error: {}", e)))
    }

    async fn get_episode(&self, id: Uuid) -> Result<Option<Episode>> {
        self.get_episode_cached(id)
            .await
            .map_err(|e| Error::Storage(format!("Cache get error: {}", e)))
    }

    async fn delete_episode(&self, id: Uuid) -> Result<()> {
        self.delete_episode_cached(id)
            .await
            .map_err(|e| Error::Storage(format!("Cache delete error: {}", e)))
    }

    async fn store_pattern(&self, pattern: &Pattern) -> Result<()> {
        self.store_pattern_cached(pattern)
            .await
            .map_err(|e| Error::Storage(format!("Cache store error: {}", e)))
    }

    async fn get_pattern(&self, id: PatternId) -> Result<Option<Pattern>> {
        self.get_pattern_cached(id)
            .await
            .map_err(|e| Error::Storage(format!("Cache get error: {}", e)))
    }

    async fn get_all_patterns(&self) -> Result<Vec<Pattern>> {
        self.storage
            .get_all_patterns()
            .await
            .map_err(|e| Error::Storage(format!("Cache get-all error: {}", e)))
    }

    async fn delete_pattern(&self, id: PatternId) -> Result<()> {
        self.storage
            .delete_pattern(id)
            .await
            .map_err(|e| Error::Storage(format!("Cache delete error: {}", e)))?;
        self.invalidate_pattern_cache(id).await;
        Ok(())
    }

    async fn store_heuristic(&self, heuristic: &Heuristic) -> Result<()> {
        self.store_heuristic_cached(heuristic)
            .await
            .map_err(|e| Error::Storage(format!("Cache store error: {}", e)))
    }

    async fn get_heuristic(&self, id: Uuid) -> Result<Option<Heuristic>> {
        self.get_heuristic_cached(id)
            .await
            .map_err(|e| Error::Storage(format!("Cache get error: {}", e)))
    }

    async fn query_episodes_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        self.storage
            .query_episodes_since(since, limit)
            .await
            .map_err(|e| Error::Storage(format!("Query error: {}", e)))
    }

    async fn query_episodes_by_metadata(
        &self,
        key: &str,
        value: &str,
        limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        self.storage
            .query_episodes_by_metadata(key, value, limit)
            .await
            .map_err(|e| Error::Storage(format!("Query error: {}", e)))
    }
    async fn query_episodes_modified_since_paged(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<(Episode, chrono::DateTime<chrono::Utc>)>> {
        self.storage
            .query_episodes_modified_since(since, cursor, limit)
            .await
            .map_err(|e| Error::Storage(format!("Query error: {}", e)))
    }

    async fn query_episode_changes_since_paged(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<do_memory_core::sync::EpisodeSyncChange>> {
        self.storage
            .query_episode_changes_since(since, cursor, limit)
            .await
            .map_err(|e| Error::Storage(format!("Query error: {}", e)))
    }

    async fn load_sync_watermark(
        &self,
        destination: &SyncDestination,
    ) -> Result<Option<chrono::DateTime<chrono::Utc>>> {
        self.storage
            .load_sync_watermark(destination)
            .await
            .map_err(|e| Error::Storage(format!("Watermark load error: {}", e)))
    }

    async fn save_sync_watermark(
        &self,
        destination: &SyncDestination,
        watermark: chrono::DateTime<chrono::Utc>,
    ) -> Result<()> {
        self.storage
            .save_sync_watermark(destination, watermark)
            .await
            .map_err(|e| Error::Storage(format!("Watermark save error: {}", e)))
    }

    async fn store_embedding(&self, id: &str, embedding: Vec<f32>) -> Result<()> {
        self.storage
            .store_embedding(id, embedding)
            .await
            .map_err(|e| Error::Storage(format!("Store embedding error: {}", e)))
    }

    async fn get_embedding(&self, id: &str) -> Result<Option<Vec<f32>>> {
        self.storage
            .get_embedding(id)
            .await
            .map_err(|e| Error::Storage(format!("Get embedding error: {}", e)))
    }

    async fn delete_embedding(&self, id: &str) -> Result<bool> {
        self.storage
            .delete_embedding(id)
            .await
            .map_err(|e| Error::Storage(format!("Delete embedding error: {}", e)))
    }

    async fn store_embeddings_batch(&self, embeddings: Vec<(String, Vec<f32>)>) -> Result<()> {
        self.storage
            .store_embeddings_batch(embeddings)
            .await
            .map_err(|e| Error::Storage(format!("Batch store embeddings error: {}", e)))
    }

    async fn get_embeddings_batch(&self, ids: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        self.storage
            .get_embeddings_batch(ids)
            .await
            .map_err(|e| Error::Storage(format!("Batch get embeddings error: {}", e)))
    }

    async fn list_embedding_ids(&self) -> Result<Vec<String>> {
        self.storage
            .list_embedding_ids()
            .await
            .map_err(|e| Error::Storage(format!("List embeddings error: {}", e)))
    }

    async fn store_recommendation_session(&self, session: &RecommendationSession) -> Result<()> {
        self.storage
            .store_recommendation_session(session)
            .await
            .map_err(|e| Error::Storage(format!("Store recommendation session error: {}", e)))
    }

    async fn get_recommendation_session(
        &self,
        session_id: Uuid,
    ) -> Result<Option<RecommendationSession>> {
        self.storage
            .get_recommendation_session(session_id)
            .await
            .map_err(|e| Error::Storage(format!("Get recommendation session error: {}", e)))
    }

    async fn get_recommendation_session_for_episode(
        &self,
        episode_id: Uuid,
    ) -> Result<Option<RecommendationSession>> {
        self.storage
            .get_recommendation_session_for_episode(episode_id)
            .await
            .map_err(|e| {
                Error::Storage(format!("Get recommendation session (episode) error: {}", e))
            })
    }

    async fn store_recommendation_feedback(&self, feedback: &RecommendationFeedback) -> Result<()> {
        self.storage
            .store_recommendation_feedback(feedback)
            .await
            .map_err(|e| Error::Storage(format!("Store recommendation feedback error: {}", e)))
    }

    async fn get_recommendation_feedback(
        &self,
        session_id: Uuid,
    ) -> Result<Option<RecommendationFeedback>> {
        self.storage
            .get_recommendation_feedback(session_id)
            .await
            .map_err(|e| Error::Storage(format!("Get recommendation feedback error: {}", e)))
    }

    async fn get_recommendation_stats(&self) -> Result<RecommendationStats> {
        self.storage
            .get_recommendation_stats()
            .await
            .map_err(|e| Error::Storage(format!("Get recommendation stats error: {}", e)))
    }

    async fn list_recommendation_sessions(&self) -> Result<Vec<RecommendationSession>> {
        self.storage
            .list_recommendation_sessions()
            .await
            .map_err(|e| Error::Storage(format!("List recommendation sessions error: {}", e)))
    }

    async fn list_recommendation_feedback(&self) -> Result<Vec<RecommendationFeedback>> {
        self.storage
            .list_recommendation_feedback()
            .await
            .map_err(|e| Error::Storage(format!("List recommendation feedback error: {}", e)))
    }

    async fn store_episode_summary(
        &self,
        summary: &do_memory_core::semantic::EpisodeSummary,
    ) -> Result<()> {
        self.storage
            .store_summary(summary.episode_id, summary)
            .await
            .map_err(|e| Error::Storage(format!("Store episode summary error: {}", e)))
    }

    async fn get_episode_summary(
        &self,
        episode_id: Uuid,
    ) -> Result<Option<do_memory_core::semantic::EpisodeSummary>> {
        self.storage
            .get_summary(episode_id)
            .await
            .map_err(|e| Error::Storage(format!("Get episode summary error: {}", e)))
    }

    async fn get_checkpoints(
        &self,
        episode_id: Uuid,
    ) -> Result<Option<Vec<do_memory_core::memory::checkpoint::CheckpointMeta>>> {
        self.storage
            .get_episode_checkpoints(episode_id)
            .await
            .map_err(|e| Error::Storage(format!("Get episode checkpoints error: {}", e)))
    }

    async fn cleanup_episodes(
        &self,
        policy: &do_memory_core::episode::EpisodeRetentionPolicy,
    ) -> Result<do_memory_core::episode::CleanupResult> {
        let result = self
            .storage
            .cleanup_episodes(policy)
            .await
            .map_err(|e| Error::Storage(format!("Cleanup episodes error: {}", e)))?;
        if !policy.dry_run {
            for id in &result.deleted_ids {
                self.invalidate_episode_cache(*id).await;
            }
        }
        Ok(result)
    }

    async fn count_cleanup_candidates(
        &self,
        policy: &do_memory_core::episode::EpisodeRetentionPolicy,
    ) -> Result<usize> {
        self.storage
            .count_cleanup_candidates(policy)
            .await
            .map_err(|e| Error::Storage(format!("Count cleanup candidates error: {}", e)))
    }
}

#[async_trait]
impl SyncWatermarkBackend for CachedTursoStorage {
    async fn query_episodes_modified_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<(Episode, chrono::DateTime<chrono::Utc>)>> {
        self.storage
            .query_episodes_modified_since(since, cursor, limit)
            .await
            .map_err(|e| Error::Storage(format!("Query error: {}", e)))
    }

    async fn query_episode_changes_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<do_memory_core::sync::EpisodeSyncChange>> {
        self.storage
            .query_episode_changes_since(since, cursor, limit)
            .await
            .map_err(|e| Error::Storage(format!("Query error: {}", e)))
    }
}

#[cfg(test)]
#[path = "wrapper_backend_tests.rs"]
mod tests;
