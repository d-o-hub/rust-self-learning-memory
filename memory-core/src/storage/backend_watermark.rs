//! Modification-ordered query contract for incremental storage sync.
//!
//! Split out of the main [`StorageBackend`](crate::storage::StorageBackend)
//! trait to keep `backend/mod.rs` within the per-file LOC budget. These
//! methods are only needed by the storage synchronizer, which bounds its source
//! backend on this trait in addition to `StorageBackend`. The durable watermark
//! itself lives on [`StorageBackend`](crate::storage::StorageBackend::load_sync_watermark)
//! so callers that only hold an `Arc<dyn StorageBackend>` can read and persist it
//! (issue #1330), and it is scoped by [`SyncDestination`](crate::sync::SyncDestination)
//! (issue #1331): a single
//! source-side figure belongs to whichever cache wrote it last, so a newly
//! attached cache would inherit progress it never made and silently skip
//! everything older than it.

use crate::sync::EpisodeSyncChange;
use crate::{Episode, Error, Result};
use async_trait::async_trait;
use uuid::Uuid;

/// Modification-watermark queries for backends used as a sync source.
#[async_trait]
pub trait SyncWatermarkBackend: Send + Sync {
    /// Query episodes modified at or after a watermark, using keyset pagination.
    ///
    /// Unlike [`StorageBackend::query_episodes_since`](crate::storage::StorageBackend::query_episodes_since),
    /// which filters on `start_time`, this returns the episodes whose *storage
    /// watermark* changed at or after `since`, ordered ascending by
    /// `(modified_at, episode_id)`. Each item is returned together with its
    /// `modified_at` timestamp.
    ///
    /// `cursor` is the last `(modified_at, episode_id)` of the previous page.
    /// When supplied, only tuples strictly greater than the cursor are
    /// returned, so rows that share a `modified_at` are neither skipped nor
    /// duplicated. `limit` is bounded by
    /// [`MAX_QUERY_LIMIT`](crate::MAX_QUERY_LIMIT).
    ///
    /// Durability of the resume watermark is
    /// [`StorageBackend::load_sync_watermark`](crate::storage::StorageBackend::load_sync_watermark)
    /// and
    /// [`StorageBackend::save_sync_watermark`](crate::storage::StorageBackend::save_sync_watermark).
    ///
    /// # Default implementation
    ///
    /// There is no correct generic fallback: `query_episodes_since` filters on
    /// `start_time` and returns the *newest* `limit` rows, so deriving a
    /// watermark from it silently drops every older episode between `since` and
    /// the page maximum. Backends used for incremental synchronization must
    /// override this method; the default fails loudly rather than under-syncing.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] when the backend does
    /// not implement modification watermarks, or when the storage operation
    /// fails.
    async fn query_episodes_modified_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<(Episode, chrono::DateTime<chrono::Utc>)>> {
        let _ = (since, cursor, limit);
        Err(Error::Storage(
            "backend does not implement modification watermarks; overriding \
             query_episodes_modified_since is required for incremental sync"
                .to_string(),
        ))
    }

    /// Query ordered episode upserts and confirmed deletions.
    ///
    /// Backends without deletion records retain the upsert-only behavior.
    async fn query_episode_changes_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<EpisodeSyncChange>> {
        let page = self
            .query_episodes_modified_since(since, cursor, limit)
            .await?;
        Ok(page
            .into_iter()
            .map(|(episode, modified_at)| EpisodeSyncChange::Upsert {
                episode: Box::new(episode),
                modified_at,
            })
            .collect())
    }
}
