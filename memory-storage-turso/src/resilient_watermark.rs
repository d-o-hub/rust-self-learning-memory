//! Modification-ordered keyset query support for resilient storage.
//!
//! The durable watermark read/write lives on the `StorageBackend` impl in
//! `resilient.rs`, so a caller holding `Arc<dyn StorageBackend>` can reach it.

use async_trait::async_trait;
use do_memory_core::sync::EpisodeSyncChange;
use do_memory_core::{Episode, Result, SyncWatermarkBackend};
use uuid::Uuid;

use crate::resilient::ResilientStorage;

#[async_trait]
impl SyncWatermarkBackend for ResilientStorage {
    async fn query_episodes_modified_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<(Episode, chrono::DateTime<chrono::Utc>)>> {
        self.circuit_call(move |s| async move {
            s.query_episodes_modified_since(since, cursor, limit).await
        })
        .await
    }

    async fn query_episode_changes_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<EpisodeSyncChange>> {
        self.circuit_call(move |s| async move {
            s.query_episode_changes_since(since, cursor, limit).await
        })
        .await
    }
}
