//! Filter management command implementation

use super::list::{DEFAULT_LIST_LIMIT, clamp_list_limit, prepare_list_results};
use super::types::{
    EpisodeSortOrder, EpisodeStatus, FilterCommands, SavedFilter, TaskOutcome as CliTaskOutcome,
};
use crate::config::Config;
use crate::output::OutputFormat;
use do_memory_core::SelfLearningMemory;
use std::fs;
use std::path::{Path, PathBuf};

/// Directory holding saved episode filters.
///
/// Resolved through the same helper as the rest of the CLI, so `MEMORY_DATA_DIR`
/// (and the per-platform default) applies here too; the directory itself stays
/// outside the configured database.
fn get_filter_path() -> PathBuf {
    crate::config::types::detect_data_directory().join("filters")
}

fn load_filters(filter_dir: &PathBuf) -> Vec<SavedFilter> {
    if !filter_dir.exists() {
        return Vec::new();
    }

    let entries = match fs::read_dir(filter_dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };

    let mut filters = Vec::new();
    for entry in entries.filter_map(|e| e.ok()) {
        if entry.path().extension().is_some_and(|ext| ext == "json") {
            if let Ok(content) = fs::read_to_string(entry.path()) {
                if let Ok(filter) = serde_json::from_str::<SavedFilter>(&content) {
                    filters.push(filter);
                }
            }
        }
    }
    filters
}

fn filter_file_path(filter_dir: &Path, name: &str) -> PathBuf {
    filter_dir.join(format!("{}.json", name))
}

fn save_filter(filter_dir: &Path, filter: &SavedFilter) -> anyhow::Result<()> {
    if !filter_dir.exists() {
        fs::create_dir_all(filter_dir)?;
    }

    let path = filter_file_path(filter_dir, &filter.name);
    let content = serde_json::to_string_pretty(filter)?;
    fs::write(path, content)?;
    Ok(())
}

fn delete_filter_file(filter_dir: &Path, name: &str) -> anyhow::Result<()> {
    let path = filter_file_path(filter_dir, name);
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// Preview a filter save without touching the filesystem.
///
/// Returns the path the real write would target so callers (and tests) can
/// assert that nothing was created.
fn preview_filter_save(filter_dir: &Path, filter: &SavedFilter) -> PathBuf {
    let path = filter_file_path(filter_dir, &filter.name);
    let action = if path.exists() { "overwrite" } else { "create" };
    println!(
        "DRY RUN: would {} filter '{}' at {}",
        action,
        filter.name,
        path.display()
    );
    path
}

/// Preview a filter deletion without touching the filesystem.
fn preview_filter_delete(filter_dir: &Path, name: &str) -> PathBuf {
    let path = filter_file_path(filter_dir, name);
    if path.exists() {
        println!(
            "DRY RUN: would delete filter '{}' at {}",
            name,
            path.display()
        );
    } else {
        println!(
            "DRY RUN: filter '{}' is not present at {}; nothing to delete",
            name,
            path.display()
        );
    }
    path
}

pub async fn handle_filter_command(
    command: FilterCommands,
    memory: &SelfLearningMemory,
    config: &Config,
    format: OutputFormat,
    dry_run: bool,
) -> anyhow::Result<()> {
    let filter_dir = get_filter_path();

    match command {
        FilterCommands::Save {
            name,
            task_type,
            status,
            since,
            until,
            domain,
            tags,
            outcome,
            limit,
        } => {
            let filter = SavedFilter {
                name,
                task_type,
                status: status.map(|s| format!("{:?}", s)),
                since,
                until,
                domain,
                tags,
                outcome: outcome.map(|o| format!("{:?}", o)),
                limit,
                created_at: chrono::Utc::now().to_rfc3339(),
            };

            if dry_run {
                preview_filter_save(&filter_dir, &filter);
                return Ok(());
            }

            save_filter(&filter_dir, &filter)?;
            println!("Filter '{}' saved successfully", filter.name);
            Ok(())
        }
        FilterCommands::List => {
            let filters = load_filters(&filter_dir);
            let total_count = filters.len();
            println!("Saved Filters:");
            println!("{}", "─".repeat(60));
            for filter in &filters {
                println!("  {}", filter.name);
                if let Some(task_type) = &filter.task_type {
                    println!("    Task Type: {}", task_type);
                }
                if let Some(status) = &filter.status {
                    println!("    Status: {}", status);
                }
                if let Some(limit) = filter.limit {
                    println!("    Default Limit: {}", limit);
                }
            }
            println!("{}", "─".repeat(60));
            println!("Total: {} filters", total_count);
            Ok(())
        }
        FilterCommands::Delete { filter_name } => {
            if dry_run {
                preview_filter_delete(&filter_dir, &filter_name);
                return Ok(());
            }

            delete_filter_file(&filter_dir, &filter_name)?;
            println!("Filter '{}' deleted", filter_name);
            Ok(())
        }
        FilterCommands::Show { filter_name } => {
            let filters = load_filters(&filter_dir);
            let filter = filters
                .iter()
                .find(|f| f.name == filter_name)
                .ok_or_else(|| anyhow::anyhow!("Filter '{}' not found", filter_name))?;

            println!("Filter: {}", filter.name);
            println!("{}", "─".repeat(60));
            if let Some(task_type) = &filter.task_type {
                println!("  Task Type: {}", task_type);
            }
            if let Some(status) = &filter.status {
                println!("  Status: {}", status);
            }
            if let Some(since) = &filter.since {
                println!("  Since: {}", since);
            }
            if let Some(until) = &filter.until {
                println!("  Until: {}", until);
            }
            if let Some(domain) = &filter.domain {
                println!("  Domain: {}", domain);
            }
            if let Some(tags) = &filter.tags {
                println!("  Tags: {}", tags);
            }
            if let Some(outcome) = &filter.outcome {
                println!("  Outcome: {}", outcome);
            }
            if let Some(limit) = filter.limit {
                println!("  Default Limit: {}", limit);
            }
            println!("  Created: {}", filter.created_at);
            Ok(())
        }
        FilterCommands::Apply {
            filter_name,
            limit,
            offset,
        } => {
            let filters = load_filters(&filter_dir);
            let filter = filters
                .iter()
                .find(|f| f.name == filter_name)
                .ok_or_else(|| anyhow::anyhow!("Filter '{}' not found", filter_name))?;

            apply_saved_filter(filter, limit, offset, memory, config, format).await
        }
    }
}

/// Run a saved filter and print the same payload `episode list` prints.
///
/// The saved values are decoded through their enums, so a name that does not
/// decode is an error instead of an unfiltered success, and an explicit
/// `--limit` overrides the saved one (issue #1426).
async fn apply_saved_filter(
    filter: &SavedFilter,
    limit: Option<usize>,
    offset: Option<usize>,
    memory: &SelfLearningMemory,
    config: &Config,
    format: OutputFormat,
) -> anyhow::Result<()> {
    let list = saved_filter_results(filter, limit, offset, memory, config).await?;
    format.print_output(&list)?;
    Ok(())
}

/// Execute a saved filter through the shared list pipeline.
async fn saved_filter_results(
    filter: &SavedFilter,
    limit: Option<usize>,
    offset: Option<usize>,
    memory: &SelfLearningMemory,
    config: &Config,
) -> anyhow::Result<super::types::EpisodeListFiltered> {
    let status = filter.status.as_deref().map(parse_status).transpose()?;
    let outcome = filter.outcome.as_deref().map(parse_outcome).transpose()?;
    let limit = clamp_list_limit(limit.or(filter.limit).unwrap_or(DEFAULT_LIST_LIMIT));

    prepare_list_results(
        filter.task_type.clone(),
        status,
        None,
        filter.since.clone(),
        filter.until.clone(),
        EpisodeSortOrder::Newest,
        filter.domain.clone(),
        filter.tags.clone(),
        outcome,
        offset.unwrap_or(0),
        limit,
        memory,
        config,
    )
    .await
}

/// Decode a stored `--status` name into the choice it was saved from.
///
/// The value is stored as the enum's own name (`InProgress`), which clap does
/// not accept, so it is decoded here rather than lowercased into `inprogress`.
fn parse_status(stored: &str) -> anyhow::Result<EpisodeStatus> {
    match normalize_enum_name(stored).as_str() {
        "inprogress" => Ok(EpisodeStatus::InProgress),
        "completed" => Ok(EpisodeStatus::Completed),
        _ => Err(anyhow::anyhow!(
            "Saved filter has unknown status '{stored}'; expected InProgress or Completed"
        )),
    }
}

/// Decode a stored `--outcome` name into the choice it was saved from.
fn parse_outcome(stored: &str) -> anyhow::Result<CliTaskOutcome> {
    match normalize_enum_name(stored).as_str() {
        "success" => Ok(CliTaskOutcome::Success),
        "partialsuccess" => Ok(CliTaskOutcome::PartialSuccess),
        "failure" => Ok(CliTaskOutcome::Failure),
        _ => Err(anyhow::anyhow!(
            "Saved filter has unknown outcome '{stored}'; expected Success, PartialSuccess or Failure"
        )),
    }
}

/// Lowercase a stored enum name, dropping the separators clap accepts.
fn normalize_enum_name(stored: &str) -> String {
    stored
        .chars()
        .filter(|c| *c != '-' && *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
#[path = "filter_tests.rs"]
mod tests;
