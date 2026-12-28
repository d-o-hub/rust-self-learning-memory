//! Checkpoint-scoped finding references and targeted reads (issue #1469).
//!
//! The compact handoff profile (issue #965) carries the text of every retained
//! finding, so a resumed worker that needs the evidence for exactly one finding
//! still pays for the whole pack. This module prototypes the alternative the
//! [handoff experiment](https://github.com/d-o-hub/rust-self-learning-memory/issues/1469)
//! asks for: an opt-in summary that lists metadata-only references, plus a
//! read-only resolution of a single reference against the checkpoint snapshot
//! it was recorded from.
//!
//! ## Contract
//!
//! - **Metadata only.** A [`FindingReference`] never embeds finding text; it
//!   carries the identifier, kind, snapshot revision, provenance, evidence
//!   reference, supersession status and the byte size of the recorded text.
//! - **Explicit provenance.** [`FindingSource`] separates a result the episode's
//!   extractor *reported* from evidence that is *independently verifiable*
//!   against a recorded step. A record without provenance stays
//!   [`None`] and is serialized as `null`; nothing is backfilled.
//! - **No silent fallback.** A targeted read returns either one bounded
//!   [`ResolvedFinding`] or an explicit [`ReferenceReadError`]; it never widens
//!   to the compact or full pack.
//! - **Caller-supplied rules.** Access and redaction stay with the caller's
//!   existing rules through [`ReferencePolicy`]: restricted findings never
//!   appear in a summary and a targeted read refuses them.
//! - **Bounded responses.** Both views serialize under a byte budget, and an
//!   impossible budget is a defined error rather than an oversized payload.
//!
//! The module is a pure comparison: it neither reads nor writes the store, and
//! no CLI or MCP surface exposes it. [`measure()`] records the byte comparison
//! that decides whether that parity is worth building; the recorded outcome
//! lives in `plans/STATUS/spikes/handoff-reference-2026-12-28.json`.

mod measurement;
mod read;
mod summary;

pub use measurement::{
    CaseMeasurement, MeasureCase, MeasurementReport, MeasurementVerdict, measure,
};
pub use read::{
    MIN_READ_BYTES, ReferenceReadError, ReferenceReadRequest, ResolvedFinding, resolve_reference,
};
pub use summary::{
    DEFAULT_MAX_REFERENCES, DEFAULT_SUMMARY_MAX_BYTES, FindingReference, RecordedFinding,
    ReferenceBudget, ReferencePolicy, ReferenceSnapshot, ReferenceSummary, SummaryInputs,
    SummaryOmissions, assemble_summary,
};

use serde::{Deserialize, Serialize};

/// Which recorded finding a reference points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceKind {
    /// An approach that worked.
    Worked,
    /// An approach that failed.
    Failed,
    /// A salient fact extracted from the episode.
    Fact,
    /// A critical decision recorded for the episode.
    Decision,
}

impl ReferenceKind {
    /// Stable wire name for receipts and logs.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Worked => "worked",
            Self::Failed => "failed",
            Self::Fact => "fact",
            Self::Decision => "decision",
        }
    }
}

/// How a recorded finding's text came to exist at checkpoint time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FindingSource {
    /// Reported by the episode's salient-features extractor; a claim, not proof.
    Reported {
        /// Extractor that produced the finding.
        extractor: String,
    },
    /// Independently verifiable against a step of the checkpointed snapshot.
    Evidence {
        /// 1-indexed step number in the source episode.
        step_number: usize,
    },
}

/// Whether a recorded finding is still the current record.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SupersessionStatus {
    /// Still the current record for the checkpoint.
    Current,
    /// Replaced by a later record; the identifier is the replacement.
    Superseded {
        /// Identifier of the record that replaced this one.
        by: String,
    },
    /// Not recorded at build time; never inferred from current values.
    #[default]
    Unknown,
}

#[cfg(test)]
#[path = "reference_tests.rs"]
mod tests;
