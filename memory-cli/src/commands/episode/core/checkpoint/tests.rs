use super::*;
use chrono::Utc;
use do_memory_core::{MemoryConfig, TaskContext, TaskType};

async fn setup_test_episode() -> (SelfLearningMemory, Config, Uuid) {
    let memory = SelfLearningMemory::with_config(MemoryConfig {
        quality_threshold: 0.0,
        batch_config: None,
        ..MemoryConfig::default()
    });
    let config = Config::default();
    let episode_id = memory
        .start_episode(
            "CLI checkpoint task".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;
    for i in 1..=3 {
        let step = do_memory_core::ExecutionStep::new(i, "tool".to_string(), format!("action {i}"));
        memory.log_step(episode_id, step).await;
    }
    (memory, config, episode_id)
}

#[tokio::test]
async fn test_cli_checkpoint_and_list() {
    let (memory, config, episode_id) = setup_test_episode().await;

    let res = checkpoint(
        episode_id.to_string(),
        "pause reason".to_string(),
        Some("note context".to_string()),
        &memory,
        &config,
        OutputFormat::Json,
        false,
    )
    .await;
    assert!(res.is_ok());

    let list_res = list_checkpoints(
        episode_id.to_string(),
        &memory,
        &config,
        OutputFormat::Human,
    )
    .await;
    assert!(list_res.is_ok());

    let list_json =
        list_checkpoints(episode_id.to_string(), &memory, &config, OutputFormat::Json).await;
    assert!(list_json.is_ok());

    let list_yaml =
        list_checkpoints(episode_id.to_string(), &memory, &config, OutputFormat::Yaml).await;
    assert!(list_yaml.is_ok());
}

#[tokio::test]
async fn test_cli_handoff_and_resume_compact_and_full() {
    let (memory, config, episode_id) = setup_test_episode().await;

    let cp = checkpoint_episode(&memory, episode_id, "pause".to_string())
        .await
        .unwrap();

    // Test handoff compact and full
    assert!(
        handoff(
            cp.checkpoint_id.to_string(),
            false,
            Some(2048),
            &memory,
            &config,
            OutputFormat::Human,
            false,
        )
        .await
        .is_ok()
    );

    assert!(
        handoff(
            cp.checkpoint_id.to_string(),
            true,
            None,
            &memory,
            &config,
            OutputFormat::Human,
            false,
        )
        .await
        .is_ok()
    );

    // Test resume compact and full
    assert!(
        resume(
            cp.checkpoint_id.to_string(),
            false,
            &memory,
            &config,
            OutputFormat::Human,
            false,
        )
        .await
        .is_ok()
    );

    assert!(
        resume(
            cp.checkpoint_id.to_string(),
            true,
            &memory,
            &config,
            OutputFormat::Human,
            false,
        )
        .await
        .is_ok()
    );
}

#[test]
fn test_checkpoint_result_formats() {
    let cp_res = CheckpointResult {
        checkpoint_id: Uuid::new_v4().to_string(),
        episode_id: Uuid::new_v4().to_string(),
        label: "test label".to_string(),
        step_number: 1,
        timestamp: Utc::now().to_rfc3339(),
        is_abstention: true,
    };
    assert!(cp_res.write(OutputFormat::Human).is_ok());
    assert!(cp_res.write(OutputFormat::Json).is_ok());
    assert!(cp_res.write(OutputFormat::Yaml).is_ok());
}

#[test]
fn test_handoff_result_formats() {
    let h_res = HandoffResult {
        checkpoint_id: Uuid::new_v4().to_string(),
        episode_id: Uuid::new_v4().to_string(),
        current_goal: "goal".to_string(),
        timestamp: Utc::now().to_rfc3339(),
        steps_completed_count: 2,
        what_worked: vec!["worked".to_string()],
        what_failed: vec!["failed".to_string()],
        salient_facts: vec!["fact".to_string()],
        suggested_next_steps: vec!["next".to_string()],
        pattern_count: 1,
        heuristic_count: 1,
    };
    assert!(h_res.write(OutputFormat::Human).is_ok());
    assert!(h_res.write(OutputFormat::Json).is_ok());
    assert!(h_res.write(OutputFormat::Yaml).is_ok());
}

#[test]
fn test_resume_result_formats() {
    let r_res = ResumeResult {
        new_episode_id: Uuid::new_v4().to_string(),
        checkpoint_id: Uuid::new_v4().to_string(),
    };
    assert!(r_res.write(OutputFormat::Human).is_ok());
    assert!(r_res.write(OutputFormat::Json).is_ok());
    assert!(r_res.write(OutputFormat::Yaml).is_ok());
}

#[tokio::test]
async fn dry_run_checkpoint_does_not_persist_a_checkpoint() {
    let (memory, config, episode_id) = setup_test_episode().await;

    checkpoint(
        episode_id.to_string(),
        "handoff preview".to_string(),
        None,
        &memory,
        &config,
        OutputFormat::Json,
        true,
    )
    .await
    .expect("dry-run preview should succeed");

    let checkpoints = memory
        .get_checkpoints(episode_id)
        .await
        .expect("read checkpoints");
    assert!(
        checkpoints.is_empty(),
        "dry run must not create a durable checkpoint"
    );
}

#[tokio::test]
async fn dry_run_resume_does_not_create_an_episode() {
    let (memory, config, episode_id) = setup_test_episode().await;
    let cp = checkpoint_episode(&memory, episode_id, "pause".to_string())
        .await
        .expect("create checkpoint");

    let before = memory
        .get_all_episodes()
        .await
        .expect("list episodes")
        .len();
    resume(
        cp.checkpoint_id.to_string(),
        false,
        &memory,
        &config,
        OutputFormat::Json,
        true,
    )
    .await
    .expect("dry-run resume should succeed");
    resume(
        cp.checkpoint_id.to_string(),
        true,
        &memory,
        &config,
        OutputFormat::Json,
        true,
    )
    .await
    .expect("full dry-run resume should succeed");
    let after = memory
        .get_all_episodes()
        .await
        .expect("list episodes")
        .len();

    assert_eq!(before, after, "dry-run resume must not create an episode");
}

#[test]
fn resume_preview_has_no_committed_episode_id() {
    let preview = ResumePreview {
        action: "resume",
        checkpoint_id: Uuid::new_v4().to_string(),
        source_episode_id: Uuid::new_v4().to_string(),
        profile: "compact",
        dry_run: true,
    };
    let value = serde_json::to_value(&preview).expect("serialize preview");

    assert!(value.get("new_episode_id").is_none());
    assert_eq!(value.get("dry_run").and_then(|v| v.as_bool()), Some(true));
    assert!(preview.write(OutputFormat::Human).is_ok());
    assert!(preview.write(OutputFormat::Yaml).is_ok());
}

#[test]
fn checkpoint_preview_writes_every_format() {
    let preview = CheckpointPreview {
        action: "checkpoint",
        episode_id: Uuid::new_v4().to_string(),
        label: "checkpoint-preview".to_string(),
        step_number: 3,
        note: Some("note".to_string()),
        dry_run: true,
    };

    assert!(preview.write(OutputFormat::Json).is_ok());
    assert!(preview.write(OutputFormat::Yaml).is_ok());
    assert!(preview.write(OutputFormat::Human).is_ok());
}

#[tokio::test]
async fn dry_run_checkpoint_rejects_a_completed_episode() {
    let (memory, config, episode_id) = setup_test_episode().await;
    memory
        .complete_episode(
            episode_id,
            do_memory_core::TaskOutcome::Success {
                verdict: "done".to_string(),
                artifacts: Vec::new(),
            },
        )
        .await
        .expect("complete episode");

    let err = checkpoint(
        episode_id.to_string(),
        "late preview".to_string(),
        None,
        &memory,
        &config,
        OutputFormat::Human,
        true,
    )
    .await
    .expect_err("a completed episode cannot take a checkpoint");

    assert!(
        err.to_string().contains("completed episode"),
        "unexpected error: {err}"
    );
}
