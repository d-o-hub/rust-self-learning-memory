//! Logs command implementations.

use do_memory_core::Episode;
use tokio::fs;

use crate::config::Config;
use crate::csv::write_record;
use crate::output::OutputFormat;

use super::range::{RecordFilter, TimeRange};
use super::records::select;
use super::reports::{build_analysis, build_search, build_stats};
use super::types::*;

/// Column order of a CSV log export; the header and every record share it.
const CSV_HEADER: [&str; 4] = ["episode_id", "task_description", "steps", "outcome"];

/// Render an episode export in the requested format.
///
/// Split out of [`export_logs`] so the exact bytes of each format are
/// unit-testable without touching storage or the file system.
pub fn render_export(episodes: &[Episode], export_format: &ExportFormat) -> anyhow::Result<String> {
    Ok(match export_format {
        ExportFormat::Json => serde_json::to_string_pretty(episodes)?,
        ExportFormat::Csv => render_csv(episodes),
        ExportFormat::Txt => render_txt(episodes),
    })
}

/// One RFC 4180 encoded record per episode behind the shared header.
fn render_csv(episodes: &[Episode]) -> String {
    let mut csv = String::new();
    write_record(&mut csv, &CSV_HEADER);
    for ep in episodes {
        let episode_id = ep.episode_id.to_string();
        let steps = ep.steps.len().to_string();
        let outcome = format!("{:?}", ep.outcome);
        write_record(
            &mut csv,
            &[&episode_id, &ep.task_description, &steps, &outcome],
        );
    }
    csv
}

/// Plain-text export: one `field: value` block per episode.
fn render_txt(episodes: &[Episode]) -> String {
    let mut txt = String::new();
    for ep in episodes {
        txt.push_str(&format!("Episode: {}\n", ep.episode_id));
        txt.push_str(&format!("Task: {}\n", ep.task_description));
        txt.push_str(&format!("Steps: {}\n", ep.steps.len()));
        txt.push_str("---\n");
    }
    txt
}

// Command implementations

/// Analyze the records the requested window and filter select.
pub async fn analyze_logs(
    memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    since: String,
    filter: Option<String>,
) -> anyhow::Result<()> {
    let range = TimeRange::parse(&since)?;
    let filter = RecordFilter::parse(filter.as_deref())?;
    let selection = select(memory, &range, filter, chrono::Utc::now()).await?;

    format.print_output(&build_analysis(range.spec(), &selection))?;
    Ok(())
}

/// Search the stored steps the requested window selects.
pub async fn search_logs(
    memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    query: String,
    limit: usize,
    since: String,
) -> anyhow::Result<()> {
    let range = TimeRange::parse(&since)?;
    let selection = select(memory, &range, RecordFilter::All, chrono::Utc::now()).await?;

    format.print_output(&build_search(range.spec(), &query, &selection, limit))?;
    Ok(())
}

/// Describe the export a dry run would perform without touching the file system.
///
/// Returns the message printed for the preview so the wording is unit-testable
/// (issue #1415).
pub fn preview_export(
    path: &std::path::Path,
    export_format: &ExportFormat,
    records: usize,
    bytes: usize,
) -> String {
    let action = if path.exists() { "overwrite" } else { "create" };
    format!(
        "DRY RUN: would {} {} ({} records, {} bytes, {})",
        action,
        path.display(),
        records,
        bytes,
        export_format_name(export_format)
    )
}

/// Lower-case label of an export format, matching the CLI flag values.
fn export_format_name(export_format: &ExportFormat) -> &'static str {
    match export_format {
        ExportFormat::Json => "json",
        ExportFormat::Csv => "csv",
        ExportFormat::Txt => "txt",
    }
}

#[expect(clippy::too_many_arguments)]
pub async fn export_logs(
    memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    path: std::path::PathBuf,
    export_format: ExportFormat,
    since: String,
    filter: Option<String>,
    dry_run: bool,
) -> anyhow::Result<()> {
    let range = TimeRange::parse(&since)?;
    let filter = RecordFilter::parse(filter.as_deref())?;
    let selection = select(memory, &range, filter, chrono::Utc::now()).await?;
    let episodes = selection.episodes;

    let content = render_export(&episodes, &export_format)?;

    if dry_run {
        println!(
            "{}",
            preview_export(&path, &export_format, episodes.len(), content.len())
        );
        return Ok(());
    }

    let started = std::time::Instant::now();
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            fs::create_dir_all(parent).await?;
        }
    }

    fs::write(&path, &content).await?;

    let result = ExportResult {
        format: format!("{:?}", export_format),
        path: path.to_string_lossy().to_string(),
        records_exported: episodes.len(),
        file_size_bytes: content.len() as u64,
        duration_ms: started.elapsed().as_millis() as u64,
    };

    format.print_output(&result)?;
    Ok(())
}

/// Report statistics over the selected records.
pub async fn logs_stats(
    memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    since: String,
) -> anyhow::Result<()> {
    let range = TimeRange::parse(&since)?;
    let selection = select(memory, &range, RecordFilter::All, chrono::Utc::now()).await?;

    format.print_output(&build_stats(range.spec(), &selection))?;
    Ok(())
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
