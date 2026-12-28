//! Storage command implementations.

use std::sync::Arc;

use crate::config::Config;
use crate::errors::helpers;
use crate::output::OutputFormat;

use super::provenance::MetricValue;
use super::sync::{SyncOptions, run_sync};
use super::sync_result::SyncResult;
use super::types::*;
use do_memory_core::SyncDestination;

// Command implementations
pub async fn storage_stats(
    memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
) -> anyhow::Result<()> {
    let stats = collect_storage_stats(memory).await?;
    format.print_output(&stats)?;

    Ok(())
}

/// Gather the statistics reported by `storage stats`.
///
/// Episode counts use `SelfLearningMemory::get_stats()` unchanged. The
/// pattern count comes from `SelfLearningMemory::get_all_patterns()`, which
/// lazily merges the in-memory cache with persisted backends (redb/Turso);
/// `get_stats()` only counts `patterns_fallback`, so a fresh process would
/// report 0 even when earlier processes persisted patterns (dogfood defect).
pub(super) async fn collect_storage_stats(
    memory: &do_memory_core::SelfLearningMemory,
) -> anyhow::Result<StorageStats> {
    let (total_episodes, completed_episodes, _) = memory.get_stats().await;
    let total_patterns = memory.get_all_patterns().await?.len();

    // Heuristic size estimates. These are NOT measured through any backend
    // interface; they are explicitly labeled `Estimated` in output (PTA-A2).
    let episode_size_estimate = 2048u64; // ~2KB per episode
    let pattern_size_estimate = 1024u64; // ~1KB per pattern
    let storage_size_bytes = (total_episodes as u64) * episode_size_estimate
        + (total_patterns as u64) * pattern_size_estimate;

    // Cache hit rate and last sync time are not exposed through the
    // `StorageBackend` trait. Report them as unavailable rather than
    // fabricating a zero hit rate or current timestamp.
    Ok(StorageStats {
        episodes: StorageStatsData {
            total_count: total_episodes,
            completed_count: MetricValue::measured(completed_episodes),
            average_size_bytes: MetricValue::estimated(episode_size_estimate),
        },
        patterns: StorageStatsData {
            total_count: total_patterns,
            // Patterns have no completed concept; do not report 0 as measured.
            completed_count: MetricValue::unavailable(),
            average_size_bytes: MetricValue::estimated(pattern_size_estimate),
        },
        storage_size_bytes: MetricValue::estimated(storage_size_bytes),
        cache_hit_rate: MetricValue::unavailable(),
        last_sync: MetricValue::unavailable(),
    })
}

/// Reconcile the durable backend into the cache (`storage sync`, ADR-076).
///
/// Issue #1330 fixed three defects here:
///
/// * two slots that alias **one** backend handle are detected before any query,
///   and reported as a single-backend result that performs zero writes instead
///   of "syncing" two episodes into themselves;
/// * episodes are paged in **modification order** (see `super::sync`), so an
///   edit to an old episode still arrives and a >`MAX_QUERY_LIMIT` change set —
///   including a timestamp tie at a page boundary — is not truncated;
/// * `--force` is a complete scan (it can fill an empty cache with old
///   episodes) and the run resumes from the source's durable watermark after
///   downtime or a failed page;
/// * confirmed Turso deletions replay in the same ordered stream (issue #1444),
///   while dry-run previews them without writes or checkpoint advances.
///
/// All progress and diagnostics go to stderr; stdout carries exactly one
/// result so `--format json` stays parseable. A required write failure prints a
/// result with `status: "incomplete"` and then returns an error (non-zero exit).
pub async fn sync_storage(
    memory: &do_memory_core::SelfLearningMemory,
    config: &Config,
    format: OutputFormat,
    force: bool,
    dry_run: bool,
) -> anyhow::Result<()> {
    let (source, destination) = match (memory.turso_storage(), memory.cache_storage()) {
        (Some(durable), Some(cache)) => (Arc::clone(durable), Arc::clone(cache)),
        _ => {
            // ADR-076: sync is Turso↔redb reconciliation only — not pattern extraction.
            return Err(anyhow::anyhow!(helpers::format_error_message(
                "Both Turso (durable) and redb (cache) must be configured. \
                 Local-only redb has no dual backend to reconcile.",
                "storage sync is Turso↔redb reconciliation — not pattern extraction",
                &[
                    "Patterns are created on episode complete (with ≥1 step for tool sequences), then listed via `pattern list`",
                    "To use sync: configure both a Turso URL and a redb path (dual backends)",
                    "Confirm path/config with `do-memory-cli config show`",
                    "Check backends: `do-memory-cli storage health`",
                ]
            )));
        }
    };

    // Issue #1330: the default redb-only configuration aliases one handle into
    // both slots (`create_redb_only_memory`). Reconciling a backend with itself
    // is meaningless, so report it instead of writing every row twice.
    if Arc::ptr_eq(&source, &destination) {
        let result = SyncResult::single_backend(force);
        format.print_output(&result)?;
        return Ok(());
    }

    // Interactive confirmation for a full scan (unchanged behaviour).
    if force && !dry_run && format == OutputFormat::Human {
        use colored::*;
        use dialoguer::Confirm;

        println!(
            "{}",
            "WARNING: Force synchronization reads every episode from durable storage."
                .yellow()
                .bold()
        );
        println!("This may take a while and could overwrite cached data.");
        println!();

        let confirmed = Confirm::new()
            .with_prompt("Continue with full synchronization?")
            .default(false)
            .interact()?;

        if !confirmed {
            println!("{}", "Operation cancelled.".yellow());
            return Ok(());
        }
    }

    // Issue #1331: the checkpoint belongs to this cache, so a replacement redb
    // file starts from its own baseline instead of inheriting the progress of
    // the file it replaced. The resolved redb path is the stable identity we
    // have; without one the pre-#1331 single key stays in use.
    let destination_scope = match config.database.redb_path.as_deref() {
        Some(path) if !path.trim().is_empty() => {
            SyncDestination::new(path).unwrap_or_else(|_| SyncDestination::legacy())
        }
        _ => SyncDestination::legacy(),
    };
    let options = SyncOptions::new(force, dry_run).with_destination(destination_scope);
    let result = execute_sync(&source, &destination, options, &report_progress).await;
    format.print_output(&result)?;
    result.into_command_result()
}

/// Compute one sync result without printing it.
///
/// [`sync_storage`] prints exactly this value, so the alias guard, the paging
/// engine, and the exit status all stay on one path.
pub(super) async fn execute_sync(
    source: &Arc<dyn do_memory_core::StorageBackend>,
    destination: &Arc<dyn do_memory_core::StorageBackend>,
    options: SyncOptions,
    progress: &dyn Fn(&str),
) -> SyncResult {
    let full = options.full;
    if Arc::ptr_eq(source, destination) {
        return SyncResult::single_backend(full);
    }
    run_sync(source, destination, options, progress)
        .await
        .into_result(full)
}

/// Report engine progress on stderr, so `--format json` keeps stdout to one
/// parseable result.
fn report_progress(message: &str) {
    eprintln!("{message}");
}

pub async fn vacuum_storage(
    _memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    dry_run: bool,
) -> anyhow::Result<()> {
    // Vacuum is not supported through the generic `StorageBackend` trait, so
    // there is nothing to execute. Report honestly (PTA-A2) rather than
    // fabricating an "Optimized" success with zero items cleaned.
    if dry_run {
        println!(
            "DRY RUN: storage vacuum is not supported through the generic StorageBackend trait"
        );
        println!(
            "- Would clean expired cache entries / optimize structures via backend-specific tools only"
        );

        let result = VacuumResult {
            items_cleaned: 0, // Would calculate in real run
            storage_optimized: false,
            errors: 0,
            dry_run: true,
        };
        format.print_output(&result)?;
        return Ok(());
    }

    println!("Storage vacuum is not supported through the generic StorageBackend trait.");
    println!("For full vacuum capabilities, backend-specific tools should be used directly.");
    println!("Nothing was cleaned or modified.");

    let result = VacuumResult {
        items_cleaned: 0,
        storage_optimized: false,
        errors: 0,
        dry_run: false,
    };

    format.print_output(&result)?;

    Ok(())
}

pub async fn storage_health(
    memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
) -> anyhow::Result<()> {
    let mut turso_health = ComponentHealth {
        status: HealthStatus::Unhealthy,
        latency_ms: None,
        error: Some("Not configured".to_string()),
    };

    let mut redb_health = ComponentHealth {
        status: HealthStatus::Unhealthy,
        latency_ms: None,
        error: Some("Not configured".to_string()),
    };

    // Check Turso health by attempting a simple query
    if let Some(turso) = memory.turso_storage() {
        let start = std::time::Instant::now();
        // Try to query a non-existent episode to test connectivity
        match turso.get_episode(uuid::Uuid::new_v4()).await {
            Ok(_) => {
                let latency = start.elapsed().as_millis() as u64;
                turso_health = ComponentHealth {
                    status: if latency < 100 {
                        HealthStatus::Healthy
                    } else {
                        HealthStatus::Degraded
                    },
                    latency_ms: Some(latency),
                    error: None,
                };
            }
            Err(e) => {
                turso_health = ComponentHealth {
                    status: HealthStatus::Unhealthy,
                    latency_ms: None,
                    error: Some(format!("Connection error: {}", e)),
                };
            }
        }
    }

    // Check redb health by attempting a simple query
    if let Some(cache) = memory.cache_storage() {
        let start = std::time::Instant::now();
        // Try to query a non-existent episode to test connectivity
        match cache.get_episode(uuid::Uuid::new_v4()).await {
            Ok(_) => {
                let latency = start.elapsed().as_millis() as u64;
                redb_health = ComponentHealth {
                    status: if latency < 10 {
                        HealthStatus::Healthy
                    } else {
                        HealthStatus::Degraded
                    },
                    latency_ms: Some(latency),
                    error: None,
                };
            }
            Err(e) => {
                redb_health = ComponentHealth {
                    status: HealthStatus::Unhealthy,
                    latency_ms: None,
                    error: Some(format!("Connection error: {}", e)),
                };
            }
        }
    }

    // Determine overall health
    let overall_status = match (&turso_health.status, &redb_health.status) {
        (HealthStatus::Healthy, HealthStatus::Healthy) => HealthStatus::Healthy,
        (HealthStatus::Healthy, HealthStatus::Degraded)
        | (HealthStatus::Degraded, HealthStatus::Healthy) => HealthStatus::Degraded,
        (HealthStatus::Degraded, HealthStatus::Degraded) => HealthStatus::Degraded,
        _ => HealthStatus::Unhealthy,
    };

    let health = StorageHealth {
        turso: turso_health,
        redb: redb_health,
        overall: overall_status,
    };

    format.print_output(&health)?;

    Ok(())
}

pub async fn connection_status(
    _memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
) -> anyhow::Result<()> {
    // Pool telemetry is not exposed through the `StorageBackend` trait, so all
    // connection metrics are reported as `Unavailable` regardless of
    // configuration rather than fabricating active/pool/last-activity values
    // (PTA-A2).

    let status = ConnectionStatus {
        turso: ConnectionInfo {
            active_connections: MetricValue::unavailable(),
            pool_size: MetricValue::unavailable(),
            queue_depth: MetricValue::unavailable(),
            last_activity: MetricValue::unavailable(),
        },
        redb: ConnectionInfo {
            active_connections: MetricValue::unavailable(),
            pool_size: MetricValue::unavailable(),
            queue_depth: MetricValue::unavailable(),
            last_activity: MetricValue::unavailable(),
        },
    };

    format.print_output(&status)?;

    Ok(())
}
