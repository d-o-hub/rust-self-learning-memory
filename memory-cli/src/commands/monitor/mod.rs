//! Monitoring commands: status, metrics export and retrieval telemetry.
//!
//! `status` reports measured values only (issue #1434); the payload types and
//! their rendering live in [`types`], and the measurement rules in [`status`].

use clap::Subcommand;

use crate::config::Config;
use crate::output::OutputFormat;

mod status;
mod types;

use status::build_status;

pub use types::*;

#[derive(Subcommand)]
pub enum MonitorCommands {
    /// Show current monitoring status
    Status,
    /// Export system metrics
    Metrics,
    /// Export metrics in specific format
    Export {
        /// Export format (prometheus, json, influx)
        #[arg(short, long, default_value = "prometheus")]
        format: ExportFormat,
    },
    /// Show retrieval telemetry snapshot (issue #962)
    Retrieval {
        /// Snapshot format (json, prometheus)
        #[arg(short, long, default_value = "json")]
        format: RetrievalMetricsFormat,
    },
}

#[derive(Debug, Clone, clap::ValueEnum)]
pub enum ExportFormat {
    Prometheus,
    Json,
    Influx,
}

/// Output format for the retrieval telemetry view.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum RetrievalMetricsFormat {
    /// JSON snapshot (same shape as the MCP `get_metrics` retrieval view)
    Json,
    /// Prometheus text exposition
    Prometheus,
}

// Command implementations

pub async fn monitor_status(
    memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
) -> anyhow::Result<()> {
    let (total_episodes, completed_episodes, total_patterns) = memory.get_stats().await;
    let summary = memory.get_monitoring_summary().await;
    let cache = memory.get_cache_metrics();

    let status = build_status(
        (total_episodes, completed_episodes, total_patterns),
        &summary,
        &cache,
        crate::commands::health::process_start_instant()
            .elapsed()
            .as_secs(),
        chrono::Utc::now()
            .format("%Y-%m-%d %H:%M:%S UTC")
            .to_string(),
    );

    format.print_output(&status)?;
    Ok(())
}

pub async fn monitor_metrics(
    memory: &do_memory_core::SelfLearningMemory,
    config: &Config,
    format: OutputFormat,
) -> anyhow::Result<()> {
    // For now, just call status - in a real implementation, this would export raw metrics
    monitor_status(memory, config, format).await
}

pub async fn export_metrics(
    memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    export_format: ExportFormat,
) -> anyhow::Result<()> {
    // Get basic stats
    let (total_episodes, completed_episodes, total_patterns) = memory.get_stats().await;

    // Get monitoring summary for real performance metrics
    let monitoring_summary = memory.get_monitoring_summary().await;

    // Calculate real performance metrics
    let success_rate = monitoring_summary.success_rate;
    let error_rate = 1.0 - success_rate;
    let queries_per_second = if monitoring_summary.total_executions > 0 {
        let avg_duration_secs = monitoring_summary.avg_duration.as_secs_f64();
        if avg_duration_secs > 0.0 {
            1.0 / avg_duration_secs
        } else {
            0.0
        }
    } else {
        0.0
    };
    let average_query_latency_ms = monitoring_summary.avg_duration.as_millis() as f64;
    let active_connections = monitoring_summary.total_agents as usize;

    let timestamp = chrono::Utc::now()
        .format("%Y-%m-%d %H:%M:%S UTC")
        .to_string();

    let content = match export_format {
        ExportFormat::Prometheus => {
            format!(
                "# HELP memory_episodes_total Total number of episodes\n# TYPE memory_episodes_total gauge\nmemory_episodes_total {}\n\n# HELP memory_patterns_total Total number of patterns\n# TYPE memory_patterns_total gauge\nmemory_patterns_total {}\n\n# HELP memory_cache_hit_rate Cache hit rate\n# TYPE memory_cache_hit_rate gauge\nmemory_cache_hit_rate {:.3}\n\n# HELP memory_query_latency_ms Average query latency in milliseconds\n# TYPE memory_query_latency_ms gauge\nmemory_query_latency_ms {:.2}\n\n# HELP memory_queries_per_second Queries per second\n# TYPE memory_queries_per_second gauge\nmemory_queries_per_second {:.2}\n\n# HELP memory_error_rate Error rate\n# TYPE memory_error_rate gauge\nmemory_error_rate {:.3}\n\n# HELP memory_active_connections Active connections\n# TYPE memory_active_connections gauge\nmemory_active_connections {}\n",
                total_episodes,
                total_patterns,
                success_rate,
                average_query_latency_ms,
                queries_per_second,
                error_rate,
                active_connections
            )
        }
        ExportFormat::Json => serde_json::to_string_pretty(&serde_json::json!({
            "timestamp": timestamp,
            "metrics": {
                "episodes_total": total_episodes,
                "episodes_completed": completed_episodes,
                "patterns_total": total_patterns,
                "cache_hit_rate": success_rate,
                "average_query_latency_ms": average_query_latency_ms,
                "queries_per_second": queries_per_second,
                "error_rate": error_rate,
                "active_connections": active_connections,
                "total_agents": monitoring_summary.total_agents,
                "total_executions": monitoring_summary.total_executions,
                "successful_executions": monitoring_summary.successful_executions
            }
        }))?,
        ExportFormat::Influx => {
            format!(
                "memory_stats episodes_total={},episodes_completed={},patterns_total={},cache_hit_rate={:.3},query_latency_ms={:.2},queries_per_second={:.2},error_rate={:.3},active_connections={}i,total_agents={}i,total_executions={}i,successful_executions={}i",
                total_episodes,
                completed_episodes,
                total_patterns,
                success_rate,
                average_query_latency_ms,
                queries_per_second,
                error_rate,
                active_connections,
                monitoring_summary.total_agents,
                monitoring_summary.total_executions,
                monitoring_summary.successful_executions
            )
        }
    };

    let export = MetricsExport {
        format: format!("{:?}", export_format).to_lowercase(),
        content,
        timestamp,
    };

    format.print_output(&export)?;
    Ok(())
}

/// Print the process-global retrieval telemetry snapshot (issue #962).
///
/// Reads `do_memory_core::monitoring::metrics::global_retrieval_metrics()`
/// directly: the same registry the MCP `get_metrics` retrieval view and the
/// unified Prometheus exposition serve. No network or storage access.
pub async fn retrieval_metrics(
    format: OutputFormat,
    metrics_format: RetrievalMetricsFormat,
) -> anyhow::Result<()> {
    let registry = do_memory_core::monitoring::metrics::global_retrieval_metrics();
    let timestamp = chrono::Utc::now()
        .format("%Y-%m-%d %H:%M:%S UTC")
        .to_string();

    let export = match metrics_format {
        RetrievalMetricsFormat::Json => RetrievalMetricsExport {
            format: "json".to_string(),
            timestamp,
            snapshot: Some(registry.snapshot()),
            prometheus: None,
        },
        RetrievalMetricsFormat::Prometheus => RetrievalMetricsExport {
            format: "prometheus".to_string(),
            timestamp,
            snapshot: None,
            prometheus: Some(registry.export_prometheus()),
        },
    };

    format.print_output(&export)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::Output;

    #[test]
    fn human_output_renders_prometheus_content() {
        let export = RetrievalMetricsExport {
            format: "prometheus".to_string(),
            timestamp: "2026-09-05 00:00:00 UTC".to_string(),
            snapshot: None,
            prometheus: Some(
                "memory_retrieval_requests_total{operation=\"query\",tier=\"cache\",outcome=\"hit\"} 1\n"
                    .to_string(),
            ),
        };

        let mut buffer = Vec::new();
        export.write_human(&mut buffer).unwrap();

        let text = String::from_utf8(buffer).unwrap();
        assert!(text.contains("Retrieval Metrics (prometheus)"));
        assert!(text.contains("memory_retrieval_requests_total"));
    }

    #[test]
    fn json_output_embeds_snapshot_and_omits_empty_axis() {
        let export = RetrievalMetricsExport {
            format: "json".to_string(),
            timestamp: "2026-09-05 00:00:00 UTC".to_string(),
            snapshot: Some(serde_json::json!({"requests": [], "cache": {}})),
            prometheus: None,
        };

        let mut buffer = Vec::new();
        export.write_json(&mut buffer).unwrap();

        let parsed: serde_json::Value = serde_json::from_slice(&buffer).unwrap();
        assert_eq!(parsed["format"], "json");
        assert!(parsed["snapshot"].is_object());
        assert!(
            parsed.get("prometheus").is_none(),
            "absent axis must be skipped, not serialized as null"
        );
    }
}
