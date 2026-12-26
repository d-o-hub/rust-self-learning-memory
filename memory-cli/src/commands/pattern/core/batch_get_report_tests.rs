//! Tests for the batch get output contract (issue #1436).

use super::{build_report, render_csv, render_json, render_table};
use do_memory_core::types::OutcomeStats;
use do_memory_core::{Pattern, PatternEffectiveness, TaskContext, episode::PatternId};

fn decision_point() -> Pattern {
    Pattern::DecisionPoint {
        id: PatternId::new_v4(),
        condition: "when, \"quoted\"".to_string(),
        action: "then".to_string(),
        outcome_stats: OutcomeStats {
            success_count: 3,
            failure_count: 1,
            total_count: 4,
            avg_duration_secs: 0.0,
        },
        context: TaskContext::default(),
        effectiveness: PatternEffectiveness::default(),
    }
}

fn ids() -> Vec<PatternId> {
    vec![PatternId::new_v4(), PatternId::new_v4()]
}

#[test]
fn json_output_is_one_document_in_requested_order() {
    let ids = ids();
    let report = build_report(&ids, vec![None, Some(decision_point())]);

    let json = render_json(&report).expect("json document");
    let parsed: serde_json::Value = serde_json::from_str(&json).expect("stdout parses as JSON");

    assert_eq!(parsed["requested"], 2);
    assert_eq!(parsed["found"], 1);
    assert_eq!(parsed["missing"][0], ids[0].to_string());
    assert_eq!(parsed["rows"][0]["pattern_id"], ids[0].to_string());
    assert_eq!(parsed["rows"][0]["found"], false);
    assert_eq!(parsed["rows"][1]["pattern_id"], ids[1].to_string());
    assert_eq!(parsed["rows"][1]["pattern_type"], "DecisionPoint");
    assert_eq!(parsed["rows"][1]["success_rate"], 0.75);
}

#[test]
fn csv_output_is_three_columns_behind_the_header() {
    let ids = ids();
    let report = build_report(&ids, vec![Some(decision_point()), None]);

    let csv = render_csv(&report);
    let lines: Vec<&str> = csv.lines().collect();

    assert_eq!(lines[0], "pattern_id,pattern_type,success_rate");
    assert_eq!(lines.len(), 3, "header plus one record per requested id");
    for line in &lines[1..] {
        assert_eq!(line.matches(',').count(), 2, "three columns: {line}");
    }
    assert!(lines[1].starts_with(&ids[0].to_string()), "{}", lines[1]);
    assert!(lines[1].contains("DecisionPoint"), "{}", lines[1]);
    assert!(lines[2].starts_with(&ids[1].to_string()), "{}", lines[2]);
    assert!(!lines[2].contains("not stored"), "{}", lines[2]);
}

#[test]
fn missing_ids_stay_visible_in_every_format() {
    let ids = ids();
    let report = build_report(&ids, vec![None, None]);

    assert_eq!(report.missing.len(), 2);
    assert_eq!(report.found, 0);

    let table = render_table(&report);
    assert_eq!(table.matches("not stored").count(), 2, "{table}");

    let csv = render_csv(&report);
    assert_eq!(csv.lines().count(), 3, "{csv}");
}

#[test]
fn a_short_store_response_is_reported_as_missing() {
    let ids = ids();
    let report = build_report(&ids, vec![Some(decision_point())]);

    assert_eq!(report.requested, 2);
    assert_eq!(report.found, 1);
    assert_eq!(report.missing, vec![ids[1].to_string()]);
    assert_eq!(report.rows.len(), 2);
}

#[test]
fn the_variant_name_carries_no_debug_rendering() {
    let pattern = decision_point();
    let report = build_report(&[pattern.id()], vec![Some(pattern)]);
    let csv = render_csv(&report);

    assert!(csv.contains("DecisionPoint"), "{csv}");
    assert!(!csv.contains('{'), "no debug rendering: {csv}");
    assert!(!csv.contains('"'), "no escaping needed: {csv}");
}
