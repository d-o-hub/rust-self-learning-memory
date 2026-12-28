//! Sync types and configuration

use std::time::Duration;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::Episode;

/// One ordered change in a source's episode modification stream.
#[derive(Debug, Clone)]
pub enum EpisodeSyncChange {
    /// Insert or replace an episode at its modification watermark.
    Upsert {
        episode: Box<Episode>,
        modified_at: DateTime<Utc>,
    },
    /// Remove an episode at its confirmed deletion watermark.
    Delete {
        episode_id: Uuid,
        deleted_at: DateTime<Utc>,
    },
}

impl EpisodeSyncChange {
    /// The keyset cursor for this change.
    pub fn cursor(&self) -> (DateTime<Utc>, Uuid) {
        match self {
            Self::Upsert {
                episode,
                modified_at,
            } => (*modified_at, episode.episode_id),
            Self::Delete {
                episode_id,
                deleted_at,
            } => (*deleted_at, *episode_id),
        }
    }
}

/// Synchronization state tracking
#[derive(Debug, Clone, Default)]
pub struct SyncState {
    /// Last successful sync timestamp
    pub last_sync: Option<chrono::DateTime<chrono::Utc>>,
    /// Number of sync operations performed
    pub sync_count: u64,
    /// Last error message if any
    pub last_error: Option<String>,
    /// Highest episode modification watermark that has been synced.
    ///
    /// Every episode with `modified_at < modified_watermark` has been written to
    /// the cache; the boundary millisecond itself is re-scanned on the next run
    /// (inclusive `since`) and deduplicated by the idempotent cache write. The
    /// watermark only advances after a whole page succeeds, so a failed page
    /// leaves it pointing at the last durable progress. It is mirrored durably
    /// through
    /// [`StorageBackend::save_sync_watermark`](crate::storage::StorageBackend::save_sync_watermark),
    /// keyed by the synchronizer's
    /// [`SyncDestination`](crate::sync::SyncDestination), so a restart resumes
    /// instead of re-basing the window and a different cache cannot inherit it.
    pub modified_watermark: Option<chrono::DateTime<chrono::Utc>>,
}

/// Configuration for storage synchronization
#[derive(Debug, Clone)]
pub struct SyncConfig {
    /// Interval between periodic syncs
    pub sync_interval: Duration,
    /// Maximum number of items to sync in one batch
    pub batch_size: usize,
    /// Whether to sync patterns
    pub sync_patterns: bool,
    /// Whether to sync heuristics
    pub sync_heuristics: bool,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            sync_interval: Duration::from_secs(300), // 5 minutes
            batch_size: 100,
            sync_patterns: true,
            sync_heuristics: true,
        }
    }
}

/// Synchronization statistics
#[derive(Debug, Clone, Default)]
pub struct SyncStats {
    /// Number of episodes synced
    pub episodes_synced: usize,
    /// Number of confirmed episode deletions replayed
    pub episodes_deleted: usize,
    /// Number of patterns synced
    pub patterns_synced: usize,
    /// Number of heuristics synced
    pub heuristics_synced: usize,
    /// Number of conflicts resolved
    pub conflicts_resolved: usize,
    /// Number of errors encountered
    pub errors: usize,
}
