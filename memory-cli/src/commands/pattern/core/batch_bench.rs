//! Chunked phases for `pattern batch benchmark` (issue #1437).
//!
//! The command advertised a batch size it never applied: every phase sent the
//! whole generated collection in one call, so the measurement could not answer
//! the question the flag asks. Each phase now runs in `batch_size` chunks and
//! reports the chunk sizes it actually observed.

use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use do_memory_core::types::OutcomeStats;
use do_memory_core::{Pattern, PatternEffectiveness, TaskContext, episode::PatternId};

use super::batch_plan::{BatchStep, mutate_step};
use do_memory_storage_turso::TursoStorage;

/// One phase's observed chunks and its summed measured duration.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct PhaseTiming {
    pub phase: &'static str,
    pub chunk_sizes: Vec<usize>,
    pub elapsed: Duration,
}

impl PhaseTiming {
    /// Operations per second derived from the summed chunk measurements.
    pub(super) fn throughput(&self, operations: usize) -> f64 {
        let seconds = self.elapsed.as_secs_f64();
        if operations == 0 || seconds <= 0.0 {
            0.0
        } else {
            operations as f64 / seconds
        }
    }
}

/// Consecutive chunk sizes for `count` operations at most `batch_size` wide.
pub(super) fn chunk_sizes(count: usize, batch_size: usize) -> Vec<usize> {
    if batch_size == 0 {
        return Vec::new();
    }

    let mut sizes = Vec::new();
    let mut remaining = count;
    while remaining > 0 {
        let size = remaining.min(batch_size);
        sizes.push(size);
        remaining -= size;
    }
    sizes
}

/// Run the four chunked phases and report their measurements.
pub(super) async fn execute(
    storage: &mut TursoStorage,
    count: usize,
    batch_size: usize,
    dry_run: bool,
) -> Result<()> {
    if batch_size == 0 {
        bail!("--batch-size must be at least 1");
    }

    println!("🚀 Starting batch pattern benchmark...");
    println!("   Patterns: {}", count);
    println!("   Batch size: {}\n", batch_size);

    if mutate_step(dry_run) == BatchStep::Preview {
        println!(
            "{}",
            super::batch_plan::benchmark_preview(count, batch_size)
        );
        return Ok(());
    }

    let patterns: Vec<Pattern> = (0..count)
        .map(|i| Pattern::DecisionPoint {
            id: PatternId::new_v4(),
            condition: format!("Benchmark condition {i}"),
            action: format!("Benchmark action {i}"),
            outcome_stats: OutcomeStats {
                success_count: 8,
                failure_count: 2,
                total_count: 10,
                avg_duration_secs: 0.0,
            },
            context: TaskContext::default(),
            effectiveness: PatternEffectiveness::default(),
        })
        .collect();
    let ids: Vec<PatternId> = patterns.iter().map(Pattern::id).collect();
    let sizes = chunk_sizes(count, batch_size);

    let store = store_phase(storage, &patterns, &sizes).await?;
    let get = get_phase(storage, &ids, &sizes).await?;
    let update = update_phase(storage, &patterns, &sizes).await?;
    let delete = delete_phase(storage, ids, &sizes).await?;

    for timing in [&store, &get, &update, &delete] {
        println!(
            "│ {:<8} chunks {:?} │ {:>10?} │ {:>14.2}/s │",
            timing.phase,
            timing.chunk_sizes,
            timing.elapsed,
            timing.throughput(count)
        );
    }
    println!("\n📊 Observed chunk sizes for every phase: {:?}", sizes);

    Ok(())
}

/// Store the generated patterns in chunks.
async fn store_phase(
    storage: &mut TursoStorage,
    patterns: &[Pattern],
    sizes: &[usize],
) -> Result<PhaseTiming> {
    let mut elapsed = Duration::ZERO;
    let mut offset = 0;
    for &size in sizes {
        let started = Instant::now();
        storage
            .store_patterns_batch(patterns[offset..offset + size].to_vec())
            .await?;
        elapsed += started.elapsed();
        offset += size;
    }
    Ok(PhaseTiming {
        phase: "store",
        chunk_sizes: sizes.to_vec(),
        elapsed,
    })
}

/// Read the stored patterns back in chunks.
async fn get_phase(
    storage: &mut TursoStorage,
    ids: &[PatternId],
    sizes: &[usize],
) -> Result<PhaseTiming> {
    let mut elapsed = Duration::ZERO;
    let mut offset = 0;
    for &size in sizes {
        let started = Instant::now();
        storage
            .get_patterns_batch(&ids[offset..offset + size])
            .await?;
        elapsed += started.elapsed();
        offset += size;
    }
    Ok(PhaseTiming {
        phase: "get",
        chunk_sizes: sizes.to_vec(),
        elapsed,
    })
}

/// Rewrite the stored patterns in chunks.
async fn update_phase(
    storage: &mut TursoStorage,
    patterns: &[Pattern],
    sizes: &[usize],
) -> Result<PhaseTiming> {
    let mut elapsed = Duration::ZERO;
    let mut offset = 0;
    for &size in sizes {
        let started = Instant::now();
        storage
            .update_patterns_batch(patterns[offset..offset + size].to_vec())
            .await?;
        elapsed += started.elapsed();
        offset += size;
    }
    Ok(PhaseTiming {
        phase: "update",
        chunk_sizes: sizes.to_vec(),
        elapsed,
    })
}

/// Delete every benchmark pattern in chunks, leaving no row behind.
async fn delete_phase(
    storage: &mut TursoStorage,
    ids: Vec<PatternId>,
    sizes: &[usize],
) -> Result<PhaseTiming> {
    let mut elapsed = Duration::ZERO;
    let mut offset = 0;
    for &size in sizes {
        let started = Instant::now();
        storage
            .delete_patterns_batch(ids[offset..offset + size].to_vec())
            .await?;
        elapsed += started.elapsed();
        offset += size;
    }
    Ok(PhaseTiming {
        phase: "delete",
        chunk_sizes: sizes.to_vec(),
        elapsed,
    })
}

#[cfg(test)]
#[path = "batch_bench_tests.rs"]
mod tests;
