//! Tests for the filters module

use super::*;
use crate::Episode;
use crate::search::{SearchField, SearchMode};
use crate::types::TaskOutcome;
use crate::types::TaskType;
use crate::types::{ComplexityLevel, RewardScore, TaskContext};

fn create_test_episode(
    task_type: TaskType,
    domain: &str,
    tags: Vec<String>,
    completed: bool,
    success: bool,
    reward: Option<f32>,
) -> Episode {
    let mut episode = Episode::new(
        "Test task".to_string(),
        TaskContext {
            language: None,
            framework: None,
            complexity: ComplexityLevel::Moderate,
            domain: domain.to_string(),
            tags,
        },
        task_type,
    );

    if completed {
        let outcome = if success {
            TaskOutcome::Success {
                verdict: "Success".to_string(),
                artifacts: vec![],
            }
        } else {
            TaskOutcome::Failure {
                reason: "Failed".to_string(),
                error_details: None,
            }
        };
        episode.complete(outcome);
    }

    if let Some(r) = reward {
        episode.reward = Some(RewardScore {
            total: r,
            base: 1.0,
            efficiency: 1.0,
            complexity_bonus: 1.0,
            quality_multiplier: 1.0,
            learning_bonus: 0.0,
            abstention_score: 0.0,
            raw_reward: 0.0,
            normalized_reward: 0.0,
            decayed_reward: 0.0,
            effective_reward: 0.0,
        });
    }

    episode
}

#[test]
fn test_filter_by_tags_any() {
    let ep1 = create_test_episode(
        TaskType::CodeGeneration,
        "web",
        vec!["async".to_string(), "http".to_string()],
        true,
        true,
        None,
    );

    let ep2 = create_test_episode(
        TaskType::Debugging,
        "web",
        vec!["sync".to_string()],
        true,
        true,
        None,
    );

    let filter = EpisodeFilter::builder()
        .with_any_tags(vec!["async".to_string()])
        .build();

    assert!(filter.matches(&ep1));
    assert!(!filter.matches(&ep2));
}

#[test]
fn test_filter_by_tags_all() {
    let ep1 = create_test_episode(
        TaskType::CodeGeneration,
        "web",
        vec!["async".to_string(), "http".to_string()],
        true,
        true,
        None,
    );

    let ep2 = create_test_episode(
        TaskType::Debugging,
        "web",
        vec!["async".to_string()],
        true,
        true,
        None,
    );

    let filter = EpisodeFilter::builder()
        .with_all_tags(vec!["async".to_string(), "http".to_string()])
        .build();

    assert!(filter.matches(&ep1));
    assert!(!filter.matches(&ep2));
}

#[test]
fn test_filter_by_task_type() {
    let ep1 = create_test_episode(TaskType::CodeGeneration, "web", vec![], true, true, None);

    let ep2 = create_test_episode(TaskType::Debugging, "web", vec![], true, true, None);

    let filter = EpisodeFilter::builder()
        .task_types(vec![TaskType::CodeGeneration])
        .build();

    assert!(filter.matches(&ep1));
    assert!(!filter.matches(&ep2));
}

#[test]
fn test_filter_by_completion() {
    let ep_complete =
        create_test_episode(TaskType::CodeGeneration, "web", vec![], true, true, None);

    let ep_incomplete =
        create_test_episode(TaskType::CodeGeneration, "web", vec![], false, false, None);

    let filter = EpisodeFilter::builder().completed_only(true).build();

    assert!(filter.matches(&ep_complete));
    assert!(!filter.matches(&ep_incomplete));
}

#[test]
fn test_filter_by_success() {
    let ep_success = create_test_episode(TaskType::CodeGeneration, "web", vec![], true, true, None);

    let ep_failure =
        create_test_episode(TaskType::CodeGeneration, "web", vec![], true, false, None);

    let filter = EpisodeFilter::builder().success_only(true).build();

    assert!(filter.matches(&ep_success));
    assert!(!filter.matches(&ep_failure));
}

#[test]
fn test_filter_by_reward() {
    let ep_high = create_test_episode(
        TaskType::CodeGeneration,
        "web",
        vec![],
        true,
        true,
        Some(1.5),
    );

    let ep_low = create_test_episode(
        TaskType::CodeGeneration,
        "web",
        vec![],
        true,
        true,
        Some(0.5),
    );

    let filter = EpisodeFilter::builder().min_reward(1.0).build();

    assert!(filter.matches(&ep_high));
    assert!(!filter.matches(&ep_low));
}

#[test]
fn test_filter_combined() {
    let ep = create_test_episode(
        TaskType::CodeGeneration,
        "web-api",
        vec!["async".to_string(), "rest".to_string()],
        true,
        true,
        Some(1.5),
    );

    let filter = EpisodeFilter::builder()
        .task_types(vec![TaskType::CodeGeneration])
        .domains(vec!["web-api".to_string()])
        .with_any_tags(vec!["async".to_string()])
        .completed_only(true)
        .success_only(true)
        .min_reward(1.0)
        .build();

    assert!(filter.matches(&ep));
}

/// An episode carrying user-managed tags separately from its context tags.
fn episode_with_user_tags(context_tags: Vec<&str>, user_tags: Vec<&str>) -> Episode {
    let mut episode = create_test_episode(
        TaskType::Debugging,
        "web-api",
        context_tags.into_iter().map(str::to_string).collect(),
        true,
        true,
        Some(1.0),
    );
    episode.tags = user_tags.into_iter().map(str::to_string).collect();
    episode
}

#[test]
fn tag_filters_match_user_managed_tags() {
    let episode = episode_with_user_tags(vec![], vec!["review"]);
    let filter = EpisodeFilter::builder()
        .with_any_tags(vec!["review".to_string()])
        .build();

    assert!(filter.matches(&episode));

    let removed = episode_with_user_tags(vec![], vec![]);
    assert!(!filter.matches(&removed), "a removed tag must not match");
}

#[test]
fn context_tags_keep_matching_alongside_user_tags() {
    let episode = episode_with_user_tags(vec!["bug-fix"], vec!["review"]);

    assert!(
        EpisodeFilter::builder()
            .with_any_tags(vec!["bug-fix".to_string()])
            .build()
            .matches(&episode)
    );
    assert!(
        EpisodeFilter::builder()
            .with_all_tags(vec!["bug-fix".to_string(), "review".to_string()])
            .build()
            .matches(&episode),
        "all-tags must see both collections"
    );
}

#[test]
fn a_tag_in_both_collections_still_matches_once() {
    let episode = episode_with_user_tags(vec!["review"], vec!["review"]);
    let filter = EpisodeFilter::builder()
        .with_any_tags(vec!["review".to_string()])
        .build();

    assert_eq!(filter.count_matches(&[episode]), 1);
}

#[test]
fn tag_and_all_field_searches_see_user_managed_tags() {
    let episode = episode_with_user_tags(vec![], vec!["review"]);

    for fields in [vec![SearchField::Tags], vec![SearchField::All]] {
        let filter = EpisodeFilter::builder()
            .search_text("review".to_string())
            .search_fields(fields.clone())
            .build();
        assert!(filter.matches(&episode), "fields {fields:?}");
    }
}

#[test]
fn fuzzy_match_scores_rank_an_exact_hit_above_a_typo() {
    let exact = {
        let mut episode =
            create_test_episode(TaskType::Debugging, "web-api", vec![], true, true, None);
        episode.task_description = "postgres database migration".to_string();
        episode
    };
    let typo = {
        let mut episode =
            create_test_episode(TaskType::Debugging, "web-api", vec![], true, true, None);
        episode.task_description = "postgres databse migration".to_string();
        episode
    };
    let filter = EpisodeFilter::builder()
        .search_text("database".to_string())
        .search_mode(SearchMode::Fuzzy { threshold: 0.8 })
        .build();

    let exact_score = filter.match_score(&exact).expect("exact match scores");
    let typo_score = filter.match_score(&typo).expect("typo match scores");
    assert!(exact_score > typo_score, "{exact_score} > {typo_score}");
    assert!((exact_score - 1.0).abs() < 1e-9);
}

#[test]
fn match_score_is_absent_without_search_text() {
    let episode = episode_with_user_tags(vec!["review"], vec![]);
    let filter = EpisodeFilter::builder()
        .with_any_tags(vec!["review".to_string()])
        .build();

    assert_eq!(filter.match_score(&episode), None);
}
