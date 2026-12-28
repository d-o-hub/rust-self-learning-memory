//! Metadata-only reference summaries (issue #1469).
//!
//! [`assemble_summary`] turns a [`ReferenceSnapshot`] into the opt-in summary
//! view: one [`FindingReference`] per readable finding, in recording order,
//! under a count cap and then a serialized byte ceiling. The text of a finding
//! never enters the summary, so the summary cannot grow with finding length;
//! [`ReferenceSummary::payload_bytes`] is therefore stable for a given shape.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{FindingSource, ReferenceKind, SupersessionStatus};

/// Default ceiling for a reference summary payload in bytes.
pub const DEFAULT_SUMMARY_MAX_BYTES: usize = 1024;
/// Default cap on listed references.
pub const DEFAULT_MAX_REFERENCES: usize = 20;

/// Size and count budget for a reference summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceBudget {
    /// Serialized JSON ceiling in bytes.
    pub max_bytes: usize,
    /// Maximum references listed.
    pub max_references: usize,
}

impl Default for ReferenceBudget {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_SUMMARY_MAX_BYTES,
            max_references: DEFAULT_MAX_REFERENCES,
        }
    }
}

/// One finding exactly as the checkpoint recorded it.
///
/// Provenance and supersession are `Option`/[`SupersessionStatus::Unknown`] when
/// the record does not carry them; a reader sees "unknown", never a value
/// re-derived from today's state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedFinding {
    /// Checkpoint-scoped identifier the reference addresses.
    pub finding_id: String,
    /// Which bucket the finding came from.
    pub kind: ReferenceKind,
    /// Recorded text (kept out of every summary).
    pub text: String,
    /// Provenance as recorded, if any.
    #[serde(default)]
    pub source: Option<FindingSource>,
    /// Pointer to the evidence the finding rests on, if any.
    #[serde(default)]
    pub evidence_ref: Option<String>,
    /// Supersession as recorded at checkpoint time.
    #[serde(default)]
    pub supersession: SupersessionStatus,
}

/// Access and redaction rules applied to both views.
///
/// The owning surface (MCP tool or CLI command) fills this from the rules it
/// already enforces; the reference views never decide access themselves.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferencePolicy {
    /// Identifiers the owning rules mark restricted.
    #[serde(default)]
    pub restricted_findings: Vec<String>,
}

impl ReferencePolicy {
    /// Whether the owning rules restrict `finding_id`.
    #[must_use]
    pub fn restricts(&self, finding_id: &str) -> bool {
        self.restricted_findings
            .iter()
            .any(|restricted| restricted == finding_id)
    }
}

/// Immutable checkpoint snapshot that references are scoped to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceSnapshot {
    /// Checkpoint the snapshot was taken from.
    pub checkpoint_id: Uuid,
    /// Episode the checkpoint belongs to.
    pub episode_id: Uuid,
    /// Revision digest of the recorded state.
    pub revision: String,
    /// Findings in recording order.
    pub findings: Vec<RecordedFinding>,
    /// Identifiers recorded and later removed from the snapshot.
    #[serde(default)]
    pub removed_findings: Vec<String>,
}

impl ReferenceSnapshot {
    /// Look up a recorded finding by identifier.
    #[must_use]
    pub fn finding(&self, finding_id: &str) -> Option<&RecordedFinding> {
        self.findings
            .iter()
            .find(|finding| finding.finding_id == finding_id)
    }

    /// Whether the identifier is recorded as removed from the snapshot.
    #[must_use]
    pub fn is_removed(&self, finding_id: &str) -> bool {
        self.removed_findings
            .iter()
            .any(|removed| removed == finding_id)
    }
}

/// Metadata-only pointer to one recorded finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindingReference {
    /// Identifier to pass to a targeted read.
    pub finding_id: String,
    /// Which bucket the finding came from.
    pub kind: ReferenceKind,
    /// Revision the reference is scoped to.
    pub revision: String,
    /// Provenance as recorded.
    pub source: Option<FindingSource>,
    /// Pointer to the evidence the finding rests on.
    pub evidence_ref: Option<String>,
    /// Supersession as recorded.
    pub supersession: SupersessionStatus,
    /// Size of the recorded text in bytes, so a caller can budget the read.
    pub text_bytes: usize,
}

/// Exact account of what the summary left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryOmissions {
    /// Findings withheld by [`ReferencePolicy`].
    pub omitted_restricted: usize,
    /// Findings recorded as removed from the snapshot.
    pub omitted_removed: usize,
    /// Findings whose recorded text is empty, so no read could succeed.
    pub omitted_unreadable: usize,
    /// Findings dropped by the reference count cap.
    pub omitted_count_cap: usize,
    /// References dropped to stay under the byte ceiling.
    pub omitted_budget: usize,
    /// Whether the full-fidelity pack stays fetchable for the checkpoint.
    pub full_fidelity_available: bool,
}

impl Default for SummaryOmissions {
    fn default() -> Self {
        Self {
            omitted_restricted: 0,
            omitted_removed: 0,
            omitted_unreadable: 0,
            omitted_count_cap: 0,
            omitted_budget: 0,
            full_fidelity_available: true,
        }
    }
}

/// Opt-in summary view: references only, no finding text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceSummary {
    /// Checkpoint the summary was built from.
    pub checkpoint_id: Uuid,
    /// Episode the checkpoint belongs to.
    pub episode_id: Uuid,
    /// When the summary was built.
    pub timestamp: DateTime<Utc>,
    /// Revision every listed reference is scoped to.
    pub revision: String,
    /// Listed references, recording order.
    pub references: Vec<FindingReference>,
    /// Exact omission account.
    pub omitted: SummaryOmissions,
    /// Heuristic token estimate (`payload_bytes / 4`).
    pub approx_tokens: usize,
}

impl ReferenceSummary {
    /// Serialized JSON payload size in bytes (the budgeted unit).
    #[must_use]
    pub fn payload_bytes(&self) -> usize {
        serde_json::to_string(self)
            .map(|serialized| serialized.len())
            .unwrap_or(usize::MAX)
    }
}

/// Owned inputs for [`assemble_summary`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryInputs {
    /// Snapshot the references are scoped to.
    pub snapshot: ReferenceSnapshot,
    /// Access and redaction rules of the owning surface.
    pub policy: ReferencePolicy,
    /// Count and byte budget.
    pub budget: ReferenceBudget,
    /// Build timestamp.
    pub timestamp: DateTime<Utc>,
}

/// Assemble a budget-compliant reference summary.
///
/// Order of operations: policy and record filters (restricted, removed,
/// unreadable), then the reference count cap, then the serialized byte ceiling
/// applied by dropping references from the tail. Assembly is deterministic:
/// identical inputs produce identical bytes.
#[must_use]
pub fn assemble_summary(inputs: SummaryInputs) -> ReferenceSummary {
    let SummaryInputs {
        snapshot,
        policy,
        budget,
        timestamp,
    } = inputs;

    let mut omitted = SummaryOmissions::default();
    let mut references: Vec<FindingReference> = Vec::new();

    for finding in &snapshot.findings {
        if policy.restricts(&finding.finding_id) {
            omitted.omitted_restricted += 1;
            continue;
        }
        if snapshot.is_removed(&finding.finding_id) {
            omitted.omitted_removed += 1;
            continue;
        }
        if finding.text.trim().is_empty() {
            omitted.omitted_unreadable += 1;
            continue;
        }
        references.push(FindingReference {
            finding_id: finding.finding_id.clone(),
            kind: finding.kind,
            revision: snapshot.revision.clone(),
            source: finding.source.clone(),
            evidence_ref: finding.evidence_ref.clone(),
            supersession: finding.supersession.clone(),
            text_bytes: finding.text.len(),
        });
    }

    let over_cap = references.len().saturating_sub(budget.max_references);
    if over_cap > 0 {
        references.truncate(budget.max_references);
        omitted.omitted_count_cap = over_cap;
    }

    let mut summary = ReferenceSummary {
        checkpoint_id: snapshot.checkpoint_id,
        episode_id: snapshot.episode_id,
        timestamp,
        revision: snapshot.revision,
        references,
        omitted,
        approx_tokens: 0,
    };

    for _ in 0..10 {
        enforce_byte_budget(&mut summary, budget.max_bytes);
        let tokens = summary.payload_bytes() / 4;
        if summary.approx_tokens == tokens {
            break;
        }
        summary.approx_tokens = tokens;
    }
    enforce_byte_budget(&mut summary, budget.max_bytes);
    summary.approx_tokens = summary.payload_bytes() / 4;
    summary
}

/// Drop references from the tail until the payload fits. Best-effort when even
/// the empty summary exceeds the ceiling: the skeleton is returned, never text.
fn enforce_byte_budget(summary: &mut ReferenceSummary, max_bytes: usize) {
    while summary.payload_bytes() > max_bytes {
        if summary.references.pop().is_none() {
            return;
        }
        summary.omitted.omitted_budget += 1;
    }
}
