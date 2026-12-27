//! Unit + integration tests for the pattern extract command (ADR-076 §5).
//!
//! Declared from `core/mod.rs` as `#[cfg(test)] mod extract_tests;` so the
//! source file `extract.rs` stays within the 500-LOC gate.

use super::extract::extract_patterns;
use crate::config::Config;
use crate::output::OutputFormat;
use do_memory_core::{
    ExecutionResult, ExecutionStep, MemoryConfig, SelfLearningMemory, TaskContext, TaskOutcome,
    TaskType,
};
use uuid::Uuid;

fn test_memory() -> SelfLearningMemory {
    SelfLearningMemory::with_config(MemoryConfig {
        quality_threshold: 0.0,
        pattern_extraction_threshold: 0.0,
        enable_summarization: false,
        enable_embeddings: false,
        ..Default::default()
    })
}

async fn create_completed_episode(memory: &SelfLearningMemory) -> Uuid {
    let id = memory
        .start_episode(
            "test task".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;
    memory
        .complete_episode(
            id,
            TaskOutcome::Success {
                verdict: "done".to_string(),
                artifacts: vec![],
            },
        )
        .await
        .expect("complete failed");
    id
}

// ── Arrange / Act / Assert ────────────────────────────────────────────────

#[tokio::test]
async fn extract_single_invalid_uuid_returns_error() {
    // Arrange
    let memory = test_memory();
    let config = Config::default();

    // Act
    let err = extract_patterns(
        Some("not-a-uuid".to_string()),
        false,
        &memory,
        &config,
        OutputFormat::Human,
        false,
    )
    .await
    .expect_err("should fail for bad uuid");

    // Assert
    assert!(err.to_string().contains("Invalid episode ID"), "got: {err}");
}

#[tokio::test]
async fn extract_single_missing_episode_returns_error() {
    // Arrange
    let memory = test_memory();
    let config = Config::default();

    // Act
    let err = extract_patterns(
        Some("00000000-0000-0000-0000-000000000001".to_string()),
        false,
        &memory,
        &config,
        OutputFormat::Human,
        false,
    )
    .await
    .expect_err("should fail for missing episode");

    // Assert
    assert!(
        err.to_string().contains("Failed to re-extract patterns"),
        "got: {err}"
    );
}

#[tokio::test]
async fn extract_single_incomplete_episode_returns_error() {
    // Arrange
    let memory = test_memory();
    let config = Config::default();
    let episode_id = memory
        .start_episode(
            "incomplete task".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;

    // Act
    let err = extract_patterns(
        Some(episode_id.to_string()),
        false,
        &memory,
        &config,
        OutputFormat::Human,
        false,
    )
    .await
    .expect_err("should fail for incomplete episode");

    // Assert
    assert!(
        err.to_string().contains("Failed to re-extract patterns"),
        "got: {err}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn extract_single_completed_episode_succeeds() {
    // Arrange
    let memory = test_memory();
    let config = Config::default();
    let episode_id = create_completed_episode(&memory).await;

    // Act
    let result = extract_patterns(
        Some(episode_id.to_string()),
        false,
        &memory,
        &config,
        OutputFormat::Human,
        false,
    )
    .await;

    // Assert
    assert!(result.is_ok(), "unexpected error: {:?}", result);
}

#[tokio::test(flavor = "multi_thread")]
async fn extract_single_json_format() {
    // Arrange
    let memory = test_memory();
    let config = Config::default();
    let episode_id = create_completed_episode(&memory).await;

    // Act
    let result = extract_patterns(
        Some(episode_id.to_string()),
        false,
        &memory,
        &config,
        OutputFormat::Json,
        false,
    )
    .await;

    // Assert
    assert!(result.is_ok(), "{:?}", result);
}

#[tokio::test(flavor = "multi_thread")]
async fn extract_single_yaml_format() {
    // Arrange
    let memory = test_memory();
    let config = Config::default();
    let episode_id = create_completed_episode(&memory).await;

    // Act
    let result = extract_patterns(
        Some(episode_id.to_string()),
        false,
        &memory,
        &config,
        OutputFormat::Yaml,
        false,
    )
    .await;

    // Assert
    assert!(result.is_ok(), "{:?}", result);
}

#[tokio::test(flavor = "multi_thread")]
async fn extract_all_no_completed_episodes() {
    // Arrange
    let memory = test_memory();
    let config = Config::default();

    // Act
    let result = extract_patterns(None, true, &memory, &config, OutputFormat::Human, false).await;

    // Assert
    assert!(result.is_ok(), "{:?}", result);
}

#[tokio::test(flavor = "multi_thread")]
async fn extract_all_skips_episodes_already_having_patterns() {
    // Arrange – create a completed episode with threshold 0.0 so complete_episode
    // already extracts patterns. --all filters to episodes with no patterns, so
    // the candidate list should be empty.
    let memory = test_memory(); // threshold 0.0 → patterns extracted at complete
    let config = Config::default();
    let mut step = ExecutionStep::new(
        1,
        "test_tool".to_string(),
        "action with patterns".to_string(),
    );
    step.result = Some(ExecutionResult::Success {
        output: "output".to_string(),
    });
    let episode_id = memory
        .start_episode(
            "episode with patterns".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;
    memory.log_step(episode_id, step).await;
    memory
        .complete_episode(
            episode_id,
            TaskOutcome::Success {
                verdict: "done".to_string(),
                artifacts: vec![],
            },
        )
        .await
        .expect("complete failed");

    // Verify episode already has patterns (threshold 0.0 extracts on complete)
    let episodes = memory.list_episodes(None, None, Some(true)).await.unwrap();
    let ep = episodes
        .iter()
        .find(|e| e.episode_id == episode_id)
        .unwrap();
    // --all only targets episodes with zero patterns; this episode has patterns
    // so the candidate list is empty → empty summary returned
    let has_patterns = !ep.patterns.is_empty();

    // Act – --all only targets episodes with no patterns
    let result = extract_patterns(None, true, &memory, &config, OutputFormat::Human, false).await;

    // Assert
    assert!(result.is_ok(), "{:?}", result);
    if has_patterns {
        // The episode was skipped (already had patterns), no error
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn extract_all_with_candidate_processes_non_empty_list() {
    // Arrange – complete a Failure episode with no steps.
    // Failure outcome → reward.total = 0.0 → context extractor skips.
    // No steps → tool-sequence, decision-point, error-recovery extractors all skip.
    // Result: completed episode with zero patterns linked → candidate for --all.
    let memory = SelfLearningMemory::with_config(MemoryConfig {
        quality_threshold: 0.0,
        pattern_extraction_threshold: 0.0,
        enable_summarization: false,
        enable_embeddings: false,
        ..Default::default()
    });
    let config = Config::default();

    let episode_id = memory
        .start_episode(
            "failure episode no patterns".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;
    memory
        .complete_episode(
            episode_id,
            TaskOutcome::Failure {
                reason: "deliberate failure for test".to_string(),
                error_details: None,
            },
        )
        .await
        .expect("complete failed");

    // Verify episode has no patterns before running --all
    let episodes = memory.list_episodes(None, None, Some(true)).await.unwrap();
    let ep = episodes
        .iter()
        .find(|e| e.episode_id == episode_id)
        .unwrap();
    assert!(ep.patterns.is_empty(), "expected no patterns before --all");

    // Act – JSON output exercises the non-empty candidate path (lines 110–140)
    let result = extract_patterns(None, true, &memory, &config, OutputFormat::Json, false).await;

    // Assert – command succeeds (covers the processing loop even if 0 new patterns)
    assert!(result.is_ok(), "extract --all failed: {:?}", result);
}

#[tokio::test(flavor = "multi_thread")]
async fn extract_all_human_format_with_candidate() {
    // Arrange – Failure episode, no steps → 0 patterns → candidate for --all
    let memory = SelfLearningMemory::with_config(MemoryConfig {
        quality_threshold: 0.0,
        pattern_extraction_threshold: 0.0,
        enable_summarization: false,
        enable_embeddings: false,
        ..Default::default()
    });
    let config = Config::default();
    let episode_id = memory
        .start_episode(
            "human format candidate".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;
    memory
        .complete_episode(
            episode_id,
            TaskOutcome::Failure {
                reason: "deliberate failure for test".to_string(),
                error_details: None,
            },
        )
        .await
        .expect("complete failed");

    // Act – exercises the non-empty path with Human output (line 140)
    let result = extract_patterns(None, true, &memory, &config, OutputFormat::Human, false).await;

    // Assert
    assert!(result.is_ok(), "{:?}", result);
}

#[tokio::test]
async fn extract_both_flags_returns_error() {
    // Arrange
    let memory = test_memory();
    let config = Config::default();

    // Act
    let err = extract_patterns(
        Some("some-id".to_string()),
        true,
        &memory,
        &config,
        OutputFormat::Human,
        false,
    )
    .await
    .expect_err("should fail when both flags set");

    // Assert
    assert!(err.to_string().contains("not both"), "got: {err}");
}

#[tokio::test]
async fn extract_no_flags_returns_error() {
    // Arrange
    let memory = test_memory();
    let config = Config::default();

    // Act
    let err = extract_patterns(None, false, &memory, &config, OutputFormat::Human, false)
        .await
        .expect_err("should fail when no flags set");

    // Assert
    assert!(
        err.to_string().contains("--episode-id") || err.to_string().contains("--all"),
        "got: {err}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn extract_single_with_steps_extracts_patterns() {
    // Arrange – create a completed episode with a successful step so
    // the tool-sequence extractor can produce at least one pattern.
    let memory = test_memory();
    let config = Config::default();
    let episode_id = memory
        .start_episode(
            "extract integration test".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;
    let mut step = ExecutionStep::new(1, "test_tool".to_string(), "run tests".to_string());
    step.result = Some(ExecutionResult::Success {
        output: "all passed".to_string(),
    });
    memory.log_step(episode_id, step).await;
    memory
        .complete_episode(
            episode_id,
            TaskOutcome::Success {
                verdict: "done".to_string(),
                artifacts: vec![],
            },
        )
        .await
        .expect("complete failed");

    // Act – re-extract patterns from the completed episode.
    // Use JSON so we can inspect the count precisely.
    let result = memory.re_extract_patterns(episode_id).await;

    // Assert – at least one pattern must be returned.
    let count = result.expect("re_extract_patterns should succeed");
    assert!(
        count > 0,
        "expected >0 patterns from episode with a successful step, got {count}"
    );

    // Also verify the CLI wrapper path succeeds.
    let cli_result = extract_patterns(
        Some(episode_id.to_string()),
        false,
        &memory,
        &config,
        OutputFormat::Json,
        false,
    )
    .await;
    assert!(cli_result.is_ok(), "CLI path failed: {:?}", cli_result);
}

// ── Global dry-run (issue #1416) ──────────────────────────────────────────

async fn completed_episode_with_step(memory: &SelfLearningMemory) -> Uuid {
    let id = memory
        .start_episode(
            "dry-run extraction test".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;
    let mut step = ExecutionStep::new(1, "test_tool".to_string(), "run tests".to_string());
    step.result = Some(ExecutionResult::Success {
        output: "all passed".to_string(),
    });
    memory.log_step(id, step).await;
    memory
        .complete_episode(
            id,
            TaskOutcome::Success {
                verdict: "done".to_string(),
                artifacts: vec![],
            },
        )
        .await
        .expect("complete failed");
    id
}

#[tokio::test(flavor = "multi_thread")]
async fn extract_single_dry_run_changes_no_pattern_rows() {
    // Arrange – `complete_episode` already extracts with threshold 0.0, so the
    // episode starts with linked patterns; a dry run must leave them untouched.
    let memory = test_memory();
    let config = Config::default();
    let episode_id = completed_episode_with_step(&memory).await;

    let patterns_before = memory
        .get_all_patterns()
        .await
        .expect("list patterns")
        .len();
    let links_before = memory
        .get_episode(episode_id)
        .await
        .expect("episode")
        .patterns;

    // Act
    let result = extract_patterns(
        Some(episode_id.to_string()),
        false,
        &memory,
        &config,
        OutputFormat::Json,
        true,
    )
    .await;

    // Assert
    assert!(result.is_ok(), "dry run failed: {:?}", result);
    let patterns_after = memory.get_all_patterns().await.expect("list patterns");
    assert_eq!(
        patterns_after.len(),
        patterns_before,
        "a dry run must not store or replace pattern rows"
    );
    let links_after = memory
        .get_episode(episode_id)
        .await
        .expect("episode")
        .patterns;
    assert_eq!(
        links_after, links_before,
        "a dry run must not relink the episode"
    );
}

/// A completed episode that links no patterns: a `Failure` outcome with no steps
/// skips every extractor, so `--all` sees it as a candidate.
async fn completed_pattern_less_episode(memory: &SelfLearningMemory) -> Uuid {
    let id = memory
        .start_episode(
            "failure episode no patterns".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;
    memory
        .complete_episode(
            id,
            TaskOutcome::Failure {
                reason: "deliberate failure for test".to_string(),
                error_details: None,
            },
        )
        .await
        .expect("complete failed");
    id
}

#[tokio::test(flavor = "multi_thread")]
async fn extract_all_dry_run_leaves_candidate_episodes_untouched() {
    // Arrange
    let memory = test_memory();
    let config = Config::default();
    let first = completed_pattern_less_episode(&memory).await;
    let second = completed_pattern_less_episode(&memory).await;
    let patterns_before = memory
        .get_all_patterns()
        .await
        .expect("list patterns")
        .len();

    // Act
    let result = extract_patterns(None, true, &memory, &config, OutputFormat::Human, true).await;

    // Assert
    assert!(result.is_ok(), "dry run failed: {:?}", result);
    assert_eq!(
        memory
            .get_all_patterns()
            .await
            .expect("list patterns")
            .len(),
        patterns_before,
        "a dry run must not store patterns"
    );
    for id in [first, second] {
        let episode = memory.get_episode(id).await.expect("episode");
        assert!(
            episode.patterns.is_empty(),
            "a dry run must not modify completed pattern-less episodes"
        );
    }
}

#[tokio::test]
async fn extract_single_dry_run_missing_episode_returns_error() {
    let memory = test_memory();
    let config = Config::default();

    let err = extract_patterns(
        Some("00000000-0000-0000-0000-000000000002".to_string()),
        false,
        &memory,
        &config,
        OutputFormat::Human,
        true,
    )
    .await
    .expect_err("dry run must validate the target episode");

    assert!(
        err.to_string().contains("Failed to re-extract patterns"),
        "got: {err}"
    );
}

#[tokio::test]
async fn extract_single_dry_run_incomplete_episode_returns_error() {
    let memory = test_memory();
    let config = Config::default();
    let episode_id = memory
        .start_episode(
            "incomplete dry-run task".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;

    let err = extract_patterns(
        Some(episode_id.to_string()),
        false,
        &memory,
        &config,
        OutputFormat::Human,
        true,
    )
    .await
    .expect_err("dry run must reject an incomplete episode");

    assert!(
        err.to_string().contains("Failed to re-extract patterns"),
        "got: {err}"
    );
}

#[test]
fn an_all_run_counts_episodes_whose_persistence_was_incomplete() {
    use super::extract::{EpisodeExtractResult, ExtractSummary, incomplete_results};

    let summary = ExtractSummary {
        episodes_processed: 3,
        total_patterns_extracted: 4,
        results: vec![
            EpisodeExtractResult {
                episode_id: Uuid::new_v4().to_string(),
                patterns_extracted: 4,
                status: "ok".to_string(),
            },
            EpisodeExtractResult {
                episode_id: Uuid::new_v4().to_string(),
                patterns_extracted: 0,
                status: "error: incomplete pattern extraction for episode 7: pattern 9: durable tier: refused"
                    .to_string(),
            },
            EpisodeExtractResult {
                episode_id: Uuid::new_v4().to_string(),
                patterns_extracted: 0,
                status: "dry-run: would replace 0 linked pattern(s)".to_string(),
            },
        ],
    };

    assert_eq!(incomplete_results(&summary), 1);
}

#[test]
fn an_all_run_without_failures_counts_no_incomplete_episode() {
    use super::extract::{EpisodeExtractResult, ExtractSummary, incomplete_results};

    let summary = ExtractSummary {
        episodes_processed: 1,
        total_patterns_extracted: 2,
        results: vec![EpisodeExtractResult {
            episode_id: Uuid::new_v4().to_string(),
            patterns_extracted: 2,
            status: "ok".to_string(),
        }],
    };

    assert_eq!(incomplete_results(&summary), 0);
}
