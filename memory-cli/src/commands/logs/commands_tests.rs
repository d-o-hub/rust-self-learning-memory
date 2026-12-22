//! Tests for the log export renderers.
//!
//! Declared from `commands.rs` as `#[cfg(test)] mod tests;` so the renderers
//! and their assertions stay together without growing the command file.
//!
//! The round-trip assertions use the small RFC 4180 reader below rather than an
//! encoder-aware comparison, so a broken quoting rule cannot hide by being read
//! back with the same rule (issue #1443).

use super::{preview_export, render_export};
use crate::commands::logs::ExportFormat;
use do_memory_core::{Episode, ExecutionStep, TaskOutcome};
use do_memory_test_utils::create_test_episode;

/// Splits CSV text into records of fields with the RFC 4180 state machine:
/// inside a quoted field `""` means one literal quote, and `,`/newlines are
/// ordinary data; outside it `,` ends a field and `\n` ends a record.
fn parse_records(text: &str) -> Vec<Vec<String>> {
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
            continue;
        }

        match ch {
            '"' => in_quotes = true,
            ',' => record.push(std::mem::take(&mut field)),
            '\r' => {}
            '\n' => {
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            other => field.push(other),
        }
    }

    if !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }
    records
}

/// An episode with `steps` execution steps, completed with `outcome`.
fn episode_with(description: &str, steps: usize, outcome: TaskOutcome) -> Episode {
    let mut episode = create_test_episode(description);
    for index in 0..steps {
        episode.add_step(ExecutionStep::new(
            index + 1,
            "test_tool".to_string(),
            format!("action {index}"),
        ));
    }
    episode.complete(outcome);
    episode
}

fn partial_success_outcome() -> TaskOutcome {
    TaskOutcome::PartialSuccess {
        verdict: "half, done".to_string(),
        completed: vec!["step one".to_string()],
        failed: vec!["step two".to_string(), "step\nthree".to_string()],
    }
}

#[test]
fn csv_round_trips_comma_quote_and_newline_as_one_record() {
    let description = "Repair the \"parser\", then\nrerun the suite";
    let episodes = vec![episode_with(description, 2, partial_success_outcome())];

    let csv = render_export(&episodes, &ExportFormat::Csv).unwrap();
    let records = parse_records(&csv);

    assert_eq!(
        records.len(),
        2,
        "expected header plus exactly one record, got {records:?}"
    );
    assert_eq!(
        records[0],
        ["episode_id", "task_description", "steps", "outcome"]
    );
    assert_eq!(records[1].len(), 4, "a comma must not add a column");
    assert_eq!(records[1][0], episodes[0].episode_id.to_string());
    assert_eq!(records[1][1], description);
    assert_eq!(
        records[1][3],
        format!("{:?}", episodes[0].outcome),
        "the outcome field must survive quoting verbatim"
    );
}

#[test]
fn csv_outcome_with_multi_field_variants_stays_a_single_column() {
    let outcomes = [
        TaskOutcome::Success {
            verdict: "shipped, verified".to_string(),
            artifacts: vec!["a.txt".to_string(), "b,c.txt".to_string()],
        },
        TaskOutcome::Failure {
            reason: "compile error".to_string(),
            error_details: Some("line 42: expected \",\"\nfound '}'".to_string()),
        },
        TaskOutcome::Abstained {
            reason: "no capacity".to_string(),
            stopped_at_step: 3,
            infeasibility_signals: vec!["quota".to_string(), "policy".to_string()],
        },
    ];
    let episodes: Vec<Episode> = outcomes
        .iter()
        .enumerate()
        .map(|(index, outcome)| episode_with(&format!("task {index}"), 0, outcome.clone()))
        .collect();

    let csv = render_export(&episodes, &ExportFormat::Csv).unwrap();
    let records = parse_records(&csv);

    assert_eq!(records.len(), 1 + outcomes.len());
    for (index, outcome) in outcomes.iter().enumerate() {
        assert_eq!(records[index + 1].len(), 4);
        assert_eq!(records[index + 1][3], format!("Some({outcome:?})"));
    }
}

#[test]
fn csv_round_trips_crlf_and_leading_spaces_in_a_field() {
    let description = "  windows task\r\nsecond line  ";
    let episodes = vec![episode_with(description, 1, partial_success_outcome())];

    let csv = render_export(&episodes, &ExportFormat::Csv).unwrap();
    let records = parse_records(&csv);

    assert_eq!(records.len(), 2);
    assert_eq!(records[1].len(), 4);
    assert_eq!(records[1][1], description);
}

#[test]
fn csv_empty_selection_emits_header_row_only() {
    let csv = render_export(&[], &ExportFormat::Csv).unwrap();

    assert_eq!(csv, "episode_id,task_description,steps,outcome\n");
    assert_eq!(
        parse_records(&csv),
        vec![vec![
            "episode_id".to_string(),
            "task_description".to_string(),
            "steps".to_string(),
            "outcome".to_string(),
        ]]
    );
}

#[test]
fn csv_steps_column_stays_numeric() {
    let episodes = vec![episode_with("count my steps", 3, partial_success_outcome())];

    let csv = render_export(&episodes, &ExportFormat::Csv).unwrap();
    let records = parse_records(&csv);

    assert_eq!(records[1][2], "3");
    assert_eq!(records[1][2].parse::<usize>().unwrap(), 3);
}

#[test]
fn csv_keeps_well_formed_rows_byte_identical() {
    let episode = episode_with(
        "plain task",
        0,
        TaskOutcome::Success {
            verdict: "ok".to_string(),
            artifacts: Vec::new(),
        },
    );
    let id = episode.episode_id;

    let csv = render_export(&[episode], &ExportFormat::Csv).unwrap();

    assert_eq!(
        csv,
        format!(
            "episode_id,task_description,steps,outcome\n{id},plain task,0,\"Some(Success {{ verdict: \"\"ok\"\", artifacts: [] }})\"\n"
        )
    );
}

#[test]
fn csv_without_special_characters_is_unquoted() {
    let episode = create_test_episode("plain task");

    let csv = render_export(&[episode], &ExportFormat::Csv).unwrap();
    let records = parse_records(&csv);

    assert_eq!(records[1][1], "plain task");
    assert!(
        csv.contains(",plain task,"),
        "a field with no delimiter, quote or newline must not be quoted: {csv}"
    );
}

#[test]
fn json_export_is_unchanged() {
    let episodes = vec![episode_with("json task", 1, partial_success_outcome())];

    let json = render_export(&episodes, &ExportFormat::Json).unwrap();

    assert_eq!(json, serde_json::to_string_pretty(&episodes).unwrap());
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed[0]["task_description"], "json task");
}

#[test]
fn txt_export_is_unchanged() {
    let episode = episode_with("txt task", 2, partial_success_outcome());
    let expected = format!(
        "Episode: {}\nTask: {}\nSteps: {}\n---\n",
        episode.episode_id,
        episode.task_description,
        episode.steps.len()
    );

    let txt = render_export(&[episode], &ExportFormat::Txt).unwrap();

    assert_eq!(txt, expected);
}

#[test]
fn preview_export_reports_a_create_without_writing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let nested = dir.path().join("nested");
    let path = nested.join("logs.json");

    let preview = preview_export(&path, &ExportFormat::Json, 3, 128);

    assert!(
        preview.contains("DRY RUN: would create"),
        "preview must announce a create: {preview}"
    );
    assert!(
        preview.contains(&path.display().to_string()),
        "preview must name the target path: {preview}"
    );
    assert!(
        preview.contains("3 records") && preview.contains("128 bytes"),
        "preview must describe the payload: {preview}"
    );
    assert!(!nested.exists(), "a preview must not create directories");
}

#[test]
fn preview_export_reports_an_overwrite_for_an_existing_target() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("logs.csv");
    std::fs::write(&path, b"original").expect("seed export target");

    let preview = preview_export(&path, &ExportFormat::Csv, 1, 9);

    assert!(
        preview.contains("DRY RUN: would overwrite"),
        "preview must announce an overwrite: {preview}"
    );
    assert_eq!(
        std::fs::read(&path).expect("read back"),
        b"original",
        "a preview must leave the target bytes unchanged"
    );
}

#[test]
fn preview_export_labels_each_format() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("logs.out");

    for (format, label) in [
        (ExportFormat::Json, "json"),
        (ExportFormat::Csv, "csv"),
        (ExportFormat::Txt, "txt"),
    ] {
        let preview = preview_export(&path, &format, 0, 0);
        assert!(
            preview.ends_with(&format!("{label})")),
            "preview for {label} must end with the format label: {preview}"
        );
    }
}
