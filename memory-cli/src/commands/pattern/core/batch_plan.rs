//! Pure planning helpers for the batch pattern commands (issue #1416).
//!
//! Keeping the decision and the preview text free of storage and stdin makes the
//! ordering requirement testable: a dry run previews before any confirmation
//! prompt and never reaches a mutating call.

/// The step a batch subcommand takes for one invocation.
///
/// Splitting the decision out of the command bodies keeps the ordering that
/// issue #1416 requires testable: a preview always wins over a confirmation
/// prompt, and a dry run never reaches a mutating call.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum BatchStep {
    Preview,
    Confirm,
    Execute,
}

pub(super) fn delete_step(force: bool, dry_run: bool) -> BatchStep {
    if dry_run {
        BatchStep::Preview
    } else if force {
        BatchStep::Execute
    } else {
        BatchStep::Confirm
    }
}

pub(super) fn mutate_step(dry_run: bool) -> BatchStep {
    if dry_run {
        BatchStep::Preview
    } else {
        BatchStep::Execute
    }
}

/// Describe an update preview; `None` for `success_rate` means "no field change".
pub(super) fn update_preview(count: usize, success_rate: Option<f32>) -> String {
    let rate = success_rate
        .map(|rate| format!(" to success_rate {rate:.2}"))
        .unwrap_or_default();
    format!("🔍 Dry run - would update {count} patterns{rate}")
}

/// Describe a delete preview.
pub(super) fn delete_preview(count: usize) -> String {
    format!("🔍 Dry run - would delete {count} patterns")
}

/// Describe a benchmark preview.
pub(super) fn benchmark_preview(count: usize, batch_size: usize) -> String {
    format!(
        "🔍 Dry run - would benchmark {count} patterns in batches of {batch_size} \
         (store, get, update, delete); nothing written"
    )
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;
