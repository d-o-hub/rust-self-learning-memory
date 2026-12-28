//! Tests for checkpoint-scoped references, targeted reads and the byte
//! measurement (issue #1469).

use super::*;
use crate::episode::ExecutionStep;
use crate::memory::checkpoint::{CompactInputs, HandoffBudget, HandoffPack, assemble_compact};
use crate::types::ExecutionResult;
use chrono::{DateTime, TimeZone, Utc};
use uuid::Uuid;

const CHECKPOINT: Uuid = Uuid::from_u128(0x1469_0000_0000_0000_0000_0000_0000_0001);
const EPISODE: Uuid = Uuid::from_u128(0x1469_0000_0000_0000_0000_0000_0000_0002);

fn fixed_time() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 28, 12, 0, 0)
        .single()
        .unwrap_or_else(Utc::now)
}

fn finding_text(index: usize) -> String {
    format!("finding {index}: {}", "detail ".repeat(25))
}

fn snapshot(count: usize, revision: &str) -> ReferenceSnapshot {
    let findings = (1..=count)
        .map(|index| RecordedFinding {
            finding_id: format!("f-{index}"),
            kind: match index % 3 {
                0 => ReferenceKind::Fact,
                1 => ReferenceKind::Worked,
                _ => ReferenceKind::Failed,
            },
            text: finding_text(index),
            source: if index % 4 == 0 {
                None
            } else {
                Some(FindingSource::Reported {
                    extractor: "salient_extractor".to_string(),
                })
            },
            evidence_ref: Some(format!("step:{index}")),
            supersession: if index % 4 == 0 {
                SupersessionStatus::Unknown
            } else if index % 5 == 0 {
                SupersessionStatus::Superseded {
                    by: format!("f-{}", index + 1),
                }
            } else {
                SupersessionStatus::Current
            },
        })
        .collect();

    ReferenceSnapshot {
        checkpoint_id: CHECKPOINT,
        episode_id: EPISODE,
        revision: revision.to_string(),
        findings,
        removed_findings: Vec::new(),
    }
}

fn summary_of(snapshot: ReferenceSnapshot, policy: ReferencePolicy) -> ReferenceSummary {
    assemble_summary(SummaryInputs {
        snapshot,
        policy,
        budget: ReferenceBudget::default(),
        timestamp: fixed_time(),
    })
}

fn request(finding_id: &str, revision: &str, max_bytes: usize) -> ReferenceReadRequest {
    ReferenceReadRequest {
        checkpoint_id: CHECKPOINT,
        revision: revision.to_string(),
        finding_id: finding_id.to_string(),
        max_bytes,
        policy: ReferencePolicy::default(),
    }
}

#[test]
fn summary_lists_metadata_without_finding_text() {
    let snapshot = snapshot(3, "rev-1");
    let summary = summary_of(snapshot.clone(), ReferencePolicy::default());

    assert_eq!(summary.references.len(), 3);
    assert_eq!(summary.revision, "rev-1");
    assert_eq!(summary.references[0].finding_id, "f-1");
    assert_eq!(summary.references[0].kind, ReferenceKind::Worked);
    assert_eq!(summary.references[0].revision, "rev-1");
    assert_eq!(
        summary.references[0].text_bytes,
        snapshot.findings[0].text.len()
    );

    let serialized = serde_json::to_string(&summary).unwrap();
    assert!(!serialized.contains("detail"));
    assert_eq!(summary.payload_bytes(), serialized.len());
}

#[test]
fn summary_keeps_unknown_provenance_unknown() {
    let snapshot = snapshot(4, "rev-1");
    let summary = summary_of(snapshot, ReferencePolicy::default());

    let unknown = &summary.references[3];
    assert_eq!(unknown.finding_id, "f-4");
    assert!(unknown.source.is_none());
    assert_eq!(unknown.supersession, SupersessionStatus::Unknown);

    let serialized = serde_json::to_string(unknown).unwrap();
    assert!(serialized.contains("\"source\":null"));
}

#[test]
fn summary_withholds_restricted_removed_and_unreadable_findings() {
    let mut snapshot = snapshot(4, "rev-1");
    snapshot.removed_findings = vec!["f-2".to_string()];
    snapshot.findings[3].text = String::new();
    let policy = ReferencePolicy {
        restricted_findings: vec!["f-3".to_string()],
    };

    let summary = summary_of(snapshot, policy);

    let listed: Vec<&str> = summary
        .references
        .iter()
        .map(|reference| reference.finding_id.as_str())
        .collect();
    assert_eq!(listed, vec!["f-1"]);
    assert_eq!(summary.omitted.omitted_removed, 1);
    assert_eq!(summary.omitted.omitted_restricted, 1);
    assert_eq!(summary.omitted.omitted_unreadable, 1);

    let serialized = serde_json::to_string(&summary).unwrap();
    assert!(!serialized.contains("detail"));
}

#[test]
fn summary_is_deterministic() {
    let inputs = SummaryInputs {
        snapshot: snapshot(6, "rev-1"),
        policy: ReferencePolicy::default(),
        budget: ReferenceBudget::default(),
        timestamp: fixed_time(),
    };

    let first = assemble_summary(inputs.clone());
    let second = assemble_summary(inputs);

    assert_eq!(first, second);
    assert_eq!(first.payload_bytes(), second.payload_bytes());
}

#[test]
fn summary_applies_count_cap_then_byte_budget() {
    let capped = assemble_summary(SummaryInputs {
        snapshot: snapshot(6, "rev-1"),
        policy: ReferencePolicy::default(),
        budget: ReferenceBudget {
            max_references: 2,
            ..ReferenceBudget::default()
        },
        timestamp: fixed_time(),
    });
    assert_eq!(capped.references.len(), 2);
    assert_eq!(capped.omitted.omitted_count_cap, 4);

    let squeezed = assemble_summary(SummaryInputs {
        snapshot: snapshot(6, "rev-1"),
        policy: ReferencePolicy::default(),
        budget: ReferenceBudget {
            max_bytes: 420,
            max_references: 6,
        },
        timestamp: fixed_time(),
    });
    assert!(squeezed.omitted.omitted_budget > 0);
    assert!(squeezed.references.len() < 6);
    let serialized = serde_json::to_string(&squeezed).unwrap();
    assert!(!serialized.contains("detail"));
}

#[test]
fn targeted_read_resolves_one_finding_within_budget() {
    let snapshot = snapshot(3, "rev-1");
    let resolved = resolve_reference(&snapshot, &request("f-2", "rev-1", 1024)).unwrap();

    assert_eq!(resolved.finding_id, "f-2");
    assert_eq!(resolved.checkpoint_id, CHECKPOINT);
    assert_eq!(resolved.episode_id, EPISODE);
    assert_eq!(resolved.text, snapshot.findings[1].text);
    assert!(!resolved.truncated);
    assert_eq!(resolved.payload_bytes, resolved.serialized_bytes());
    assert!(resolved.payload_bytes <= 1024);
}

#[test]
fn targeted_read_truncates_multibyte_text_on_char_boundaries() {
    let mut snapshot = snapshot(1, "rev-1");
    snapshot.findings[0].text = "🚀日本".repeat(60);

    let resolved = resolve_reference(&snapshot, &request("f-1", "rev-1", 360)).unwrap();

    assert!(resolved.truncated);
    assert!(resolved.payload_bytes <= 360);
    assert!(resolved.text.chars().count() < snapshot.findings[0].text.chars().count());
    assert!(snapshot.findings[0].text.starts_with(&resolved.text));
    assert!(std::str::from_utf8(resolved.text.as_bytes()).is_ok());
}

#[test]
fn targeted_read_refuses_an_impossible_budget() {
    let snapshot = snapshot(1, "rev-1");

    let error = resolve_reference(&snapshot, &request("f-1", "rev-1", 32)).unwrap_err();
    assert!(
        matches!(error, ReferenceReadError::BudgetImpossible { .. }),
        "expected BudgetImpossible, got {error:?}"
    );

    if let ReferenceReadError::BudgetImpossible {
        finding_id,
        required_bytes,
        max_bytes,
    } = error
    {
        assert_eq!(finding_id, "f-1");
        assert_eq!(max_bytes, 32);
        assert!(required_bytes > max_bytes);
    }
}

#[test]
fn targeted_read_rejects_a_cross_checkpoint_reference() {
    let snapshot = snapshot(1, "rev-1");
    let cross = ReferenceReadRequest {
        checkpoint_id: Uuid::from_u128(0x1469_0000_0000_0000_0000_0000_0000_00ff),
        ..request("f-1", "rev-1", 1024)
    };

    let error = resolve_reference(&snapshot, &cross).unwrap_err();
    assert!(
        matches!(error, ReferenceReadError::CrossCheckpoint { .. }),
        "expected CrossCheckpoint, got {error:?}"
    );

    if let ReferenceReadError::CrossCheckpoint {
        requested,
        owned,
        finding_id,
    } = error
    {
        assert_eq!(requested, cross.checkpoint_id);
        assert_eq!(owned, CHECKPOINT);
        assert_eq!(finding_id, "f-1");
    }
}

#[test]
fn targeted_read_reports_removed_unknown_and_malformed_records() {
    let mut snapshot = snapshot(3, "rev-1");
    snapshot.removed_findings = vec!["f-2".to_string()];
    snapshot.findings[2].text = "   ".to_string();

    assert!(matches!(
        resolve_reference(&snapshot, &request("f-2", "rev-1", 1024)),
        Err(ReferenceReadError::Removed { .. })
    ));
    assert!(matches!(
        resolve_reference(&snapshot, &request("f-9", "rev-1", 1024)),
        Err(ReferenceReadError::Unknown { .. })
    ));
    assert!(matches!(
        resolve_reference(&snapshot, &request("f-3", "rev-1", 1024)),
        Err(ReferenceReadError::Malformed { .. })
    ));
}

#[test]
fn targeted_read_reports_a_changed_revision_as_stale() {
    let snapshot = snapshot(2, "rev-2");

    let error = resolve_reference(&snapshot, &request("f-1", "rev-1", 1024)).unwrap_err();
    assert!(
        matches!(error, ReferenceReadError::Stale { .. }),
        "expected Stale, got {error:?}"
    );

    if let ReferenceReadError::Stale {
        finding_id,
        recorded_revision,
        current_revision,
    } = error
    {
        assert_eq!(finding_id, "f-1");
        assert_eq!(recorded_revision, "rev-1");
        assert_eq!(current_revision, "rev-2");
    }
}

#[test]
fn targeted_read_refuses_a_restricted_finding() {
    let snapshot = snapshot(2, "rev-1");
    let restricted = ReferenceReadRequest {
        policy: ReferencePolicy {
            restricted_findings: vec!["f-1".to_string()],
        },
        ..request("f-1", "rev-1", 1024)
    };

    let error = resolve_reference(&snapshot, &restricted).unwrap_err();
    assert_eq!(
        error,
        ReferenceReadError::Restricted {
            finding_id: "f-1".to_string()
        }
    );
}

#[test]
fn sensitive_sibling_stays_absent_from_both_views() {
    let mut snapshot = snapshot(3, "rev-1");
    snapshot.findings[1].text = "sensitive sibling secret".to_string();
    let policy = ReferencePolicy {
        restricted_findings: vec!["f-2".to_string()],
    };

    let summary = summary_of(snapshot.clone(), policy.clone());
    let summary_json = serde_json::to_string(&summary).unwrap();
    assert!(!summary_json.contains("f-2"));
    assert!(!summary_json.contains("secret"));

    let resolved = resolve_reference(
        &snapshot,
        &ReferenceReadRequest {
            policy,
            ..request("f-1", "rev-1", 4096)
        },
    )
    .unwrap();
    assert!(!resolved.text.contains("secret"));
    assert!(!serde_json::to_string(&resolved).unwrap().contains("secret"));
}

#[test]
fn repeated_reads_leave_the_snapshot_untouched() {
    let snapshot = snapshot(3, "rev-1");
    let before = snapshot.clone();

    let first = resolve_reference(&snapshot, &request("f-3", "rev-1", 2048)).unwrap();
    let second = resolve_reference(&snapshot, &request("f-3", "rev-1", 2048)).unwrap();

    assert_eq!(first, second);
    assert_eq!(snapshot, before);
}

fn baseline_bytes(snapshot: &ReferenceSnapshot) -> (usize, usize) {
    let steps: Vec<ExecutionStep> = (1..=8)
        .map(|index| {
            let mut step = ExecutionStep::new(
                index,
                "tool".to_string(),
                format!("action {index} {}", "context ".repeat(20)),
            );
            step.result = Some(ExecutionResult::Success {
                output: format!("output {index} {}", "result ".repeat(25)),
            });
            step
        })
        .collect();

    let collect = |kind: ReferenceKind| -> Vec<String> {
        snapshot
            .findings
            .iter()
            .filter(|finding| finding.kind == kind)
            .map(|finding| finding.text.clone())
            .collect()
    };
    let worked = collect(ReferenceKind::Worked);
    let failed = collect(ReferenceKind::Failed);
    let facts = collect(ReferenceKind::Fact);

    let compact = assemble_compact(
        CompactInputs {
            checkpoint_id: CHECKPOINT,
            episode_id: EPISODE,
            timestamp: fixed_time(),
            current_goal: "Reproduce one failing check".to_string(),
            status: "in_progress".to_string(),
            steps_done: steps.len(),
            steps_total: steps.len(),
            steps: steps.clone(),
            worked: worked.clone(),
            failed: failed.clone(),
            salient_facts: facts.clone(),
            decisions: vec!["decision: keep the compact default".to_string()],
            pending_actions: vec!["re-run the failing check".to_string()],
            pattern_ids: vec!["pattern-1".to_string()],
            heuristic_ids: vec!["heuristic-1".to_string()],
            artifact_ids: vec!["src/lib.rs".to_string()],
        },
        &HandoffBudget::default(),
    );

    let full = HandoffPack {
        checkpoint_id: CHECKPOINT,
        episode_id: EPISODE,
        timestamp: fixed_time(),
        current_goal: "Reproduce one failing check".to_string(),
        steps_completed: steps,
        what_worked: worked,
        what_failed: failed,
        salient_facts: facts,
        suggested_next_steps: vec!["re-run the failing check".to_string()],
        relevant_patterns: Vec::new(),
        relevant_heuristics: Vec::new(),
    };

    (
        compact.payload_bytes(),
        serde_json::to_string(&full)
            .map(|json| json.len())
            .unwrap_or(0),
    )
}

#[test]
fn measurement_saves_bytes_for_a_single_finding_investigation() {
    let snapshot = snapshot(6, "rev-1");
    let (compact_bytes, full_bytes) = baseline_bytes(&snapshot);
    assert!(
        compact_bytes > 1024,
        "compact pack {compact_bytes} too small"
    );

    let report = measure(&[MeasureCase {
        case_id: "single-failure".to_string(),
        snapshot,
        policy: ReferencePolicy::default(),
        budget: ReferenceBudget::default(),
        timestamp: fixed_time(),
        compact_bytes,
        full_bytes,
        needed_findings: vec!["f-1".to_string()],
        read_max_bytes: 2048,
    }]);

    let case = &report.cases[0];
    assert!(case.evidence_preserved, "unresolved: {:?}", case.unresolved);
    assert!(case.saves, "{case:?}");
    assert_eq!(case.calls, 2);
    assert_eq!(report.verdict, MeasurementVerdict::TargetedReadSaves);
}

#[test]
fn measurement_loses_when_most_details_are_needed() {
    let snapshot = snapshot(6, "rev-1");
    let (compact_bytes, full_bytes) = baseline_bytes(&snapshot);
    let needed: Vec<String> = snapshot
        .findings
        .iter()
        .map(|finding| finding.finding_id.clone())
        .collect();

    let report = measure(&[MeasureCase {
        case_id: "detail-heavy".to_string(),
        snapshot,
        policy: ReferencePolicy::default(),
        budget: ReferenceBudget::default(),
        timestamp: fixed_time(),
        compact_bytes,
        full_bytes,
        needed_findings: needed,
        read_max_bytes: 2048,
    }]);

    let case = &report.cases[0];
    assert_eq!(case.calls, 7);
    assert!(
        !case.unresolved.is_empty(),
        "a default summary budget cannot list every reference: {case:?}"
    );
    assert!(!case.evidence_preserved);
    assert_eq!(report.verdict, MeasurementVerdict::CurrentLookupSufficient);
}

#[test]
fn recommended_minimum_budget_resolves_a_nil_text_finding() {
    let mut snapshot = snapshot(1, "rev-1");
    snapshot.findings[0].text = "short".to_string();

    let resolved = resolve_reference(&snapshot, &request("f-1", "rev-1", MIN_READ_BYTES));
    assert!(resolved.is_ok(), "expected a resolution: {resolved:?}");

    if let Ok(resolved) = resolved {
        assert_eq!(resolved.text, "short");
        assert!(!resolved.truncated);
        assert!(resolved.payload_bytes <= MIN_READ_BYTES);
    }
}

#[test]
fn measurement_counts_an_unlisted_finding_as_lost_evidence() {
    let snapshot = snapshot(6, "rev-1");
    let (compact_bytes, full_bytes) = baseline_bytes(&snapshot);

    let report = measure(&[MeasureCase {
        case_id: "restricted-finding".to_string(),
        snapshot,
        policy: ReferencePolicy {
            restricted_findings: vec!["f-1".to_string()],
        },
        budget: ReferenceBudget::default(),
        timestamp: fixed_time(),
        compact_bytes,
        full_bytes,
        needed_findings: vec!["f-1".to_string()],
        read_max_bytes: 2048,
    }]);

    let case = &report.cases[0];
    assert!(!case.evidence_preserved);
    assert_eq!(case.unresolved, vec!["f-1"]);
    assert_eq!(report.verdict, MeasurementVerdict::CurrentLookupSufficient);
}
