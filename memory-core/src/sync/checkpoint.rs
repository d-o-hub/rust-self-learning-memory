//! Destination-scoped incremental-sync checkpoints (issue #1331).
//!
//! A watermark is only meaningful for the cache it was written to. Before
//! #1331 the synchronizer kept a single figure on the *source*, so a source
//! already synced to cache A handed A's timestamp to a newly attached, still
//! empty cache B: B then skipped every row older than A's progress and stayed
//! permanently incomplete, with no way to ask for a full rebuild.
//!
//! Progress is therefore persisted per [`SyncDestination`] — the cache itself,
//! or a cache *generation* when an operator replaces a damaged file and picks a
//! new id. The key derivation lives here so every backend writes the same key
//! for the same destination:
//!
//! | destination | metadata key |
//! | --- | --- |
//! | [`SyncDestination::legacy`] | `sync_watermark_ms` |
//! | `SyncDestination::new("cache-b")` | `sync_watermark_ms:dest:63616368652d62` |
//!
//! The legacy key is read and written only for the legacy destination, so a
//! pre-#1331 record can never be misread as another destination's progress: a
//! scoped destination without its own key bootstraps from the caller's
//! baseline instead of trusting a stranger's timestamp.

use crate::{Error, Result};
use chrono::{DateTime, Utc};
use std::fmt;

/// Metadata key under which the pre-#1331 single-destination watermark was
/// persisted (milliseconds since the Unix epoch).
///
/// Still the key of [`SyncDestination::legacy`], so a cache that has been
/// syncing through the old single-key metadata resumes incrementally on the
/// first run after an upgrade instead of re-scanning.
pub const LEGACY_SYNC_WATERMARK_KEY: &str = "sync_watermark_ms";

/// Prefix of the destination-scoped watermark keys.
const SCOPED_SYNC_WATERMARK_PREFIX: &str = "sync_watermark_ms:dest:";

/// Lowercase hex digits, used to encode a destination id into its key.
const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// The destination cache an incremental sync records its progress for.
///
/// Progress is keyed by destination, so two caches attached to the same source
/// keep independent checkpoints and neither can move the other's forward.
/// [`SyncDestination::legacy`] is the pre-#1331 single destination and keeps
/// using the unscoped metadata key; every other destination is identified by a
/// stable caller-chosen id, encoded so ids can never collide with each other or
/// with the legacy key.
///
/// Choosing a fresh id for a replacement cache is a cache *generation*: it
/// guarantees the new file does not inherit the old one's progress.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SyncDestination {
    /// `None` is the pre-#1331 destination (unscoped metadata key).
    id: Option<String>,
}

impl SyncDestination {
    /// The pre-#1331 single destination, persisted under
    /// [`LEGACY_SYNC_WATERMARK_KEY`].
    ///
    /// This is the default, so existing single-cache deployments keep their
    /// restart semantics unchanged after upgrading.
    #[must_use]
    pub fn legacy() -> Self {
        Self { id: None }
    }

    /// A destination identified by a stable caller-chosen id.
    ///
    /// Use the cache file path, a cache generation, or any other value that
    /// stays stable across restarts of *that* cache and differs from every
    /// other cache synced from the same source.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] when `id` is empty or only whitespace,
    /// which cannot identify a destination.
    pub fn new(id: impl Into<String>) -> Result<Self> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(Error::InvalidInput(
                "sync destination id must not be empty".to_string(),
            ));
        }
        Ok(Self { id: Some(id) })
    }

    /// Whether this is the pre-#1331 single destination.
    #[must_use]
    pub fn is_legacy(&self) -> bool {
        self.id.is_none()
    }

    /// The caller-chosen id, or `None` for the legacy destination.
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// The metadata key this destination's watermark is persisted under.
    ///
    /// Scoped ids are hex-encoded, so the key is injective (no id can be
    /// mistaken for another, whatever separators it contains) and stays plain
    /// ASCII for both the Turso `metadata` table and the redb metadata table.
    #[must_use]
    pub fn metadata_key(&self) -> String {
        let Some(id) = &self.id else {
            return LEGACY_SYNC_WATERMARK_KEY.to_string();
        };

        let mut key = String::with_capacity(SCOPED_SYNC_WATERMARK_PREFIX.len() + id.len() * 2);
        key.push_str(SCOPED_SYNC_WATERMARK_PREFIX);
        for byte in id.as_bytes() {
            key.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
            key.push(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]));
        }
        key
    }
}

impl Default for SyncDestination {
    fn default() -> Self {
        Self::legacy()
    }
}

impl fmt::Display for SyncDestination {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.id {
            None => f.write_str("legacy"),
            Some(id) => write!(f, "{id}"),
        }
    }
}

/// How a sync run resolves the watermark it starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncMode {
    /// Resume from the deepest checkpoint the destination already has: the
    /// in-memory one, then the durable one, then the caller's baseline.
    ///
    /// This is the pre-#1331 behaviour, now scoped to the destination. A
    /// destination without a checkpoint of its own *bootstraps* from the
    /// baseline — which never skips a row.
    #[default]
    Incremental,
    /// Ignore every checkpoint of the destination and rescan from the caller's
    /// baseline.
    ///
    /// Use this for a replacement cache, for a cache whose checkpoint is
    /// damaged, or to repair a cache that is known to be incomplete.
    Rebuild,
}

impl SyncMode {
    /// Whether this run must ignore the destination's existing checkpoints.
    #[must_use]
    pub fn is_rebuild(self) -> bool {
        matches!(self, Self::Rebuild)
    }
}

/// Resolve the watermark an incremental run starts from.
///
/// `in_memory` is this process's progress for the destination and `durable` the
/// persisted one; both are ignored by [`SyncMode::Rebuild`], which starts over
/// from `baseline`. Keeping the resolution pure makes the precedence
/// (`in-memory` → `durable` → `baseline`) testable without a backend.
#[must_use]
pub(crate) fn select_start_watermark(
    mode: SyncMode,
    in_memory: Option<DateTime<Utc>>,
    durable: Option<DateTime<Utc>>,
    baseline: DateTime<Utc>,
) -> DateTime<Utc> {
    if mode.is_rebuild() {
        return baseline;
    }
    in_memory.or(durable).unwrap_or(baseline)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_keep_legacy_destination_on_the_unscoped_key() {
        // Given/When: the pre-#1331 destination
        let destination = SyncDestination::legacy();

        // Then: it persists under the exact legacy key and reports no id
        assert!(destination.is_legacy());
        assert_eq!(destination.id(), None);
        assert_eq!(destination.metadata_key(), LEGACY_SYNC_WATERMARK_KEY);
        assert_eq!(SyncDestination::default(), destination);
    }

    #[test]
    fn should_scoped_key_differ_per_destination_and_never_collide() {
        // Given: ids that would collide under naive concatenation
        let ids = ["cache-a", "cache-b", "cache:a", "cache", "a:b", "a", "A"];

        // When: deriving every metadata key
        let keys: Vec<String> = ids
            .iter()
            .map(|id| SyncDestination::new(*id).unwrap().metadata_key())
            .collect();

        // Then: no destination shares a key, and none reuses the legacy key
        let unique: std::collections::HashSet<&String> = keys.iter().collect();
        assert_eq!(unique.len(), ids.len(), "keys must be injective: {keys:?}");
        assert!(!keys.contains(&LEGACY_SYNC_WATERMARK_KEY.to_string()));

        // Then: the encoding is stable and prefixed for debuggability
        assert_eq!(
            SyncDestination::new("cache-b").unwrap().metadata_key(),
            "sync_watermark_ms:dest:63616368652d62"
        );
    }

    #[test]
    fn should_reject_an_empty_destination_id() {
        // Given/When: ids that cannot identify a destination
        for id in ["", "   ", "\t\n"] {
            let result = SyncDestination::new(id);

            // Then: they are rejected instead of silently becoming the legacy key
            assert!(
                matches!(result, Err(Error::InvalidInput(_))),
                "{id:?} must be rejected"
            );
        }
    }

    #[test]
    fn should_display_the_legacy_destination_and_a_scoped_id_verbatim() {
        // Given: the unscoped destination and one with a caller-chosen id
        let legacy = SyncDestination::legacy();
        let scoped = SyncDestination::new("cache-b").unwrap();

        // When/Then: operators see a stable label, and a scoped id prints as given
        assert_eq!(legacy.to_string(), "legacy");
        assert_eq!(scoped.to_string(), "cache-b");
    }

    #[test]
    fn should_prefer_in_memory_then_durable_then_baseline() {
        // Given: a baseline and two checkpoints
        let baseline = Utc::now() - chrono::Duration::hours(3);
        let durable = baseline + chrono::Duration::hours(1);
        let in_memory = baseline + chrono::Duration::hours(2);

        // When/Then: incremental resolution prefers the deepest checkpoint
        assert_eq!(
            select_start_watermark(
                SyncMode::Incremental,
                Some(in_memory),
                Some(durable),
                baseline
            ),
            in_memory
        );
        assert_eq!(
            select_start_watermark(SyncMode::Incremental, None, Some(durable), baseline),
            durable
        );
        assert_eq!(
            select_start_watermark(SyncMode::Incremental, None, None, baseline),
            baseline
        );

        // When/Then: a rebuild ignores both and starts over from the baseline
        assert_eq!(
            select_start_watermark(SyncMode::Rebuild, Some(in_memory), Some(durable), baseline),
            baseline
        );
    }
}
