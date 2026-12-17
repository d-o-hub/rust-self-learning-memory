// Clippy suppressions for test utilities
#![expect(
    clippy::must_use_candidate,
    reason = "not every public value is must_use"
)]
#![expect(
    clippy::missing_errors_doc,
    reason = "error variants documented separately"
)]
#![expect(
    clippy::missing_panics_doc,
    reason = "panic paths documented separately"
)]
#![expect(clippy::doc_markdown, reason = "identifier backticks noisy in prose")]
#![expect(clippy::panic, reason = "panic used for invariant violations")]
#![cfg_attr(
    not(test),
    expect(clippy::wildcard_imports, reason = "glob imports used for preludes")
)]
#![expect(
    clippy::redundant_closure_for_method_calls,
    reason = "explicit closures aid readability"
)]
#![expect(clippy::expect_used, reason = "infallible expect in known-good paths")]
#![expect(clippy::uninlined_format_args, reason = "format args kept explicit")]

//! # Test Utilities
//!
//! Shared test utilities for the self-learning memory system.
//!
//! Provides:
//! - Test data generators
//! - Mock storage backends
//! - Test fixtures
//! - Helper functions

use do_memory_core::*;
#[cfg(any(feature = "turso", feature = "redb"))]
use tempfile::{TempDir, tempdir};
use uuid::Uuid;

/// Create a test episode with minimal configuration
pub fn create_test_episode(task_description: &str) -> Episode {
    Episode::new(
        task_description.to_string(),
        TaskContext::default(),
        TaskType::Testing,
    )
}

/// Create a test episode with specific context
pub fn create_test_episode_with_context(
    task_description: &str,
    context: TaskContext,
    task_type: TaskType,
) -> Episode {
    Episode::new(task_description.to_string(), context, task_type)
}

/// Create a completed episode for testing
pub fn create_completed_episode(task_description: &str, success: bool) -> Episode {
    let mut episode = create_test_episode(task_description);

    // Add some test steps
    for i in 0..3 {
        let mut step =
            ExecutionStep::new(i + 1, format!("test_tool_{}", i), format!("Action {}", i));
        step.result = Some(if success || i < 2 {
            ExecutionResult::Success {
                output: "OK".to_string(),
            }
        } else {
            ExecutionResult::Error {
                message: "Failed".to_string(),
            }
        });
        step.latency_ms = 100;
        episode.add_step(step);
    }

    // Complete the episode
    let outcome = if success {
        TaskOutcome::Success {
            verdict: "Test passed".to_string(),
            artifacts: vec![],
        }
    } else {
        TaskOutcome::Failure {
            reason: "Test failed".to_string(),
            error_details: None,
        }
    };

    episode.complete(outcome);
    episode
}

/// Create a test execution step
pub fn create_test_step(step_number: usize) -> ExecutionStep {
    let mut step = ExecutionStep::new(
        step_number,
        "test_tool".to_string(),
        "Test action".to_string(),
    );
    step.set_parameters(serde_json::json!({"test": "value"}));
    step.result = Some(ExecutionResult::Success {
        output: "Success".to_string(),
    });
    step.latency_ms = 50;
    step.tokens_used = Some(100);
    step
}

/// Create a test context with specific domain
pub fn create_test_context(domain: &str, language: Option<&str>) -> TaskContext {
    TaskContext {
        language: language.map(|s| s.to_string()),
        framework: None,
        complexity: ComplexityLevel::Moderate,
        domain: domain.to_string(),
        tags: vec![],
    }
}

/// Create multiple test episodes with different contexts
pub fn create_test_episodes(count: usize, domain: &str) -> Vec<Episode> {
    (0..count)
        .map(|i| {
            let context = create_test_context(domain, Some("rust"));
            create_test_episode_with_context(
                &format!("Test task {}", i),
                context,
                TaskType::Testing,
            )
        })
        .collect()
}

/// Create a test pattern
pub fn create_test_pattern(pattern_type: &str, success_rate: f32) -> Pattern {
    let context = TaskContext::default();

    match pattern_type {
        "tool_sequence" => Pattern::ToolSequence {
            id: Uuid::new_v4(),
            tools: vec!["tool1".to_string(), "tool2".to_string()],
            context,
            success_rate,
            avg_latency: chrono::Duration::milliseconds(100),
            occurrence_count: 5,
            effectiveness: PatternEffectiveness::new(),
        },
        "error_recovery" => Pattern::ErrorRecovery {
            id: Uuid::new_v4(),
            error_type: "connection_error".to_string(),
            recovery_steps: vec!["retry".to_string(), "backoff".to_string()],
            success_rate,
            context,
            effectiveness: PatternEffectiveness::new(),
        },
        _ => panic!("Unknown pattern type: {}", pattern_type),
    }
}

/// Create a test heuristic
pub fn create_test_heuristic(condition: &str, action: &str) -> Heuristic {
    Heuristic::new(condition.to_string(), action.to_string(), 0.8)
}

/// Generate test reward score
pub fn create_test_reward(total: f32) -> RewardScore {
    RewardScore {
        total,
        base: total * 0.7,
        efficiency: 1.2,
        complexity_bonus: 1.1,
        learning_bonus: 1.0,
        quality_multiplier: 1.0,
        abstention_score: 0.0,
        raw_reward: 0.0,
        normalized_reward: 0.0,
        decayed_reward: 0.0,
        effective_reward: 0.0,
    }
}

/// Generate test reflection
pub fn create_test_reflection() -> Reflection {
    Reflection {
        successes: vec!["Completed successfully".to_string()],
        improvements: vec!["Could be faster".to_string()],
        insights: vec!["Use caching".to_string()],
        generated_at: chrono::Utc::now(),
    }
}

/// Create an in-memory Turso storage instance for testing
#[cfg(feature = "turso")]
pub async fn in_memory_storage() -> do_memory_storage_turso::TursoStorage {
    do_memory_storage_turso::TursoStorage::new_in_memory()
        .await
        .expect("Failed to create in-memory storage")
}

/// Create a temporary local Turso storage instance for testing
#[cfg(feature = "turso")]
pub async fn temp_local_storage() -> (do_memory_storage_turso::TursoStorage, TempDir) {
    let dir = tempdir().expect("Failed to create temp dir");
    let path = dir.path().join("test_memory.db");
    let storage = do_memory_storage_turso::TursoStorage::new_local(&path)
        .await
        .expect("Failed to create local storage");
    (storage, dir)
}

/// Create a temporary local redb storage instance for testing
#[cfg(feature = "redb")]
pub async fn in_memory_redb_storage() -> (do_memory_storage_redb::RedbStorage, TempDir) {
    let dir = tempdir().expect("Failed to create temp dir");
    let path = dir.path().join("test_memory.redb");
    let storage = do_memory_storage_redb::RedbStorage::new(&path)
        .await
        .expect("Failed to create redb storage");
    (storage, dir)
}

/// Create a SelfLearningMemory with hybrid Turso and redb storage backends
///
/// # Warning
///
/// The returned `TempDir` instances MUST be kept alive for the duration of the test.
/// Dropping them will delete the underlying storage files, causing subsequent
/// operations to fail.
#[cfg(all(feature = "turso", feature = "redb"))]
pub async fn hybrid_memory() -> (do_memory_core::memory::SelfLearningMemory, TempDir, TempDir) {
    let (turso, turso_dir) = temp_local_storage().await;
    let (redb, redb_dir) = in_memory_redb_storage().await;

    turso
        .initialize_schema()
        .await
        .expect("Initialize Turso schema");
    redb.initialize_schema()
        .await
        .expect("Initialize redb schema");

    // Set thresholds to 0.0 to ensure all episodes are accepted regardless of quality
    // for storage consistency and parity tests.
    let config = MemoryConfig {
        quality_threshold: 0.0,
        pattern_extraction_threshold: 0.0,
        ..MemoryConfig::default()
    };

    let memory = do_memory_core::memory::SelfLearningMemory::with_storage(
        config,
        std::sync::Arc::new(turso),
        std::sync::Arc::new(redb),
    );

    (memory, turso_dir, redb_dir)
}

/// Assert that two episodes are identical for the purposes of storage parity
pub fn assert_episode_parity(a: &Episode, b: &Episode) {
    assert_eq!(a.episode_id, b.episode_id, "Episode ID mismatch");
    assert_eq!(
        a.task_description, b.task_description,
        "Task description mismatch"
    );
    assert_eq!(a.task_type, b.task_type, "Task type mismatch");
    assert_eq!(a.steps.len(), b.steps.len(), "Steps count mismatch");

    for (i, (s_a, s_b)) in a.steps.iter().zip(b.steps.iter()).enumerate() {
        assert_eq!(
            s_a.step_number, s_b.step_number,
            "Step {} number mismatch",
            i
        );
        assert_eq!(s_a.tool, s_b.tool, "Step {} tool mismatch", i);
    }

    assert_eq!(
        a.reward.is_some(),
        b.reward.is_some(),
        "Reward presence mismatch"
    );
    if let (Some(r_a), Some(r_b)) = (&a.reward, &b.reward) {
        assert_eq!(r_a, r_b, "Reward value mismatch");
    }

    assert_eq!(
        a.reflection.is_some(),
        b.reflection.is_some(),
        "Reflection presence mismatch"
    );
    if let (Some(r_a), Some(r_b)) = (&a.reflection, &b.reflection) {
        assert_eq!(r_a, r_b, "Reflection value mismatch");
    }
}

// Re-export multi-dimension test utilities
#[cfg(feature = "turso")]
pub mod multi_dimension;

// One episode-deletion fixture shared by the redb and Turso cascade tests (#1382)
pub mod episode_deletion_fixture;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_create_test_episode() {
        let episode = create_test_episode("Test task");
        assert_eq!(episode.task_description, "Test task");
        assert!(!episode.is_complete());
    }

    #[test]
    fn test_create_completed_episode() {
        let episode = create_completed_episode("Test", true);
        assert!(episode.is_complete());
        assert_eq!(episode.steps.len(), 3);
    }

    #[test]
    fn test_create_test_pattern() {
        let pattern = create_test_pattern("tool_sequence", 0.9);
        assert!((pattern.success_rate() - 0.9).abs() < 0.001);
    }
}
