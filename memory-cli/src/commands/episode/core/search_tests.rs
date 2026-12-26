//! Tests for memory-cli/src/commands/episode/core/search.rs.
use super::*;
use crate::output::Output;
use do_memory_core::types::TaskContext;

fn default_config() -> Config {
    Config::default()
}

#[tokio::test]
async fn keyword_search_applies_filters_and_success_sort() {
    let memory = SelfLearningMemory::new();
    memory
        .start_episode(
            "Deploy authentication service".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;

    search_episodes(
        "authentication".to_string(),
        10,
        false,
        true,
        0.8,
        false,
        Some(vec!["description".to_string()]),
        SearchSortOrder::Success,
        None,
        Some("testing".to_string()),
        &memory,
        &default_config(),
        OutputFormat::Json,
    )
    .await
    .expect("keyword search succeeds");
}

#[tokio::test]
async fn search_rejects_unknown_task_type() {
    let memory = SelfLearningMemory::new();
    let err = search_episodes(
        "query".to_string(),
        10,
        false,
        false,
        0.8,
        false,
        None,
        SearchSortOrder::Relevance,
        None,
        Some("bogus".to_string()),
        &memory,
        &default_config(),
        OutputFormat::Json,
    )
    .await
    .expect_err("unknown task type must fail");
    assert!(err.to_string().contains("Unknown task type"), "{err}");
}

#[tokio::test]
async fn search_rejects_invalid_regex() {
    let memory = SelfLearningMemory::new();
    let err = search_episodes(
        "[".to_string(),
        10,
        false,
        false,
        0.8,
        true,
        None,
        SearchSortOrder::Relevance,
        None,
        None,
        &memory,
        &default_config(),
        OutputFormat::Json,
    )
    .await
    .expect_err("invalid regex must fail");
    assert!(err.to_string().contains("Invalid regex"), "{err}");
}

#[tokio::test]
async fn semantic_search_requires_enabled_embeddings() {
    let memory = SelfLearningMemory::new();
    let err = search_episodes(
        "query".to_string(),
        10,
        true,
        false,
        0.8,
        false,
        None,
        SearchSortOrder::Relevance,
        None,
        None,
        &memory,
        &default_config(),
        OutputFormat::Json,
    )
    .await
    .expect_err("disabled embeddings must fail semantic search");
    assert!(err.to_string().contains("Embeddings are disabled"), "{err}");
}

#[tokio::test]
async fn semantic_search_rejects_unknown_provider() {
    let memory = SelfLearningMemory::new();
    let mut config = default_config();
    config.embeddings.enabled = true;
    config.embeddings.provider = "bogus".to_string();

    let err = search_episodes(
        "query".to_string(),
        10,
        true,
        false,
        0.8,
        false,
        None,
        SearchSortOrder::Relevance,
        None,
        None,
        &memory,
        &config,
        OutputFormat::Json,
    )
    .await
    .expect_err("unknown provider must fail");
    assert!(err.to_string().contains("Unknown provider"), "{err}");
}

async fn seed_episode(
    memory: &SelfLearningMemory,
    description: &str,
    start: chrono::DateTime<chrono::Utc>,
    end: Option<chrono::DateTime<chrono::Utc>>,
    outcome: TaskOutcome,
) -> uuid::Uuid {
    let mut episode = Episode::new(
        description.to_string(),
        TaskContext::default(),
        TaskType::Testing,
    );
    episode.start_time = start;
    episode.end_time = end;
    episode.outcome = Some(outcome);
    memory.update_episode_full(&episode).await.unwrap();
    episode.episode_id
}

#[tokio::test]
async fn search_limit_one_is_prefix_of_limit_two_for_each_sort() {
    let memory = SelfLearningMemory::new();
    let base = chrono::Utc::now();

    // Fixture forcing different winners per ordering:
    // old+short+failed, young+long+success, middle+tied duration.
    let old_short = seed_episode(
        &memory,
        "review session alpha",
        base - chrono::Duration::days(40),
        Some(base - chrono::Duration::days(40) + chrono::Duration::seconds(10)),
        TaskOutcome::Failure {
            reason: "flaky".to_string(),
            error_details: None,
        },
    )
    .await;
    let young_long = seed_episode(
        &memory,
        "review session beta",
        base,
        Some(base + chrono::Duration::seconds(120)),
        TaskOutcome::Success {
            verdict: "ok".to_string(),
            artifacts: vec![],
        },
    )
    .await;
    let middle_tied = seed_episode(
        &memory,
        "review session gamma",
        base - chrono::Duration::days(1),
        Some(base - chrono::Duration::days(1) + chrono::Duration::seconds(120)),
        TaskOutcome::PartialSuccess {
            verdict: "partial".to_string(),
            completed: vec![],
            failed: vec![],
        },
    )
    .await;

    let config = default_config();
    let query = "review session".to_string();
    for sort in [
        SearchSortOrder::Oldest,
        SearchSortOrder::Duration,
        SearchSortOrder::Success,
    ] {
        let one = prepare_search_results(
            query.clone(),
            1,
            false,
            true,
            0.8,
            false,
            Some(vec!["description".to_string()]),
            sort,
            None,
            None,
            &memory,
            &config,
        )
        .await
        .unwrap();
        let two = prepare_search_results(
            query.clone(),
            2,
            false,
            true,
            0.8,
            false,
            Some(vec!["description".to_string()]),
            sort,
            None,
            None,
            &memory,
            &config,
        )
        .await
        .unwrap();

        assert_eq!(
            one.episodes.len(),
            1,
            "limit=1 must return exactly one result for {sort:?}"
        );
        assert_eq!(
            one.episodes[0].episode_id, two.episodes[0].episode_id,
            "limit=1 must be the first entry of limit=2 for {sort:?}"
        );
    }

    // Oldest winner is the old episode; duration and success winners are
    // the young long successful episode.
    let oldest = prepare_search_results(
        query.clone(),
        1,
        false,
        true,
        0.8,
        false,
        Some(vec!["description".to_string()]),
        SearchSortOrder::Oldest,
        None,
        None,
        &memory,
        &config,
    )
    .await
    .unwrap();
    assert_eq!(oldest.episodes[0].episode_id, old_short.to_string());

    for sort in [SearchSortOrder::Duration, SearchSortOrder::Success] {
        let winner = prepare_search_results(
            query.clone(),
            1,
            false,
            true,
            0.8,
            false,
            Some(vec!["description".to_string()]),
            sort,
            None,
            None,
            &memory,
            &config,
        )
        .await
        .unwrap();
        assert_eq!(
            winner.episodes[0].episode_id,
            young_long.to_string(),
            "{sort:?} must pick the young long successful episode"
        );
    }

    let all = prepare_search_results(
        query,
        3,
        false,
        true,
        0.8,
        false,
        Some(vec!["description".to_string()]),
        SearchSortOrder::Oldest,
        None,
        None,
        &memory,
        &config,
    )
    .await
    .unwrap();
    let ids: Vec<&str> = all.episodes.iter().map(|e| e.episode_id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            old_short.to_string().as_str(),
            middle_tied.to_string().as_str(),
            young_long.to_string().as_str(),
        ],
        "equal duration ties break deterministically by start time"
    );
}

#[tokio::test]
async fn search_json_emits_ordered_episode_ids() {
    let memory = SelfLearningMemory::new();
    let base = chrono::Utc::now();
    let older = seed_episode(
        &memory,
        "review session delta",
        base - chrono::Duration::days(2),
        None,
        TaskOutcome::Success {
            verdict: "ok".to_string(),
            artifacts: vec![],
        },
    )
    .await;
    let newer = seed_episode(
        &memory,
        "review session epsilon",
        base,
        None,
        TaskOutcome::Success {
            verdict: "ok".to_string(),
            artifacts: vec![],
        },
    )
    .await;

    let list = prepare_search_results(
        "review session".to_string(),
        10,
        false,
        true,
        0.8,
        false,
        Some(vec!["description".to_string()]),
        SearchSortOrder::Oldest,
        None,
        None,
        &memory,
        &default_config(),
    )
    .await
    .unwrap();

    let json: serde_json::Value = serde_json::to_value(&list).unwrap();
    let emitted: Vec<&str> = json["episodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["episode_id"].as_str().unwrap())
        .collect();
    assert_eq!(
        emitted,
        vec![older.to_string().as_str(), newer.to_string().as_str()]
    );
}

// ---------------------------------------------------------------------------
// Match totals vs the display limit (issue #1429)
// ---------------------------------------------------------------------------

async fn memory_with_descriptions(descriptions: &[&str]) -> SelfLearningMemory {
    let memory = SelfLearningMemory::new();
    for description in descriptions {
        memory
            .start_episode(
                (*description).to_string(),
                TaskContext::default(),
                TaskType::Testing,
            )
            .await;
    }
    memory
}

async fn prepare_limited(memory: &SelfLearningMemory, limit: usize) -> EpisodeList {
    prepare_search_results(
        "review".to_string(),
        limit,
        false,
        false,
        0.8,
        false,
        Some(vec!["description".to_string()]),
        SearchSortOrder::Newest,
        None,
        Some(TaskType::Testing),
        memory,
        &default_config(),
    )
    .await
    .expect("search pipeline succeeds")
}

#[tokio::test]
async fn search_reports_matched_total_when_the_limit_truncates() {
    let memory = memory_with_descriptions(&[
        "review the release notes",
        "review the coverage report",
        "review the incident timeline",
        "deploy the staging build",
    ])
    .await;

    let limited = prepare_limited(&memory, 1).await;
    assert_eq!(limited.episodes.len(), 1);
    assert_eq!(limited.total_count, 3);

    let widened = prepare_limited(&memory, 10).await;
    assert_eq!(widened.episodes.len(), 3);
    assert_eq!(widened.total_count, 3);
}

#[tokio::test]
async fn search_reports_zero_when_nothing_matches() {
    let memory = memory_with_descriptions(&["deploy the staging build"]).await;

    let results = prepare_limited(&memory, 10).await;
    assert_eq!(results.episodes.len(), 0);
    assert_eq!(results.total_count, 0);
}

#[tokio::test]
async fn search_human_output_separates_total_from_shown() {
    let memory = memory_with_descriptions(&[
        "review the release notes",
        "review the coverage report",
        "deploy the staging build",
    ])
    .await;

    let results = prepare_limited(&memory, 1).await;
    assert_eq!(results.total_count, 2);
    assert_eq!(results.episodes.len(), 1);

    let mut rendered = Vec::new();
    results.write_human(&mut rendered).expect("human output");
    let text = String::from_utf8(rendered).expect("utf-8");
    assert!(text.contains("2 episodes (showing 1)"), "rendered = {text}");
}

/// An episode whose description and start time are both controlled.
async fn seed_described(
    memory: &SelfLearningMemory,
    description: &str,
    start: chrono::DateTime<chrono::Utc>,
) -> uuid::Uuid {
    let mut episode = Episode::new(
        description.to_string(),
        TaskContext::default(),
        TaskType::Testing,
    );
    episode.start_time = start;
    memory.update_episode_full(&episode).await.unwrap();
    episode.episode_id
}

#[tokio::test]
async fn fuzzy_relevance_prefers_the_exact_match_over_the_newer_typo() {
    let memory = SelfLearningMemory::new();
    let base = chrono::Utc::now();
    let exact = seed_described(&memory, "postgres database migration", base).await;
    let typo = seed_described(
        &memory,
        "postgres databse migration",
        base + chrono::Duration::minutes(5),
    )
    .await;

    let relevance = prepare_search_results(
        "database".to_string(),
        1,
        false,
        true,
        0.8,
        false,
        Some(vec!["description".to_string()]),
        SearchSortOrder::Relevance,
        None,
        Some(TaskType::Testing),
        &memory,
        &default_config(),
    )
    .await
    .expect("relevance search");

    assert_eq!(relevance.total_count, 2, "both episodes match fuzzily");
    assert_eq!(relevance.episodes[0].episode_id, exact.to_string());

    let newest = prepare_search_results(
        "database".to_string(),
        1,
        false,
        true,
        0.8,
        false,
        Some(vec!["description".to_string()]),
        SearchSortOrder::Newest,
        None,
        Some(TaskType::Testing),
        &memory,
        &default_config(),
    )
    .await
    .expect("newest search");

    assert_eq!(
        newest.episodes[0].episode_id,
        typo.to_string(),
        "--sort newest keeps the date order"
    );
}

#[tokio::test]
async fn equal_relevance_scores_keep_a_stable_tie_break() {
    let memory = SelfLearningMemory::new();
    let base = chrono::Utc::now();
    let older = seed_described(&memory, "review the release notes", base).await;
    let newer = seed_described(
        &memory,
        "review the coverage report",
        base + chrono::Duration::minutes(1),
    )
    .await;

    let first = prepare_search_results(
        "review".to_string(),
        10,
        false,
        false,
        0.8,
        false,
        Some(vec!["description".to_string()]),
        SearchSortOrder::Relevance,
        None,
        Some(TaskType::Testing),
        &memory,
        &default_config(),
    )
    .await
    .expect("relevance search");
    let second = prepare_search_results(
        "review".to_string(),
        10,
        false,
        false,
        0.8,
        false,
        Some(vec!["description".to_string()]),
        SearchSortOrder::Relevance,
        None,
        Some(TaskType::Testing),
        &memory,
        &default_config(),
    )
    .await
    .expect("relevance search");

    let ids: Vec<&str> = first
        .episodes
        .iter()
        .map(|episode| episode.episode_id.as_str())
        .collect();
    assert_eq!(
        ids,
        vec![newer.to_string().as_str(), older.to_string().as_str()]
    );
    assert_eq!(ids.len(), second.episodes.len());
    assert_eq!(
        ids,
        second
            .episodes
            .iter()
            .map(|episode| episode.episode_id.as_str())
            .collect::<Vec<_>>()
    );
}
