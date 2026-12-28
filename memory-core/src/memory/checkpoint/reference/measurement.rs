//! Byte measurement for the handoff-reference experiment (issue #1469).
//!
//! The experiment replays two investigations on identical checkpoints and
//! compares what a resumed worker pays:
//!
//! - **baseline**: fetch the compact pack (one call, the whole pack) or the
//!   full pack for audit;
//! - **selective**: fetch the reference summary once, then read exactly the
//!   findings the investigation needs.
//!
//! Cost is the sum of the serialized payloads a worker receives, plus the call
//! count. Correctness is separate and stricter than cost: a selective route only
//! counts as preserving evidence when every needed finding resolves, is not
//! truncated, and carries the text the checkpoint recorded.
//!
//! The verdict is positive when at least one case saves bytes *and* preserves
//! its evidence; otherwise the current lookup suffices and no surface is built.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::read::{ReferenceReadRequest, resolve_reference};
use super::summary::{
    ReferenceBudget, ReferencePolicy, ReferenceSnapshot, SummaryInputs, assemble_summary,
};

/// One replay case measured against a fixed checkpoint snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasureCase {
    /// Stable case identifier used in the recorded result.
    pub case_id: String,
    /// Snapshot both routes are measured on.
    pub snapshot: ReferenceSnapshot,
    /// Access and redaction rules of the owning surface.
    pub policy: ReferencePolicy,
    /// Summary budget.
    pub budget: ReferenceBudget,
    /// Summary build timestamp.
    pub timestamp: DateTime<Utc>,
    /// Size of the compact pack for the same checkpoint, in bytes.
    pub compact_bytes: usize,
    /// Size of the full pack for the same checkpoint, in bytes.
    pub full_bytes: usize,
    /// Findings the investigation actually needs.
    pub needed_findings: Vec<String>,
    /// Ceiling passed to each targeted read.
    pub read_max_bytes: usize,
}

/// Measured cost and correctness of one case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaseMeasurement {
    /// Case identifier.
    pub case_id: String,
    /// Compact pack size for the same checkpoint.
    pub compact_bytes: usize,
    /// Full pack size for the same checkpoint.
    pub full_bytes: usize,
    /// Reference summary size.
    pub summary_bytes: usize,
    /// Sum of the resolved findings' sizes.
    pub read_bytes: usize,
    /// `summary_bytes + read_bytes`.
    pub selective_bytes: usize,
    /// Calls the selective route makes (summary plus one per needed finding).
    pub calls: usize,
    /// Whether the selective route costs fewer bytes than the compact pack.
    pub saves: bool,
    /// Whether every needed finding resolved complete and unchanged.
    pub evidence_preserved: bool,
    /// Needed findings that failed to resolve or came back truncated.
    pub unresolved: Vec<String>,
}

/// Outcome of the recorded comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementVerdict {
    /// At least one case saves bytes without losing evidence.
    TargetedReadSaves,
    /// No case saves bytes; the current compact/full lookup suffices.
    CurrentLookupSufficient,
}

/// Recorded comparison across cases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeasurementReport {
    /// Per-case measurements, in input order.
    pub cases: Vec<CaseMeasurement>,
    /// Aggregate verdict.
    pub verdict: MeasurementVerdict,
}

impl MeasurementReport {
    /// Cases that beat the compact pack.
    #[must_use]
    pub fn saving_cases(&self) -> Vec<&CaseMeasurement> {
        self.cases.iter().filter(|case| case.saves).collect()
    }
}

/// Replay every case and decide whether targeted reads are worth a surface.
#[must_use]
pub fn measure(cases: &[MeasureCase]) -> MeasurementReport {
    let measurements: Vec<CaseMeasurement> = cases.iter().map(measure_case).collect();

    let verdict = if measurements
        .iter()
        .any(|case| case.saves && case.evidence_preserved)
    {
        MeasurementVerdict::TargetedReadSaves
    } else {
        MeasurementVerdict::CurrentLookupSufficient
    };

    MeasurementReport {
        cases: measurements,
        verdict,
    }
}

fn measure_case(case: &MeasureCase) -> CaseMeasurement {
    let summary = assemble_summary(SummaryInputs {
        snapshot: case.snapshot.clone(),
        policy: case.policy.clone(),
        budget: case.budget.clone(),
        timestamp: case.timestamp,
    });
    let summary_bytes = summary.payload_bytes();

    let listed: Vec<&str> = summary
        .references
        .iter()
        .map(|reference| reference.finding_id.as_str())
        .collect();

    let mut read_bytes = 0usize;
    let mut unresolved = Vec::new();
    for finding_id in &case.needed_findings {
        if !listed.contains(&finding_id.as_str()) {
            unresolved.push(finding_id.clone());
            continue;
        }
        let request = ReferenceReadRequest {
            checkpoint_id: case.snapshot.checkpoint_id,
            revision: case.snapshot.revision.clone(),
            finding_id: finding_id.clone(),
            max_bytes: case.read_max_bytes,
            policy: case.policy.clone(),
        };
        match resolve_reference(&case.snapshot, &request) {
            Ok(resolved) => {
                read_bytes += resolved.payload_bytes;
                let unchanged = case
                    .snapshot
                    .finding(finding_id)
                    .is_some_and(|record| record.text == resolved.text);
                if resolved.truncated || !unchanged {
                    unresolved.push(finding_id.clone());
                }
            }
            Err(_) => unresolved.push(finding_id.clone()),
        }
    }

    let selective_bytes = summary_bytes + read_bytes;
    CaseMeasurement {
        case_id: case.case_id.clone(),
        compact_bytes: case.compact_bytes,
        full_bytes: case.full_bytes,
        summary_bytes,
        read_bytes,
        selective_bytes,
        calls: 1 + case.needed_findings.len(),
        saves: selective_bytes < case.compact_bytes,
        evidence_preserved: unresolved.is_empty(),
        unresolved,
    }
}
