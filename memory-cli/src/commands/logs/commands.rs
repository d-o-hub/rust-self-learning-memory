//! Logs command implementations.

use do_memory_core::Episode;
use tokio::fs;

use crate::config::Config;
use crate::csv::write_record;
use crate::output::OutputFormat;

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
pub async fn analyze_logs(
    memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    since: String,
    _filter: Option<String>,
) -> anyhow::Result<()> {
    // Get episodes within time range - use max limit for historical analysis
    let episodes = if let Some(turso) = memory.turso_storage() {
        turso
            .query_episodes_since(
                chrono::Utc::now() - chrono::Duration::days(365),
                Some(do_memory_core::MAX_QUERY_LIMIT),
            )
            .await?
    } else if let Some(cache) = memory.cache_storage() {
        cache
            .query_episodes_since(
                chrono::Utc::now() - chrono::Duration::days(365),
                Some(do_memory_core::MAX_QUERY_LIMIT),
            )
            .await?
    } else {
        // Return empty analysis when no storage is available
        let analysis = LogAnalysis {
            time_range: since,
            total_episodes: 0,
            total_steps: 0,
            average_steps_per_episode: 0.0,
            success_rate: 0.0,
            top_tools: Vec::new(),
            error_patterns: Vec::new(),
            performance_trends: Vec::new(),
        };
        format.print_output(&analysis)?;
        return Ok(());
    };

    let total_episodes = episodes.len();
    let total_steps: usize = episodes.iter().map(|e| e.steps.len()).sum();
    let successful_steps: usize = episodes
        .iter()
        .flat_map(|e| e.steps.iter())
        .filter(|s| s.is_success())
        .count();

    let analysis = LogAnalysis {
        time_range: since,
        total_episodes,
        total_steps,
        average_steps_per_episode: if total_episodes > 0 {
            total_steps as f64 / total_episodes as f64
        } else {
            0.0
        },
        success_rate: if total_steps > 0 {
            successful_steps as f32 / total_steps as f32
        } else {
            0.0
        },
        top_tools: Vec::new(),
        error_patterns: Vec::new(),
        performance_trends: Vec::new(),
    };

    format.print_output(&analysis)?;
    Ok(())
}

pub async fn search_logs(
    _memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    query: String,
    limit: usize,
    since: String,
) -> anyhow::Result<()> {
    let results = Vec::new();

    let search_result = LogSearchResult {
        query,
        total_matches: 0,
        results,
        time_range: since,
    };

    format.print_output(&search_result)?;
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
    _filter: Option<String>,
    dry_run: bool,
) -> anyhow::Result<()> {
    let episodes = if let Some(turso) = memory.turso_storage() {
        turso
            .query_episodes_since(
                chrono::Utc::now() - chrono::Duration::days(365),
                Some(do_memory_core::MAX_QUERY_LIMIT),
            )
            .await?
    } else {
        Vec::new()
    };

    let content = render_export(&episodes, &export_format)?;

    if dry_run {
        println!(
            "{}",
            preview_export(&path, &export_format, episodes.len(), content.len())
        );
        return Ok(());
    }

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
        duration_ms: 0,
    };

    format.print_output(&result)?;
    Ok(())
}

pub async fn logs_stats(
    memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    since: String,
) -> anyhow::Result<()> {
    let episodes = if let Some(turso) = memory.turso_storage() {
        turso
            .query_episodes_since(
                chrono::Utc::now() - chrono::Duration::days(365),
                Some(do_memory_core::MAX_QUERY_LIMIT),
            )
            .await?
    } else {
        Vec::new()
    };

    let total_episodes = episodes.len();
    let total_steps: usize = episodes.iter().map(|e| e.steps.len()).sum();
    let successful_steps: usize = episodes
        .iter()
        .flat_map(|e| e.steps.iter())
        .filter(|s| s.is_success())
        .count();

    let mut unique_tools = std::collections::HashSet::new();
    for ep in &episodes {
        for step in &ep.steps {
            unique_tools.insert(step.tool.clone());
        }
    }

    let stats = LogStats {
        time_range: since,
        total_episodes,
        total_steps,
        unique_tools: unique_tools.len(),
        success_rate: if total_steps > 0 {
            successful_steps as f32 / total_steps as f32
        } else {
            0.0
        },
        average_latency_ms: 0.0,
        error_count: total_steps.saturating_sub(successful_steps),
        episodes_by_hour: std::collections::HashMap::new(),
    };

    format.print_output(&stats)?;
    Ok(())
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
