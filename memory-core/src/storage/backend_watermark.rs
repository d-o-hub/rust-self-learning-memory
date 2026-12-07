//! Incremental-sync watermark capabilities for storage backends.
//!
//! Split out of the main [`StorageBackend`](crate::storage::StorageBackend)
//! trait to keep `backend/mod.rs` within the per-file LOC budget. These
//! methods are only needed by the storage synchronizer, which bounds its source
//! backend on this trait in addition to `StorageBackend`.
//!
//! Watermarks are scoped by [`SyncDestination`] (issue #1331). A single
//! source-side figure is not enough: it belongs to whichever cache wrote it
//! last, so a newly attached cache would inherit progress it never made and
//! silently skip everything older than it. Persisting per destination keeps
//! the restart semantics for a known cache while giving a replacement cache an
//! independent checkpoint.

use crate::sync::SyncDestination;
use crate::{Episode, Error, Result};
use async_trait::async_trait;
use uuid::Uuid;

/// Modification-watermark queries and durable watermark persistence.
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

    /// Load the durably persisted incremental-sync watermark of `destination`,
    /// if any.
    ///
    /// The synchronizer resumes from this value across process restarts so a
    /// lookback shorter than the downtime cannot re-base the window forward and
    /// skip modifications. Implementations must key the record by
    /// [`SyncDestination::metadata_key`] so that one destination's progress is
    /// never returned for another: an empty cache attached to a source that has
    /// already synced a different cache must find no record and bootstrap from
    /// the caller's baseline.
    ///
    /// # Default implementation
    ///
    /// Returns `None` (no durability), which is safe: a backend without durable
    /// metadata re-scans from the caller's baseline and the idempotent cache
    /// write absorbs the overlap. Backends with durable metadata (Turso, redb)
    /// override it.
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
    /// Called only after a whole page has been written to the cache. The default
    /// is a no-op for backends without durable metadata; the in-memory watermark
    /// still governs the current process.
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
}
