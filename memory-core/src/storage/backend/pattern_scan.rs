//! Strict pattern scanning for callers that cannot accept a lossy list.
//!
//! [`StorageBackend::get_all_patterns`](crate::StorageBackend::get_all_patterns)
//! is deliberately tolerant: a backend that stores rows as opaque bytes skips an
//! entry it cannot decode, so one stale row cannot break interactive listing
//! (issue #831). A backup cannot be tolerant — an omitted pattern is silently
//! missing from the archive while `verify` still passes, because the envelope
//! only counts the rows that were read. These types carry what a strict scan
//! refused, so the caller can refuse to publish instead.

use crate::Pattern;

/// A stored pattern row a backend could not decode.
///
/// It names the row and the cause; it never carries the stored bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejectedPattern {
    /// The row key, so an operator can inspect or remove that row.
    pub key: String,
    /// Why the row could not be decoded.
    pub reason: String,
}

impl RejectedPattern {
    /// A refused row: its key and the decode failure.
    #[must_use]
    pub fn new(key: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            reason: reason.into(),
        }
    }
}

/// What a strict pattern scan read and what it refused.
#[derive(Debug, Clone, Default)]
pub struct PatternScan {
    /// Every row that decoded.
    pub patterns: Vec<Pattern>,
    /// Every row that did not.
    pub rejected: Vec<RejectedPattern>,
}

impl PatternScan {
    /// An empty scan: no rows read, nothing refused.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether every stored row decoded.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.rejected.is_empty()
    }
}
