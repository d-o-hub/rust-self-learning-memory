//! Compiles and runs the Rust pattern-search block published in `README.md`.
//!
//! A public signature change that invalidates the README snippet breaks this
//! test, so the quick-start example cannot silently rot.

use do_memory_core::{ComplexityLevel, SelfLearningMemory, TaskContext, TaskType};

#[tokio::test]
async fn readme_pattern_search_example_compiles_and_runs() -> anyhow::Result<()> {
    let memory = SelfLearningMemory::new();

    let context = TaskContext {
        domain: "web-api".to_string(),
        language: Some("rust".to_string()),
        framework: None,
        complexity: ComplexityLevel::Moderate,
        tags: vec!["rest".to_string(), "async".to_string()],
    };

    let _ = memory
        .search_patterns_semantic(
            "How to handle API rate limiting with retries",
            context.clone(),
            5, // limit
        )
        .await?;

    let _ = memory
        .recommend_patterns_for_task(
            "Build async HTTP client with connection pooling",
            context.clone(),
            3,
        )
        .await?;

    let _ = memory
        .retrieve_playbooks(
            "Implement user authentication",
            "security",
            TaskType::CodeGeneration,
            context,
            1, // max playbooks
            5, // max steps
        )
        .await;

    Ok(())
}
