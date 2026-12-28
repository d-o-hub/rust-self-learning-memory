//! Read-only resolution of one checkpoint-scoped reference (issue #1469).
//!
//! [`resolve_reference`] answers "what did the checkpoint record for this
//! finding?" and nothing more. Every refusal is an explicit
//! [`ReferenceReadError`] variant: a reference built for another checkpoint, an
//! identifier that is unknown or was removed, a malformed record, a record
//! scoped to a different snapshot revision, a finding the owning policy
//! restricts, or a budget that cannot hold even an empty response. None of the
//! variants falls back to the compact or the full pack.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::summary::{RecordedFinding, ReferencePolicy, ReferenceSnapshot};
use super::{FindingSource, ReferenceKind, SupersessionStatus};

/// Recommended floor for a targeted read budget.
///
/// A response is metadata plus text, and the metadata alone serializes to a few
/// hundred bytes, so a ceiling below this constant normally cannot hold a
/// finding at all. Callers under it get
/// [`ReferenceReadError::BudgetImpossible`] rather than an oversized payload.
pub const MIN_READ_BYTES: usize = 512;

/// A request to resolve one reference, read-only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceReadRequest {
    /// Checkpoint the caller believes the reference belongs to.
    pub checkpoint_id: Uuid,
    /// Revision the reference was listed under (`FindingReference::revision`).
    pub revision: String,
    /// Identifier of the reference to resolve.
    pub finding_id: String,
    /// Ceiling for the complete serialized response, metadata included.
    pub max_bytes: usize,
    /// Access and redaction rules of the owning surface.
    pub policy: ReferencePolicy,
}

/// One finding resolved against the snapshot it was recorded from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedFinding {
    /// Identifier that was resolved.
    pub finding_id: String,
    /// Which bucket the finding came from.
    pub kind: ReferenceKind,
    /// Checkpoint the record belongs to.
    pub checkpoint_id: Uuid,
    /// Episode the checkpoint belongs to.
    pub episode_id: Uuid,
    /// Revision the record was resolved under.
    pub revision: String,
    /// Provenance as recorded.
    pub source: Option<FindingSource>,
    /// Pointer to the evidence the finding rests on.
    pub evidence_ref: Option<String>,
    /// Supersession as recorded.
    pub supersession: SupersessionStatus,
    /// Recorded text, truncated only to meet the budget.
    pub text: String,
    /// Whether `text` was cut to meet the budget.
    pub truncated: bool,
    /// Size of this response once serialized, metadata included.
    pub payload_bytes: usize,
}

impl ResolvedFinding {
    /// Recompute the serialized response size.
    #[must_use]
    pub fn serialized_bytes(&self) -> usize {
        serde_json::to_string(self)
            .map(|serialized| serialized.len())
            .unwrap_or(usize::MAX)
    }
}

/// Explicit refusal of a targeted read. Never a partial or widened payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum ReferenceReadError {
    /// The reference was not built for the checkpoint the caller passed.
    #[error("finding {finding_id} belongs to checkpoint {owned}, not {requested}")]
    CrossCheckpoint {
        /// Checkpoint the caller asked for.
        requested: Uuid,
        /// Checkpoint that owns the record.
        owned: Uuid,
        /// Identifier that was requested.
        finding_id: String,
    },
    /// No such identifier in the snapshot.
    #[error("unknown finding {finding_id} in checkpoint {checkpoint_id}")]
    Unknown {
        /// Checkpoint that was searched.
        checkpoint_id: Uuid,
        /// Identifier that was requested.
        finding_id: String,
    },
    /// The identifier was recorded and later removed from the snapshot.
    #[error("finding {finding_id} was removed from checkpoint {checkpoint_id}")]
    Removed {
        /// Checkpoint that recorded the identifier.
        checkpoint_id: Uuid,
        /// Identifier that was requested.
        finding_id: String,
    },
    /// The record exists but cannot be read as recorded.
    #[error("finding {finding_id} is malformed: {reason}")]
    Malformed {
        /// Identifier that was requested.
        finding_id: String,
        /// Why the record cannot be used.
        reason: String,
    },
    /// The record was listed under a different snapshot revision.
    #[error(
        "finding {finding_id} was recorded under revision {recorded_revision}, snapshot is {current_revision}"
    )]
    Stale {
        /// Identifier that was requested.
        finding_id: String,
        /// Revision the reference was listed under.
        recorded_revision: String,
        /// Revision the snapshot carries now.
        current_revision: String,
    },
    /// The owning policy restricts the finding.
    #[error("finding {finding_id} is restricted by policy")]
    Restricted {
        /// Identifier that was requested.
        finding_id: String,
    },
    /// The budget cannot hold the response, even with an empty text.
    #[error("budget {max_bytes} cannot hold the {required_bytes}-byte response for {finding_id}")]
    BudgetImpossible {
        /// Identifier that was requested.
        finding_id: String,
        /// Smallest response this record can produce.
        required_bytes: usize,
        /// Ceiling the caller supplied.
        max_bytes: usize,
    },
}

/// Resolve one reference read-only against the snapshot that recorded it.
#[must_use = "the resolved finding or the explicit refusal must be handled"]
pub fn resolve_reference(
    snapshot: &ReferenceSnapshot,
    request: &ReferenceReadRequest,
) -> Result<ResolvedFinding, ReferenceReadError> {
    if snapshot.checkpoint_id != request.checkpoint_id {
        return Err(ReferenceReadError::CrossCheckpoint {
            requested: request.checkpoint_id,
            owned: snapshot.checkpoint_id,
            finding_id: request.finding_id.clone(),
        });
    }

    if snapshot.is_removed(&request.finding_id) {
        return Err(ReferenceReadError::Removed {
            checkpoint_id: snapshot.checkpoint_id,
            finding_id: request.finding_id.clone(),
        });
    }

    let Some(record) = snapshot.finding(&request.finding_id) else {
        return Err(ReferenceReadError::Unknown {
            checkpoint_id: snapshot.checkpoint_id,
            finding_id: request.finding_id.clone(),
        });
    };

    if record.text.trim().is_empty() {
        return Err(ReferenceReadError::Malformed {
            finding_id: record.finding_id.clone(),
            reason: "recorded text is empty".to_string(),
        });
    }

    if request.policy.restricts(&record.finding_id) {
        return Err(ReferenceReadError::Restricted {
            finding_id: record.finding_id.clone(),
        });
    }

    if request.revision != snapshot.revision {
        return Err(ReferenceReadError::Stale {
            finding_id: record.finding_id.clone(),
            recorded_revision: request.revision.clone(),
            current_revision: snapshot.revision.clone(),
        });
    }

    fit_budget(
        ResolvedFinding::from_record(snapshot, record),
        request.max_bytes,
    )
}

impl ResolvedFinding {
    fn from_record(snapshot: &ReferenceSnapshot, record: &RecordedFinding) -> Self {
        Self {
            finding_id: record.finding_id.clone(),
            kind: record.kind,
            checkpoint_id: snapshot.checkpoint_id,
            episode_id: snapshot.episode_id,
            revision: snapshot.revision.clone(),
            source: record.source.clone(),
            evidence_ref: record.evidence_ref.clone(),
            supersession: record.supersession.clone(),
            text: record.text.clone(),
            truncated: false,
            payload_bytes: 0,
        }
    }
}

/// Shrink the text until the complete serialized response fits `max_bytes`.
fn fit_budget(
    mut resolved: ResolvedFinding,
    max_bytes: usize,
) -> Result<ResolvedFinding, ReferenceReadError> {
    let original: Vec<char> = resolved.text.chars().collect();
    let mut kept = original.len();

    loop {
        settle_payload_bytes(&mut resolved);
        let bytes = resolved.payload_bytes;
        if bytes <= max_bytes {
            return Ok(resolved);
        }
        if kept == 0 {
            return Err(ReferenceReadError::BudgetImpossible {
                finding_id: resolved.finding_id.clone(),
                required_bytes: bytes,
                max_bytes,
            });
        }
        let excess = bytes - max_bytes;
        let drop = excess.clamp(1, kept);
        kept -= drop;
        resolved.text = original.iter().take(kept).collect();
        resolved.truncated = true;
    }
}

/// Converge `payload_bytes` on the size of the serialization that contains it.
fn settle_payload_bytes(resolved: &mut ResolvedFinding) {
    for _ in 0..8 {
        let bytes = resolved.serialized_bytes();
        if resolved.payload_bytes == bytes {
            return;
        }
        resolved.payload_bytes = bytes;
    }
}
