//! Machine-readable output for `pattern batch get` (issue #1436).
//!
//! Progress lines go to stderr, so stdout stays exactly one JSON document, one
//! quoted CSV table or the existing human listing. Rows follow the requested id
//! order, and an id the store does not hold stays visible instead of being
//! flattened away.

use do_memory_core::{Pattern, episode::PatternId};
use serde::Serialize;

use crate::csv::write_record;

/// Column order of the CSV table; the header and every record share it.
const CSV_HEADER: [&str; 3] = ["pattern_id", "pattern_type", "success_rate"];

/// One requested id and what the store returned for it.
#[derive(Debug, Serialize)]
pub(super) struct BatchGetRow {
    /// Requested id, always present so the order is readable.
    pub pattern_id: String,
    /// Whether the store held the id.
    pub found: bool,
    /// Stable variant name; absent for a missing id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern_type: Option<&'static str>,
    /// Stored success rate; absent for a missing id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub success_rate: Option<f32>,
    /// The stored pattern itself, so `json` callers keep the full record.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<Pattern>,
}

/// Result of one batch get, in requested order.
#[derive(Debug, Serialize)]
pub(super) struct BatchGetReport {
    pub requested: usize,
    pub found: usize,
    pub missing: Vec<String>,
    pub rows: Vec<BatchGetRow>,
}

/// Correlate the requested ids with the store's response, which is positional.
pub(super) fn build_report(ids: &[PatternId], stored: Vec<Option<Pattern>>) -> BatchGetReport {
    let mut rows = Vec::with_capacity(ids.len());
    let mut missing = Vec::new();

    for (index, id) in ids.iter().enumerate() {
        let pattern = stored.get(index).cloned().flatten();
        if pattern.is_none() {
            missing.push(id.to_string());
        }
        rows.push(BatchGetRow {
            pattern_id: id.to_string(),
            found: pattern.is_some(),
            pattern_type: pattern.as_ref().map(pattern_type_name),
            success_rate: pattern.as_ref().map(Pattern::success_rate),
            pattern,
        });
    }

    BatchGetReport {
        requested: ids.len(),
        found: rows.iter().filter(|row| row.found).count(),
        missing,
        rows,
    }
}

/// Stable name of a pattern variant, unaffected by the fields it carries.
pub(super) fn pattern_type_name(pattern: &Pattern) -> &'static str {
    match pattern {
        Pattern::ToolSequence { .. } => "ToolSequence",
        Pattern::DecisionPoint { .. } => "DecisionPoint",
        Pattern::ErrorRecovery { .. } => "ErrorRecovery",
        Pattern::ContextPattern { .. } => "ContextPattern",
    }
}

/// The report as one JSON document.
pub(super) fn render_json(report: &BatchGetReport) -> anyhow::Result<String> {
    Ok(serde_json::to_string_pretty(report)?)
}

/// The report as a three-column RFC 4180 CSV table.
pub(super) fn render_csv(report: &BatchGetReport) -> String {
    let mut csv = String::new();
    write_record(&mut csv, &CSV_HEADER);
    for row in &report.rows {
        let pattern_type = row.pattern_type.unwrap_or_default();
        let success_rate = row
            .success_rate
            .map(|rate| format!("{rate:.2}"))
            .unwrap_or_default();
        write_record(&mut csv, &[&row.pattern_id, pattern_type, &success_rate]);
    }
    csv
}

/// The human listing: one line per requested id, in requested order.
pub(super) fn render_table(report: &BatchGetReport) -> String {
    let mut table = String::new();
    for (index, row) in report.rows.iter().enumerate() {
        match (row.pattern_type, row.success_rate) {
            (Some(pattern_type), Some(success_rate)) => table.push_str(&format!(
                "  {}. ID: {} | Type: {} | Success Rate: {:.2}\n",
                index + 1,
                row.pattern_id,
                pattern_type,
                success_rate
            )),
            _ => table.push_str(&format!(
                "  {}. ID: {} | not stored\n",
                index + 1,
                row.pattern_id
            )),
        }
    }
    table
}

#[cfg(test)]
#[path = "batch_get_report_tests.rs"]
mod tests;
