//! Tests for memory-cli/src/commands/episode/core/cleanup.rs.
use super::*;
use do_memory_core::{MemoryConfig, TaskContext, TaskOutcome, TaskType};

#[test]
fn build_policy_applies_presets_and_overrides() {
    let args = CleanupPolicyArgs {
        preset: RetentionPresetArg::StorageLimited,
        criterion: Some(RetentionCriterionArg::FailedOnly),
        max_age_days: Some(14),
        min_reward: Some(0.45),
        max_episodes: Some(250),
        batch_size: Some(25),
        dry_run: true,
        confirm: false,
    };
    let policy = args.build_policy().unwrap();
    assert_eq!(policy.criterion, RetentionCriterion::FailedOnly);
    assert_eq!(policy.max_age_days, 14);
    assert!((policy.min_reward_threshold - 0.45).abs() < f64::EPSILON);
    assert_eq!(policy.max_episodes, 250);
    assert_eq!(policy.cleanup_batch_size, 25);
    assert!(policy.dry_run);
}

#[test]
fn build_policy_rejects_invalid_values() {
    let bad_age = CleanupPolicyArgs {
        max_age_days: Some(-1),
        ..Default::default()
    };
    assert!(bad_age.build_policy().is_err());

    let bad_reward = CleanupPolicyArgs {
        min_reward: Some(1.5),
        ..Default::default()
    };
    assert!(bad_reward.build_policy().is_err());

    let bad_batch = CleanupPolicyArgs {
        batch_size: Some(0),
        ..Default::default()
    };
    assert!(bad_batch.build_policy().is_err());
}

#[tokio::test]
async fn cleanup_command_counts_and_sweeps_failed_episodes() {
    let memory = SelfLearningMemory::with_config(MemoryConfig {
        quality_threshold: 0.0,
        ..Default::default()
    });
    let ok_id = memory
        .start_episode(
            "Keep successful episode".to_string(),
            TaskContext::default(),
            TaskType::CodeGeneration,
        )
        .await;
    memory
        .complete_episode(
            ok_id,
            TaskOutcome::Success {
                verdict: "ok".to_string(),
                artifacts: vec![],
            },
        )
        .await
        .unwrap();

    let fail_id = memory
        .start_episode(
            "Clean failed episode".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;
    memory
        .complete_episode(
            fail_id,
            TaskOutcome::Failure {
                reason: "failed".to_string(),
                error_details: None,
            },
        )
        .await
        .unwrap();

    let args = CleanupPolicyArgs {
        criterion: Some(RetentionCriterionArg::FailedOnly),
        dry_run: true,
        ..Default::default()
    };
    let policy = args.build_policy().unwrap();
    assert_eq!(memory.count_cleanup_candidates(&policy).await.unwrap(), 1);

    let live_policy = CleanupPolicyArgs {
        criterion: Some(RetentionCriterionArg::FailedOnly),
        dry_run: false,
        confirm: true,
        ..Default::default()
    }
    .build_policy()
    .unwrap();
    let res = memory.cleanup_episodes(&live_policy).await.unwrap();
    assert_eq!(res.deleted_ids, vec![fail_id]);
    assert!(memory.get_episode(fail_id).await.is_err());
    assert!(memory.get_episode(ok_id).await.is_ok());

    let out = EpisodeCleanupOutput {
        dry_run: false,
        count_only: false,
        criterion: "FailedOnly".to_string(),
        evaluated: res.evaluated,
        deleted: res.deleted,
        kept: res.kept,
        deleted_ids: vec![fail_id.to_string()],
        duration_ms: res.duration_ms,
        errors: vec![],
    };
    let mut buf = Vec::new();
    out.write_human(&mut buf).unwrap();
    let rendered = String::from_utf8(buf).unwrap();
    assert!(rendered.contains("deleted: 1"));
    assert!(rendered.contains(&fail_id.to_string()));
}

#[test]
fn build_policy_supports_every_preset_and_criterion() {
    for preset in [
        RetentionPresetArg::Default,
        RetentionPresetArg::StorageLimited,
        RetentionPresetArg::Aggressive,
        RetentionPresetArg::Archival,
    ] {
        let policy = CleanupPolicyArgs {
            preset,
            ..Default::default()
        }
        .build_policy()
        .unwrap();
        assert!(policy.dry_run);
    }

    for (argument, expected) in [
        (RetentionCriterionArg::KeepAll, RetentionCriterion::KeepAll),
        (
            RetentionCriterionArg::AgeBased,
            RetentionCriterion::AgeBased,
        ),
        (
            RetentionCriterionArg::RewardBased,
            RetentionCriterion::RewardBased,
        ),
        (
            RetentionCriterionArg::Unreferenced,
            RetentionCriterion::Unreferenced,
        ),
        (
            RetentionCriterionArg::FailedOnly,
            RetentionCriterion::FailedOnly,
        ),
        (
            RetentionCriterionArg::Combined,
            RetentionCriterion::Combined,
        ),
    ] {
        assert_eq!(RetentionCriterion::from(argument), expected);
    }
}

#[test]
fn write_human_renders_count_only_and_error_lines() {
    let count = EpisodeCleanupOutput {
        dry_run: true,
        count_only: true,
        criterion: "KeepAll".to_string(),
        evaluated: 0,
        deleted: 3,
        kept: 0,
        deleted_ids: Vec::new(),
        duration_ms: 0,
        errors: Vec::new(),
    };
    let mut count_buf = Vec::new();
    count.write_human(&mut count_buf).unwrap();
    assert_eq!(
        String::from_utf8(count_buf).unwrap(),
        "Cleanup candidates (KeepAll): 3\n"
    );

    let output = EpisodeCleanupOutput {
        dry_run: true,
        count_only: false,
        criterion: "FailedOnly".to_string(),
        evaluated: 2,
        deleted: 1,
        kept: 1,
        deleted_ids: vec!["episode-1".to_string()],
        duration_ms: 5,
        errors: vec!["storage unavailable".to_string()],
    };
    let mut output_buf = Vec::new();
    output.write_human(&mut output_buf).unwrap();
    let rendered = String::from_utf8(output_buf).unwrap();
    assert!(rendered.contains("[DRY RUN] Episode Cleanup (FailedOnly)"));
    assert!(rendered.contains("  - episode-1"));
    assert!(rendered.contains("  ! storage unavailable"));
}

#[test]
fn write_human_propagates_writer_errors() {
    let count_only = EpisodeCleanupOutput {
        dry_run: false,
        count_only: true,
        criterion: "KeepAll".to_string(),
        evaluated: 0,
        deleted: 0,
        kept: 0,
        deleted_ids: Vec::new(),
        duration_ms: 0,
        errors: Vec::new(),
    };
    let assert_write_zero = |output: &EpisodeCleanupOutput| {
        let mut buffer = [0_u8; 0];
        let error = output.write_human(&mut buffer[..]).unwrap_err();
        assert_eq!(
            error
                .downcast_ref::<std::io::Error>()
                .expect("writer error is preserved")
                .kind(),
            std::io::ErrorKind::WriteZero
        );
    };
    assert_write_zero(&count_only);

    let normal = EpisodeCleanupOutput {
        count_only: false,
        ..count_only
    };
    assert_write_zero(&normal);
}

#[tokio::test]
async fn cleanup_command_counts_previews_and_deletes_failed_episodes() {
    let memory = SelfLearningMemory::with_config(MemoryConfig {
        quality_threshold: 0.0,
        ..Default::default()
    });
    let failed_id = memory
        .start_episode(
            "Failed episode for cleanup command".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;
    memory
        .complete_episode(
            failed_id,
            TaskOutcome::Failure {
                reason: "failed".to_string(),
                error_details: None,
            },
        )
        .await
        .unwrap();

    let args = CleanupPolicyArgs {
        criterion: Some(RetentionCriterionArg::FailedOnly),
        ..Default::default()
    };
    cleanup_episodes_command(
        args.clone(),
        true,
        &memory,
        &Config::default(),
        OutputFormat::Json,
    )
    .await
    .unwrap();
    assert!(memory.get_episode(failed_id).await.is_ok());

    cleanup_episodes_command(args, false, &memory, &Config::default(), OutputFormat::Json)
        .await
        .unwrap();
    assert!(memory.get_episode(failed_id).await.is_ok());

    let live_args = CleanupPolicyArgs {
        criterion: Some(RetentionCriterionArg::FailedOnly),
        dry_run: false,
        confirm: true,
        ..Default::default()
    };
    cleanup_episodes_command(
        live_args,
        false,
        &memory,
        &Config::default(),
        OutputFormat::Json,
    )
    .await
    .unwrap();
    assert!(memory.get_episode(failed_id).await.is_err());
}

#[tokio::test]
async fn aggressive_preset_spares_young_high_reward_episode() {
    let memory = SelfLearningMemory::with_config(MemoryConfig {
        quality_threshold: 0.0,
        ..Default::default()
    });
    let id = memory
        .start_episode(
            "Recent high-value task".to_string(),
            TaskContext::default(),
            TaskType::CodeGeneration,
        )
        .await;
    memory
        .complete_episode(
            id,
            TaskOutcome::Success {
                verdict: "ok".to_string(),
                artifacts: vec![],
            },
        )
        .await
        .unwrap();

    let args = CleanupPolicyArgs {
        preset: RetentionPresetArg::Aggressive,
        confirm: true,
        ..Default::default()
    };
    let policy = args.build_policy().unwrap();
    // Count and preview: zero candidates for the young, high-reward,
    // under-quota episode (issue #1324).
    cleanup_episodes_command(
        args.clone(),
        true,
        &memory,
        &Config::default(),
        OutputFormat::Json,
    )
    .await
    .unwrap();
    assert_eq!(memory.count_cleanup_candidates(&policy).await.unwrap(), 0);

    cleanup_episodes_command(
        args.clone(),
        false,
        &memory,
        &Config::default(),
        OutputFormat::Json,
    )
    .await
    .unwrap();
    assert!(memory.get_episode(id).await.is_ok());

    // Live cleanup: still nothing deleted and the ID stays readable.
    cleanup_episodes_command(
        args.clone(),
        false,
        &memory,
        &Config::default(),
        OutputFormat::Json,
    )
    .await
    .unwrap();
    assert!(memory.get_episode(id).await.is_ok());

    // Old records remain eligible under the aggressive preset.
    let mut old = do_memory_core::Episode::new(
        "Old task".to_string(),
        TaskContext::default(),
        TaskType::Testing,
    );
    old.start_time = chrono::Utc::now() - chrono::Duration::days(30);
    memory.update_episode_full(&old).await.unwrap();
    assert_eq!(memory.count_cleanup_candidates(&policy).await.unwrap(), 1);
}
