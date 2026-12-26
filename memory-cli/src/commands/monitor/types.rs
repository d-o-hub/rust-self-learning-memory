//! Monitor command payloads and their rendered output (issue #1434).
//!
//! Split out of `monitor.rs` to keep each source file within the 500 LOC limit
//! (AGENTS.md); re-exported from `monitor` so existing paths keep working.

use serde::Serialize;

use crate::output::Output;

#[derive(Debug, Serialize)]
pub struct MonitorStatus {
    pub timestamp: String,
    /// Measured age of this process, never a substitute such as the process id.
    pub uptime_seconds: u64,
    pub memory_usage: MemoryStats,
    pub storage_stats: StorageStats,
    pub performance_metrics: PerformanceMetrics,
}

#[derive(Debug, Serialize)]
pub struct MemoryStats {
    pub episodes_cached: usize,
    pub patterns_cached: usize,
    /// Measured query-cache hit rate; absent until the cache has been queried.
    pub cache_hit_rate: Option<f32>,
    /// Stored bytes are not observable from this process, so never estimated.
    pub cache_size_bytes: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct StorageStats {
    pub total_episodes: usize,
    pub total_patterns: usize,
    /// Stored bytes are not observable from this process, so never estimated.
    pub storage_size_bytes: Option<u64>,
    /// Only present once this process has run a sync.
    pub last_sync_timestamp: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct PerformanceMetrics {
    /// Mean duration of the executions actually recorded; absent until one runs.
    pub average_query_latency_ms: Option<f64>,
    /// Recorded executions per second of recorded execution time; zero when idle.
    pub queries_per_second: f64,
    /// Share of recorded executions that failed; absent until one runs.
    pub error_rate: Option<f32>,
    /// Share of recorded executions that succeeded, distinct from the cache hit rate.
    pub execution_success_rate: Option<f32>,
    /// This process cannot observe client connections, so never estimated.
    pub active_connections: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct MetricsExport {
    pub format: String,
    pub content: String,
    pub timestamp: String,
}

/// Label used wherever this process cannot observe a reported metric.
const UNAVAILABLE: &str = "unavailable";

/// Render a measured share as a percentage, or say it is unavailable.
fn percentage(share: Option<f32>) -> String {
    share.map_or_else(
        || UNAVAILABLE.to_string(),
        |share| format!("{:.1}%", share * 100.0),
    )
}

/// Render a measured byte count in MB, or say it is unavailable.
fn megabytes(bytes: Option<u64>) -> String {
    bytes.map_or_else(
        || UNAVAILABLE.to_string(),
        |bytes| format!("{:.2} MB", bytes as f64 / 1_000_000.0),
    )
}

impl Output for MonitorStatus {
    fn write_human<W: std::io::Write>(&self, mut writer: W) -> anyhow::Result<()> {
        use colored::*;

        writeln!(writer, "{}", "Monitoring Status".bold())?;
        writeln!(writer, "{}", "─".repeat(40))?;
        writeln!(writer, "Timestamp: {}", self.timestamp)?;
        writeln!(writer, "Uptime: {}s", self.uptime_seconds)?;

        writeln!(writer, "\nMemory Stats:")?;
        writeln!(
            writer,
            "  Episodes Cached: {}",
            self.memory_usage.episodes_cached
        )?;
        writeln!(
            writer,
            "  Patterns Cached: {}",
            self.memory_usage.patterns_cached
        )?;
        writeln!(
            writer,
            "  Cache Hit Rate: {}",
            percentage(self.memory_usage.cache_hit_rate)
        )?;
        writeln!(
            writer,
            "  Cache Size: {}",
            megabytes(self.memory_usage.cache_size_bytes)
        )?;

        writeln!(writer, "\nStorage Stats:")?;
        writeln!(
            writer,
            "  Total Episodes: {}",
            self.storage_stats.total_episodes
        )?;
        writeln!(
            writer,
            "  Total Patterns: {}",
            self.storage_stats.total_patterns
        )?;
        writeln!(
            writer,
            "  Storage Size: {}",
            megabytes(self.storage_stats.storage_size_bytes)
        )?;
        if let Some(sync_time) = &self.storage_stats.last_sync_timestamp {
            writeln!(writer, "  Last Sync: {}", sync_time)?;
        }

        writeln!(writer, "\nPerformance Metrics:")?;
        writeln!(
            writer,
            "  Avg Query Latency: {}",
            self.performance_metrics
                .average_query_latency_ms
                .map_or_else(|| UNAVAILABLE.to_string(), |ms| format!("{ms:.2}ms"))
        )?;
        writeln!(
            writer,
            "  Queries/Second: {:.2}",
            self.performance_metrics.queries_per_second
        )?;
        writeln!(
            writer,
            "  Execution Success Rate: {}",
            percentage(self.performance_metrics.execution_success_rate)
        )?;
        writeln!(
            writer,
            "  Error Rate: {}",
            percentage(self.performance_metrics.error_rate)
        )?;
        writeln!(
            writer,
            "  Active Connections: {}",
            self.performance_metrics
                .active_connections
                .map_or_else(|| UNAVAILABLE.to_string(), |count| count.to_string())
        )?;

        Ok(())
    }
}

impl Output for MetricsExport {
    fn write_human<W: std::io::Write>(&self, mut writer: W) -> anyhow::Result<()> {
        use colored::*;

        writeln!(
            writer,
            "{}",
            format!("Metrics Export ({})", self.format).bold()
        )?;
        writeln!(writer, "{}", "─".repeat(40))?;
        writeln!(writer, "Timestamp: {}", self.timestamp)?;
        writeln!(writer, "Content:")?;
        writeln!(writer, "{}", self.content)?;

        Ok(())
    }
}

/// Retrieval telemetry export (issue #962).
#[derive(Debug, Serialize)]
pub struct RetrievalMetricsExport {
    pub format: String,
    pub timestamp: String,
    /// JSON snapshot; present when `format` is `json`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<serde_json::Value>,
    /// Prometheus text exposition; present when `format` is `prometheus`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prometheus: Option<String>,
}

impl Output for RetrievalMetricsExport {
    fn write_human<W: std::io::Write>(&self, mut writer: W) -> anyhow::Result<()> {
        use colored::*;

        writeln!(
            writer,
            "{}",
            format!("Retrieval Metrics ({})", self.format).bold()
        )?;
        writeln!(writer, "{}", "─".repeat(40))?;
        writeln!(writer, "Timestamp: {}", self.timestamp)?;
        if let Some(snapshot) = &self.snapshot {
            writeln!(writer, "{}", serde_json::to_string_pretty(snapshot)?)?;
        }
        if let Some(prometheus) = &self.prometheus {
            writeln!(writer, "{}", prometheus)?;
        }

        Ok(())
    }
}

// Command implementations
