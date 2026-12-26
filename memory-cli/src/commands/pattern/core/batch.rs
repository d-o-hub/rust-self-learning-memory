//! Batch pattern operations CLI commands

use anyhow::{Result, bail};
use clap::Subcommand;

use super::batch_bench;
use super::batch_get_report::{build_report, render_csv, render_json, render_table};
use super::batch_ids::{apply_rate, parse_ids, validate_rate};
use super::batch_plan::{BatchStep, delete_preview, delete_step, mutate_step, update_preview};
use do_memory_core::{
    Pattern, PatternEffectiveness, TaskContext, episode::PatternId, types::OutcomeStats,
};

#[cfg(feature = "turso")]
use do_memory_storage_turso::TursoStorage;

use serde::Serialize;

/// Batch pattern operations
#[derive(Subcommand)]
pub enum PatternBatchCommands {
    /// Store multiple patterns in a single transaction
    Store {
        /// Number of patterns to generate for batch (for testing)
        #[arg(long, default_value = "10")]
        count: usize,

        /// Show patterns without storing (dry run)
        #[arg(long)]
        dry_run: bool,
    },

    /// Retrieve multiple patterns by IDs
    Get {
        /// Pattern IDs (comma-separated)
        #[arg(value_name = "IDS")]
        ids: String,

        /// Output format
        #[arg(short, long, default_value = "table")]
        format: OutputFormat,
    },

    /// Update multiple patterns in a single transaction
    Update {
        /// Pattern IDs (comma-separated)
        #[arg(value_name = "IDS")]
        ids: String,

        /// New success rate to set
        #[arg(long)]
        success_rate: Option<f32>,
    },

    /// Delete multiple patterns in a single transaction
    Delete {
        /// Pattern IDs (comma-separated)
        #[arg(value_name = "IDS")]
        ids: String,

        /// Confirm deletion without prompting
        #[arg(long)]
        force: bool,

        /// Show what would be deleted without executing
        #[arg(long)]
        dry_run: bool,
    },

    /// Performance benchmark for batch operations
    Benchmark {
        /// Number of patterns for benchmark
        #[arg(long, default_value = "100")]
        count: usize,

        /// Batch size for chunked operations
        #[arg(long, default_value = "50")]
        batch_size: usize,
    },
}

#[derive(Debug, Clone, clap::ValueEnum)]
pub enum OutputFormat {
    Table,
    Json,
    Csv,
}

/// Result of batch pattern operation
#[derive(Debug, Serialize)]
pub struct BatchOperationResult {
    pub operation: String,
    pub total_requested: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub duration_ms: u64,
    pub throughput_per_sec: f64,
    pub errors: Vec<String>,
}

/// Execute batch pattern command.
///
/// `global_dry_run` is the global `--dry-run` flag: it is combined with each
/// subcommand's own preview flag and applied before any mutation or prompt
/// (issue #1416).
pub async fn execute_pattern_batch_command(
    cmd: PatternBatchCommands,
    storage: &mut TursoStorage,
    global_dry_run: bool,
) -> Result<()> {
    match cmd {
        PatternBatchCommands::Store { count, dry_run } => {
            execute_batch_store(storage, count, dry_run || global_dry_run).await
        }
        PatternBatchCommands::Get { ids, format } => execute_batch_get(storage, ids, format).await,
        PatternBatchCommands::Update { ids, success_rate } => {
            execute_batch_update(storage, ids, success_rate, global_dry_run).await
        }
        PatternBatchCommands::Delete {
            ids,
            force,
            dry_run,
        } => execute_batch_delete(storage, ids, force, dry_run || global_dry_run).await,
        PatternBatchCommands::Benchmark { count, batch_size } => {
            execute_benchmark(storage, count, batch_size, global_dry_run).await
        }
    }
}

/// Execute batch store operation
async fn execute_batch_store(
    storage: &mut TursoStorage,
    count: usize,
    dry_run: bool,
) -> Result<()> {
    println!("📦 Generating {} test patterns...", count);

    let patterns: Vec<Pattern> = (0..count)
        .map(|i| Pattern::DecisionPoint {
            id: PatternId::new_v4(),
            condition: format!("Test condition {}", i),
            action: format!("Test action {}", i),
            outcome_stats: OutcomeStats {
                success_count: (i % 10) + 1,
                failure_count: i % 3,
                total_count: (i % 10) + 1 + (i % 3),
                avg_duration_secs: 0.0,
            },
            context: TaskContext::default(),
            effectiveness: PatternEffectiveness::default(),
        })
        .collect();

    if dry_run {
        println!("\n🔍 Dry run - would store {} patterns:", count);
        for (i, pattern) in patterns.iter().take(5).enumerate() {
            println!("  {}. Pattern ID: {}", i + 1, pattern.id());
        }
        if patterns.len() > 5 {
            println!("  ... and {} more", patterns.len() - 5);
        }
        return Ok(());
    }

    let start = std::time::Instant::now();
    let result = storage.store_patterns_batch(patterns).await;
    let duration = start.elapsed();

    match result {
        Ok(()) => {
            let throughput = count as f64 / duration.as_secs_f64();
            println!(
                "✅ Successfully stored {} patterns in {:?} ({:.2} patterns/sec)",
                count, duration, throughput
            );
            Ok(())
        }
        Err(e) => {
            println!("❌ Failed to store patterns: {}", e);
            Err(e.into())
        }
    }
}

/// Execute batch get operation
async fn execute_batch_get(
    storage: &mut TursoStorage,
    ids_str: String,
    format: OutputFormat,
) -> Result<()> {
    let ids = parse_ids(&ids_str)?;

    eprintln!("📦 Retrieving {} patterns...", ids.len());

    let started = std::time::Instant::now();
    let stored = storage.get_patterns_batch(&ids).await?;
    let duration = started.elapsed();
    let report = build_report(&ids, stored);

    match format {
        OutputFormat::Json => {
            println!("{}", render_json(&report)?);
        }
        OutputFormat::Csv => {
            print!("{}", render_csv(&report));
        }
        OutputFormat::Table => {
            print!("{}", render_table(&report));
            eprintln!(
                "\nRetrieved {} of {} patterns in {:?}",
                report.found, report.requested, duration
            );
            if !report.missing.is_empty() {
                eprintln!("Not stored: {}", report.missing.join(", "));
            }
        }
    }

    Ok(())
}

/// Execute batch update operation
async fn execute_batch_update(
    storage: &mut TursoStorage,
    ids_str: String,
    success_rate: Option<f32>,
    dry_run: bool,
) -> Result<()> {
    let ids = parse_ids(&ids_str)?;
    if let Some(rate) = success_rate {
        validate_rate(rate)?;
    }

    eprintln!("📦 Updating {} patterns...", ids.len());

    let stored = storage.get_patterns_batch(&ids).await?;
    if let Some(missing) = absent_ids(&ids, &stored) {
        bail!("These pattern ids are not stored: {missing}; nothing was updated");
    }

    let mut updated_patterns: Vec<Pattern> = Vec::with_capacity(ids.len());
    let mut unsupported: Vec<String> = Vec::new();
    for mut pattern in stored.into_iter().flatten() {
        match success_rate {
            Some(rate) => {
                if apply_rate(&mut pattern, rate) {
                    updated_patterns.push(pattern);
                } else {
                    unsupported.push(pattern.id().to_string());
                }
            }
            None => updated_patterns.push(pattern),
        }
    }

    if let Some(rate) = success_rate {
        if !unsupported.is_empty() {
            bail!(
                "--success-rate {rate} applies only to DecisionPoint patterns; \
                 these ids were not updated: {}",
                unsupported.join(", ")
            );
        }
    }

    if mutate_step(dry_run) == BatchStep::Preview {
        println!("{}", update_preview(updated_patterns.len(), success_rate));
        for pattern in updated_patterns.iter().take(5) {
            println!("  Pattern ID: {}", pattern.id());
        }
        if updated_patterns.len() > 5 {
            println!("  ... and {} more", updated_patterns.len() - 5);
        }
        return Ok(());
    }

    let count = updated_patterns.len();
    let started = std::time::Instant::now();
    storage.update_patterns_batch(updated_patterns).await?;
    let duration = started.elapsed();

    println!(
        "✅ Successfully updated {} patterns in {:?}",
        count, duration
    );
    Ok(())
}

/// Execute batch delete operation
async fn execute_batch_delete(
    storage: &mut TursoStorage,
    ids_str: String,
    force: bool,
    dry_run: bool,
) -> Result<()> {
    let ids = parse_ids(&ids_str)?;

    match delete_step(force, dry_run) {
        BatchStep::Preview => {
            println!("{}", delete_preview(ids.len()));
            for id in ids.iter().take(5) {
                println!("  Pattern ID: {}", id);
            }
            if ids.len() > 5 {
                println!("  ... and {} more", ids.len() - 5);
            }
            return Ok(());
        }
        BatchStep::Confirm => {
            println!(
                "⚠️  About to delete {} patterns. Continue? [y/N]",
                ids.len()
            );
            let mut input = String::new();
            std::io::stdin().read_line(&mut input)?;
            if !input.trim().eq_ignore_ascii_case("y") {
                println!("❌ Cancelled");
                return Ok(());
            }
        }
        BatchStep::Execute => {}
    }

    eprintln!("📦 Deleting {} patterns...", ids.len());

    let requested = ids.len();
    let started = std::time::Instant::now();
    let deleted = storage.delete_patterns_batch(ids).await?;
    let duration = started.elapsed();

    println!(
        "✅ Successfully deleted {} patterns in {:?}",
        deleted, duration
    );

    if deleted < requested {
        bail!(
            "Deleted {deleted} of {requested} patterns; {} requested ids were not stored",
            requested - deleted
        );
    }
    Ok(())
}

/// Execute performance benchmark
async fn execute_benchmark(
    storage: &mut TursoStorage,
    count: usize,
    batch_size: usize,
    dry_run: bool,
) -> Result<()> {
    batch_bench::execute(storage, count, batch_size, dry_run).await
}

/// The requested ids the store did not return, joined for the error message.
fn absent_ids(ids: &[PatternId], stored: &[Option<Pattern>]) -> Option<String> {
    let absent: Vec<String> = ids
        .iter()
        .enumerate()
        .filter(|(index, _)| stored.get(*index).is_none_or(Option::is_none))
        .map(|(_, id)| id.to_string())
        .collect();

    if absent.is_empty() {
        None
    } else {
        Some(absent.join(", "))
    }
}
