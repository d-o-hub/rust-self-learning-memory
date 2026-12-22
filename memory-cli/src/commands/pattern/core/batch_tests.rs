//! Tests for the batch pattern dry-run contract (issue #1416).

use super::{
    BatchStep, benchmark_preview, delete_preview, delete_step, mutate_step, update_preview,
};

#[test]
fn dry_run_previews_before_any_confirmation_prompt() {
    // `force` is irrelevant: a dry run must never wait on stdin.
    for force in [false, true] {
        assert_eq!(
            delete_step(force, true),
            BatchStep::Preview,
            "force={force} must still preview"
        );
    }
}

#[test]
fn real_delete_only_skips_the_prompt_when_forced() {
    assert_eq!(delete_step(false, false), BatchStep::Confirm);
    assert_eq!(delete_step(true, false), BatchStep::Execute);
}

#[test]
fn update_and_benchmark_preview_only_under_dry_run() {
    assert_eq!(mutate_step(true), BatchStep::Preview);
    assert_eq!(mutate_step(false), BatchStep::Execute);
}

#[test]
fn update_preview_names_the_row_count_and_rate() {
    let with_rate = update_preview(3, Some(0.5));
    assert!(with_rate.contains("would update 3 patterns"), "{with_rate}");
    assert!(with_rate.contains("success_rate 0.50"), "{with_rate}");

    let without_rate = update_preview(2, None);
    assert!(
        without_rate.contains("would update 2 patterns"),
        "{without_rate}"
    );
    assert!(!without_rate.contains("success_rate"), "{without_rate}");
}

#[test]
fn delete_and_benchmark_previews_name_their_targets() {
    assert_eq!(delete_preview(4), "🔍 Dry run - would delete 4 patterns");
    let benchmark = benchmark_preview(100, 50);
    assert!(benchmark.contains("100 patterns"), "{benchmark}");
    assert!(benchmark.contains("batches of 50"), "{benchmark}");
    assert!(benchmark.contains("nothing written"), "{benchmark}");
}
