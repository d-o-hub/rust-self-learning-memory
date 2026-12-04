//! Tests for episode retention module

use super::*;
use crate::episode::Episode;
use crate::types::{RewardScore, TaskContext, TaskOutcome, TaskType};

fn create_test_episode() -> Episode {
    Episode::new(
        "test task".to_string(),
        TaskContext::default(),
        TaskType::CodeGeneration,
    )
}

#[test]
fn test_default_policy() {
    let policy = EpisodeRetentionPolicy::default();
    assert!(policy.validate().is_ok());
    assert_eq!(policy.max_age_days, DEFAULT_MAX_AGE_DAYS);
    assert_eq!(policy.max_episodes, DEFAULT_MAX_EPISODES);
}

#[test]
fn test_storage_limited_policy() {
    let policy = EpisodeRetentionPolicy::storage_limited();
    assert!(policy.validate().is_ok());
    assert!(policy.max_age_days < DEFAULT_MAX_AGE_DAYS);
    assert!(policy.max_episodes < DEFAULT_MAX_EPISODES);
}

#[test]
fn test_archival_policy() {
    let policy = EpisodeRetentionPolicy::archival();
    assert!(policy.validate().is_ok());
    assert_eq!(policy.criterion, RetentionCriterion::KeepAll);
}

#[test]
fn test_aggressive_policy() {
    let policy = EpisodeRetentionPolicy::aggressive();
    assert!(policy.validate().is_ok());
    assert!(policy.max_age_days <= 7);
    assert!(!policy.keep_pattern_sources);
}

#[test]
fn test_should_retain_keep_all() {
    let policy = EpisodeRetentionPolicy::archival();
    let episode = create_test_episode();
    assert!(policy.should_retain(&episode, Utc::now()));
}

#[test]
fn test_should_retain_age_based() {
    let policy = EpisodeRetentionPolicy::default()
        .with_criterion(RetentionCriterion::AgeBased)
        .with_max_age_days(30);

    // Recent episode - should keep
    let recent = create_test_episode();
    assert!(policy.should_retain(&recent, Utc::now()));

    // Old episode - would require modifying episode start_time
    // For now, just verify policy logic works with current episode
}

#[test]
fn test_should_retain_with_patterns() {
    let policy = EpisodeRetentionPolicy::default().with_criterion(RetentionCriterion::Unreferenced);

    let mut episode = create_test_episode();
    episode.patterns.push(uuid::Uuid::new_v4());

    // Episode with patterns should be kept
    assert!(policy.should_retain(&episode, Utc::now()));
}

#[test]
fn test_builder_methods() {
    let policy = EpisodeRetentionPolicy::new()
        .with_max_age_days(60)
        .with_min_reward_threshold(0.5)
        .with_max_episodes(5000)
        .with_cleanup_batch_size(50)
        .with_dry_run(true);

    assert_eq!(policy.max_age_days, 60);
    assert_eq!(policy.min_reward_threshold, 0.5);
    assert_eq!(policy.max_episodes, 5000);
    assert_eq!(policy.cleanup_batch_size, 50);
    assert!(policy.dry_run);
}

#[test]
fn test_invalid_policy() {
    let invalid_age = EpisodeRetentionPolicy::default().with_max_age_days(-1);
    assert!(invalid_age.validate().is_err());

    // Note: with_min_reward_threshold clamps values to 0.0-1.0, so validation passes
    // This tests the validate() function directly with an unclamped value
    let invalid_threshold = EpisodeRetentionPolicy {
        min_reward_threshold: 1.5,
        ..Default::default()
    };
    assert!(invalid_threshold.validate().is_err());
}

#[test]
fn test_cleanup_result() {
    let mut result = CleanupResult::new();
    result.evaluated = 10;
    result.add_deleted(uuid::Uuid::new_v4());
    result.add_deleted(uuid::Uuid::new_v4());
    result.add_kept(uuid::Uuid::new_v4());

    assert_eq!(result.deleted, 2);
    assert_eq!(result.kept, 1);
    assert_eq!(result.deleted_ids.len(), 2);
    assert!(!result.has_errors());
    assert_eq!(result.success_rate(), 1.0);
}

#[test]
fn test_cleanup_result_with_errors() {
    let mut result = CleanupResult::new();
    result.evaluated = 10;
    result.add_error("Failed to delete episode".to_string());

    assert!(result.has_errors());
    assert!(result.success_rate() < 1.0);
}

#[test]
fn test_plan_cleanup_enforces_max_episodes_and_batch_size() {
    let mut ep1 = create_test_episode();
    ep1.patterns.push(uuid::Uuid::new_v4());
    let mut ep2 = create_test_episode();
    ep2.patterns.push(uuid::Uuid::new_v4());
    let mut ep3 = create_test_episode();
    ep3.patterns.push(uuid::Uuid::new_v4());

    let episodes = vec![ep1, ep2, ep3];
    let policy = EpisodeRetentionPolicy::default()
        .with_criterion(RetentionCriterion::Unreferenced)
        .with_max_episodes(1)
        .with_cleanup_batch_size(1);

    assert_eq!(policy.count_candidates(&episodes, Utc::now()).unwrap(), 2);

    let (planned, to_delete) = policy.plan_cleanup(&episodes, Utc::now()).unwrap();
    assert_eq!(planned.evaluated, 3);
    assert_eq!(to_delete.len(), 1);
    assert_eq!(planned.kept, 2);

    let (dry, dry_to_delete) = policy
        .with_dry_run(true)
        .plan_cleanup(&episodes, Utc::now())
        .unwrap();
    assert!(
        dry_to_delete.is_empty(),
        "dry run must not return execution IDs"
    );
    assert_eq!(dry.deleted, 1);
    assert_eq!(dry.kept, 2);
}

fn with_reward(episode: &mut Episode, total: f32) {
    episode.reward = Some(RewardScore {
        total,
        base: total,
        efficiency: 1.0,
        complexity_bonus: 1.0,
        quality_multiplier: 1.0,
        learning_bonus: 0.0,
        abstention_score: 0.0,
        raw_reward: total,
        normalized_reward: total,
        decayed_reward: total,
        effective_reward: total,
    });
}

#[test]
fn combined_reference_criterion_evaluates_only_enabled_flags() {
    let now = Utc::now();
    let mut no_refs = create_test_episode();
    no_refs.start_time = now;

    let mut with_patterns = create_test_episode();
    with_patterns.start_time = now;
    with_patterns.patterns.push(uuid::Uuid::new_v4());

    let mut with_heuristics = create_test_episode();
    with_heuristics.start_time = now;
    with_heuristics.heuristics.push(uuid::Uuid::new_v4());

    // No reference-retention flags enabled: the reference criterion is vacuous.
    let aggressive = EpisodeRetentionPolicy::aggressive();
    assert!(aggressive.should_retain(&no_refs, now));
    assert!(aggressive.should_retain(&with_patterns, now));
    assert!(aggressive.should_retain(&with_heuristics, now));

    // Only pattern sources enabled: only patterns protect.
    let mut patterns_only =
        EpisodeRetentionPolicy::default().with_criterion(RetentionCriterion::Combined);
    patterns_only.keep_heuristic_sources = false;
    assert!(patterns_only.should_retain(&with_patterns, now));
    assert!(!patterns_only.should_retain(&with_heuristics, now));
    assert!(!patterns_only.should_retain(&no_refs, now));

    // Only heuristic sources enabled: only heuristics protect.
    let mut heuristics_only =
        EpisodeRetentionPolicy::default().with_criterion(RetentionCriterion::Combined);
    heuristics_only.keep_pattern_sources = false;
    assert!(heuristics_only.should_retain(&with_heuristics, now));
    assert!(!heuristics_only.should_retain(&with_patterns, now));
    assert!(!heuristics_only.should_retain(&no_refs, now));

    // Both enabled: either reference source protects.
    let both = EpisodeRetentionPolicy::default().with_criterion(RetentionCriterion::Combined);
    assert!(both.should_retain(&with_patterns, now));
    assert!(both.should_retain(&with_heuristics, now));
    assert!(!both.should_retain(&no_refs, now));
}

#[test]
fn explicit_unreferenced_criterion_is_flag_independent() {
    let now = Utc::now();
    let mut with_patterns = create_test_episode();
    with_patterns.start_time = now;
    with_patterns.patterns.push(uuid::Uuid::new_v4());

    let mut with_heuristics = create_test_episode();
    with_heuristics.start_time = now;
    with_heuristics.heuristics.push(uuid::Uuid::new_v4());

    let mut unreferenced = create_test_episode();
    unreferenced.start_time = now;

    for policy in [
        EpisodeRetentionPolicy::default().with_criterion(RetentionCriterion::Unreferenced),
        EpisodeRetentionPolicy::aggressive().with_criterion(RetentionCriterion::Unreferenced),
    ] {
        assert!(policy.should_retain(&with_patterns, now));
        assert!(policy.should_retain(&with_heuristics, now));
        assert!(!policy.should_retain(&unreferenced, now));
    }
}

#[test]
fn failed_only_uses_actual_references_regardless_of_flags() {
    let now = Utc::now();
    let mut failed_no_refs = create_test_episode();
    failed_no_refs.start_time = now;
    failed_no_refs.outcome = Some(TaskOutcome::Failure {
        reason: "flaky".to_string(),
        error_details: None,
    });

    let mut failed_with_patterns = create_test_episode();
    failed_with_patterns.start_time = now;
    failed_with_patterns.outcome = Some(TaskOutcome::Failure {
        reason: "flaky".to_string(),
        error_details: None,
    });
    failed_with_patterns.patterns.push(uuid::Uuid::new_v4());

    for policy in [
        EpisodeRetentionPolicy::aggressive().with_criterion(RetentionCriterion::FailedOnly),
        EpisodeRetentionPolicy::default().with_criterion(RetentionCriterion::FailedOnly),
    ] {
        assert!(policy.should_retain(&failed_with_patterns, now));
        assert!(!policy.should_retain(&failed_no_refs, now));
    }
}

#[test]
fn aggressive_preset_fixture_yields_zero_candidates() {
    let policy = EpisodeRetentionPolicy::aggressive();
    let now = Utc::now();

    // Young, high-reward, under-quota episode with no reference signals: the
    // exact fixture from issue #1324.
    let mut episode = create_test_episode();
    episode.start_time = now - chrono::Duration::seconds(30);
    with_reward(&mut episode, 1.885);

    assert!(policy.should_retain(&episode, now));
    assert_eq!(policy.count_candidates(&[episode.clone()], now).unwrap(), 0);

    let (planned, to_delete) = policy.plan_cleanup(&[episode.clone()], now).unwrap();
    assert!(to_delete.is_empty(), "preview must not select the fixture");
    assert_eq!(planned.deleted_ids, Vec::<uuid::Uuid>::new());
    assert_eq!(planned.kept, 1);
}

#[test]
fn aggressive_preset_still_deletes_old_and_low_reward() {
    let policy = EpisodeRetentionPolicy::aggressive();
    let now = Utc::now();

    let mut old = create_test_episode();
    old.start_time = now - chrono::Duration::days(30);

    let mut low_reward = create_test_episode();
    low_reward.start_time = now - chrono::Duration::seconds(60);
    with_reward(&mut low_reward, 0.1);

    let mut young_high = create_test_episode();
    young_high.start_time = now - chrono::Duration::seconds(30);
    with_reward(&mut young_high, 1.885);

    let episodes = vec![old.clone(), low_reward.clone(), young_high.clone()];
    assert_eq!(policy.count_candidates(&episodes, now).unwrap(), 2);

    // Quota still selects the oldest surplus records when the reference
    // criterion passes for everything.
    let quota_policy = EpisodeRetentionPolicy {
        max_episodes: 1,
        cleanup_batch_size: 1,
        ..EpisodeRetentionPolicy::aggressive()
    };
    let mut oldest_surplus = create_test_episode();
    oldest_surplus.start_time = now - chrono::Duration::seconds(120);
    let mut middle_surplus = create_test_episode();
    middle_surplus.start_time = now - chrono::Duration::seconds(90);
    let mut newest_kept = create_test_episode();
    newest_kept.start_time = now - chrono::Duration::seconds(30);
    let quota_episodes = vec![
        oldest_surplus.clone(),
        middle_surplus.clone(),
        newest_kept.clone(),
    ];

    let mut ordered = quota_episodes.clone();
    ordered.sort_by_key(|ep| (ep.start_time, ep.episode_id));
    let surplus_ids: Vec<uuid::Uuid> = ordered.iter().take(2).map(|e| e.episode_id).collect();
    let kept_id = ordered[2].episode_id;

    let (to_delete, to_keep) = quota_policy
        .select_cleanup_candidates(&quota_episodes, now, false)
        .unwrap();
    assert_eq!(to_delete, surplus_ids);
    assert_eq!(to_keep, vec![kept_id]);

    // Batch cap applies after quota selection.
    let (capped_delete, _) = quota_policy
        .select_cleanup_candidates(&quota_episodes, now, true)
        .unwrap();
    assert_eq!(capped_delete.len(), 1);
    assert_eq!(capped_delete[0], surplus_ids[0]);
}
