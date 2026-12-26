//! Status report construction for `monitor status` (issue #1434).
//!
//! Every field is either measured by this process or explicitly absent; no
//! field is filled with a proxy for something the process cannot observe.

use do_memory_core::monitoring::MonitoringSummary;
use do_memory_core::retrieval::CacheMetrics;

use super::types::{MemoryStats, MonitorStatus, PerformanceMetrics, StorageStats};

/// Build the status report from metrics this process actually observed.
///
/// Callers pass the measured process age, so uptime is elapsed time rather than
/// the process id (issue #1434). Values this process cannot observe stay `None`
/// instead of being filled with a derived placeholder.
pub(super) fn build_status(
    stored: (usize, usize, usize),
    summary: &MonitoringSummary,
    cache: &CacheMetrics,
    uptime_seconds: u64,
    timestamp: String,
) -> MonitorStatus {
    let (total_episodes, completed_episodes, total_patterns) = stored;
    let executions = summary.total_executions;
    let measured_seconds = summary.total_duration.as_secs_f64();
    let cache_queries = cache.hits + cache.misses;

    MonitorStatus {
        timestamp,
        uptime_seconds,
        memory_usage: MemoryStats {
            episodes_cached: completed_episodes,
            patterns_cached: total_patterns,
            cache_hit_rate: (cache_queries > 0).then_some(cache.hit_rate() as f32),
            cache_size_bytes: None,
        },
        storage_stats: StorageStats {
            total_episodes,
            total_patterns,
            storage_size_bytes: None,
            last_sync_timestamp: None,
        },
        performance_metrics: PerformanceMetrics {
            average_query_latency_ms: (executions > 0)
                .then_some(summary.avg_duration.as_secs_f64() * 1000.0),
            queries_per_second: if executions == 0 || measured_seconds <= 0.0 {
                0.0
            } else {
                executions as f64 / measured_seconds
            },
            error_rate: (executions > 0).then_some((1.0 - summary.success_rate) as f32),
            execution_success_rate: (executions > 0).then_some(summary.success_rate as f32),
            active_connections: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::build_status;
    use crate::output::Output;
    use do_memory_core::monitoring::MonitoringSummary;
    use do_memory_core::retrieval::CacheMetrics;

    /// A monitoring summary with the given recorded executions.
    fn summary(executions: u64, successes: u64, total_seconds: u64) -> MonitoringSummary {
        let total = std::time::Duration::from_secs(total_seconds);
        MonitoringSummary {
            total_agents: 3,
            total_executions: executions,
            successful_executions: successes,
            success_rate: if executions == 0 {
                0.0
            } else {
                successes as f64 / executions as f64
            },
            total_duration: total,
            avg_duration: if executions == 0 {
                std::time::Duration::ZERO
            } else {
                total / u32::try_from(executions).expect("executions fit u32")
            },
            total_tasks: 1,
        }
    }

    /// A query cache that answered `hits` lookups and missed `misses`.
    fn cache(hits: u64, misses: u64) -> CacheMetrics {
        CacheMetrics {
            hits,
            misses,
            evictions: 0,
            invalidations: 0,
            size: 0,
            capacity: 100,
        }
    }

    #[test]
    fn uptime_is_the_measured_interval_not_the_process_id() {
        let first = build_status(
            (1, 1, 1),
            &summary(0, 0, 0),
            &cache(0, 0),
            3,
            "2026-12-22 10:00:00 UTC".to_string(),
        );
        let second = build_status(
            (1, 1, 1),
            &summary(0, 0, 0),
            &cache(0, 0),
            9,
            "2026-12-22 10:00:06 UTC".to_string(),
        );

        assert_eq!(first.uptime_seconds, 3);
        assert_eq!(second.uptime_seconds - first.uptime_seconds, 6);
    }

    #[test]
    fn no_sync_timestamp_is_reported_before_a_sync_runs() {
        let status = build_status(
            (1, 1, 1),
            &summary(0, 0, 0),
            &cache(0, 0),
            1,
            "2026-12-22 10:00:00 UTC".to_string(),
        );

        assert!(status.storage_stats.last_sync_timestamp.is_none());

        let mut buffer = Vec::new();
        status.write_json(&mut buffer).expect("json output");
        let parsed: serde_json::Value = serde_json::from_slice(&buffer).expect("json document");
        assert!(
            parsed["storage_stats"]["last_sync_timestamp"].is_null(),
            "absent sync must stay null in json: {parsed}"
        );
    }

    #[test]
    fn cache_hits_and_execution_success_are_distinct_measurements() {
        let status = build_status(
            (4, 2, 1),
            &summary(10, 10, 5),
            &cache(1, 1),
            1,
            "2026-12-22 10:00:00 UTC".to_string(),
        );

        let hit_rate = status.memory_usage.cache_hit_rate.expect("measured hits");
        let success_rate = status
            .performance_metrics
            .execution_success_rate
            .expect("recorded executions");
        assert!((hit_rate - 0.5).abs() < 1e-6, "{hit_rate}");
        assert!((success_rate - 1.0).abs() < 1e-6, "{success_rate}");
    }

    #[test]
    fn an_idle_process_reports_zero_throughput_and_no_latency() {
        let status = build_status(
            (1, 1, 1),
            &summary(0, 0, 0),
            &cache(0, 0),
            1,
            "2026-12-22 10:00:00 UTC".to_string(),
        );

        assert_eq!(status.performance_metrics.queries_per_second, 0.0);
        assert!(
            status
                .performance_metrics
                .average_query_latency_ms
                .is_none()
        );
        assert!(status.performance_metrics.error_rate.is_none());
        assert!(status.memory_usage.cache_hit_rate.is_none());
    }

    #[test]
    fn throughput_is_a_request_count_over_the_measured_interval() {
        let status = build_status(
            (1, 1, 1),
            &summary(8, 6, 4),
            &cache(3, 1),
            1,
            "2026-12-22 10:00:00 UTC".to_string(),
        );

        assert!((status.performance_metrics.queries_per_second - 2.0).abs() < 1e-9);
        assert!(
            (status.performance_metrics.error_rate.expect("recorded") - 0.25).abs() < 1e-6,
            "only recorded executions count"
        );
    }

    #[test]
    fn unobservable_metrics_are_labelled_unavailable() {
        let status = build_status(
            (1, 1, 1),
            &summary(0, 0, 0),
            &cache(0, 0),
            1,
            "2026-12-22 10:00:00 UTC".to_string(),
        );

        let mut buffer = Vec::new();
        status.write_human(&mut buffer).expect("human output");
        let text = String::from_utf8(buffer).expect("utf8");

        assert!(text.contains("Cache Size: unavailable"), "{text}");
        assert!(text.contains("Storage Size: unavailable"), "{text}");
        assert!(text.contains("Active Connections: unavailable"), "{text}");
        assert!(!text.contains("Last Sync"), "no sync ran: {text}");
    }
}
