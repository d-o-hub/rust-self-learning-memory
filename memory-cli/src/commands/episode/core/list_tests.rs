//! Tests for memory-cli/src/commands/episode/core/list.rs.
use super::*;

#[tokio::test]
async fn semantic_list_requires_enabled_embeddings() {
    let memory = SelfLearningMemory::new();
    let err = list_episodes(
        None,
        10,
        None,
        Some("query".to_string()),
        None,
        None,
        EpisodeSortOrder::Newest,
        None,
        None,
        None,
        0,
        &memory,
        &Config::default(),
        OutputFormat::Json,
    )
    .await
    .expect_err("disabled embeddings must fail semantic list");
    assert!(err.to_string().contains("Embeddings are disabled"), "{err}");
}

async fn seed_episode(
    memory: &SelfLearningMemory,
    description: &str,
    domain: &str,
    tags: Vec<String>,
    start: chrono::DateTime<chrono::Utc>,
) -> uuid::Uuid {
    let mut episode = do_memory_core::Episode::new(
        description.to_string(),
        do_memory_core::types::TaskContext::default(),
        do_memory_core::types::TaskType::Testing,
    );
    episode.context.domain = domain.to_string();
    episode.context.tags = tags;
    episode.start_time = start;
    memory.update_episode_full(&episode).await.unwrap();
    episode.episode_id
}

#[tokio::test]
async fn list_finds_older_matching_domain_beyond_initial_window() {
    let memory = SelfLearningMemory::new();
    let base = chrono::Utc::now();

    // Recent nonmatches fill the initial window.
    for i in 0..25u32 {
        seed_episode(
            &memory,
            &format!("recent task {i}"),
            "default",
            vec![],
            base - chrono::Duration::minutes(i64::from(i)),
        )
        .await;
    }
    let old_match = seed_episode(
        &memory,
        "legacy migration task",
        "legacy",
        vec![],
        base - chrono::Duration::days(30),
    )
    .await;

    let list = prepare_list_results(
        None,
        None,
        None,
        None,
        None,
        EpisodeSortOrder::Oldest,
        Some("legacy".to_string()),
        None,
        None,
        0,
        1,
        &memory,
        &Config::default(),
    )
    .await
    .unwrap();

    assert_eq!(
        list.total_count, 1,
        "only the legacy-domain episode matches"
    );
    assert_eq!(list.filtered_count, 1);
    assert_eq!(list.episodes[0].episode_id, old_match.to_string());

    let json: serde_json::Value = serde_json::to_value(&list).unwrap();
    assert_eq!(
        json["episodes"][0]["episode_id"].as_str().unwrap(),
        old_match.to_string()
    );
}

#[tokio::test]
async fn list_equal_sort_keys_give_consistent_adjacent_pages() {
    let memory = SelfLearningMemory::new();
    let now = chrono::Utc::now();
    let a = seed_episode(&memory, "alpha", "default", vec![], now).await;
    let b = seed_episode(&memory, "beta", "default", vec![], now).await;

    let page1 = prepare_list_results(
        None,
        None,
        None,
        None,
        None,
        EpisodeSortOrder::Oldest,
        None,
        None,
        None,
        0,
        1,
        &memory,
        &Config::default(),
    )
    .await
    .unwrap();
    let page2 = prepare_list_results(
        None,
        None,
        None,
        None,
        None,
        EpisodeSortOrder::Oldest,
        None,
        None,
        None,
        1,
        1,
        &memory,
        &Config::default(),
    )
    .await
    .unwrap();

    assert_eq!(page1.filtered_count, 1);
    assert_eq!(page2.filtered_count, 1);
    let page1_id = &page1.episodes[0].episode_id;
    let page2_id = &page2.episodes[0].episode_id;
    assert_ne!(page1_id, page2_id, "adjacent pages must not overlap");
    let mut ids = vec![page1_id.as_str(), page2_id.as_str()];
    ids.sort_unstable();
    let mut expected = [a.to_string(), b.to_string()];
    expected.sort_unstable();
    assert_eq!(ids, expected.iter().map(String::as_str).collect::<Vec<_>>());
}

#[tokio::test]
async fn list_json_emits_ordered_ids_for_tag_filter() {
    let memory = SelfLearningMemory::new();
    let base = chrono::Utc::now();
    let older = seed_episode(
        &memory,
        "older tagged",
        "default",
        vec!["alpha".to_string()],
        base - chrono::Duration::days(3),
    )
    .await;
    let newer = seed_episode(
        &memory,
        "newer tagged",
        "default",
        vec!["alpha".to_string()],
        base,
    )
    .await;
    seed_episode(&memory, "untagged", "default", vec![], base).await;

    let list = prepare_list_results(
        None,
        None,
        None,
        None,
        None,
        EpisodeSortOrder::Oldest,
        None,
        Some("alpha".to_string()),
        None,
        0,
        10,
        &memory,
        &Config::default(),
    )
    .await
    .unwrap();

    assert_eq!(list.total_count, 2);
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

async fn seed_outcome_episode(
    memory: &SelfLearningMemory,
    description: &str,
    outcome: do_memory_core::TaskOutcome,
    start: chrono::DateTime<chrono::Utc>,
) -> uuid::Uuid {
    let mut episode = do_memory_core::Episode::new(
        description.to_string(),
        do_memory_core::types::TaskContext::default(),
        do_memory_core::types::TaskType::Testing,
    );
    episode.start_time = start;
    episode.outcome = Some(outcome);
    memory.update_episode_full(&episode).await.unwrap();
    episode.episode_id
}

#[tokio::test]
async fn outcome_filter_matches_by_variant_not_payload_text() {
    use do_memory_core::TaskOutcome as Core;

    let memory = SelfLearningMemory::new();
    let now = chrono::Utc::now();

    // Every payload mentions the *opposite* vocabulary on purpose.
    let success = seed_outcome_episode(
        &memory,
        "success whose verdict says failure",
        Core::Success {
            verdict: "failure was avoided".to_string(),
            artifacts: vec![],
        },
        now,
    )
    .await;
    let partial = seed_outcome_episode(
        &memory,
        "partial whose verdict says success",
        Core::PartialSuccess {
            verdict: "success so far".to_string(),
            completed: vec![],
            failed: vec![],
        },
        now,
    )
    .await;
    let failure = seed_outcome_episode(
        &memory,
        "failure whose reason says success",
        Core::Failure {
            reason: "never reached success".to_string(),
            error_details: None,
        },
        now,
    )
    .await;
    let abstained = seed_outcome_episode(
        &memory,
        "abstained mentioning success and failure",
        Core::Abstained {
            reason: "success unlikely, failure certain".to_string(),
            stopped_at_step: 3,
            infeasibility_signals: vec![],
        },
        now,
    )
    .await;
    let unfinished = seed_episode(&memory, "no outcome yet", "default", vec![], now).await;

    for (requested, expected, label) in [
        (CliTaskOutcome::Success, success, "success"),
        (CliTaskOutcome::PartialSuccess, partial, "partial_success"),
        (CliTaskOutcome::Failure, failure, "failure"),
    ] {
        let list = prepare_list_results(
            None,
            None,
            None,
            None,
            None,
            EpisodeSortOrder::Oldest,
            None,
            None,
            Some(requested),
            0,
            10,
            &memory,
            &Config::default(),
        )
        .await
        .unwrap();

        assert_eq!(list.episodes.len(), 1, "filter {label} must match once");
        assert_eq!(
            list.episodes[0].episode_id,
            expected.to_string(),
            "filter {label}"
        );
        assert_eq!(list.total_count, 1, "filter {label} total");
        assert_eq!(list.applied_filters.outcome.as_deref(), Some(label));
        assert_ne!(expected, abstained, "filter {label} must exclude Abstained");
        assert_ne!(
            expected, unfinished,
            "filter {label} must exclude unfinished"
        );
    }
}

#[tokio::test]
async fn outcome_filter_counts_matches_before_the_limit() {
    use do_memory_core::TaskOutcome as Core;

    let memory = SelfLearningMemory::new();
    let base = chrono::Utc::now();
    let older = seed_outcome_episode(
        &memory,
        "older success",
        Core::Success {
            verdict: "done".to_string(),
            artifacts: vec![],
        },
        base - chrono::Duration::days(2),
    )
    .await;
    let newer = seed_outcome_episode(
        &memory,
        "newer success",
        Core::Success {
            verdict: "done too".to_string(),
            artifacts: vec![],
        },
        base,
    )
    .await;
    seed_outcome_episode(
        &memory,
        "a failure",
        Core::Failure {
            reason: "boom".to_string(),
            error_details: None,
        },
        base,
    )
    .await;

    let list = prepare_list_results(
        None,
        None,
        None,
        None,
        None,
        EpisodeSortOrder::Oldest,
        None,
        None,
        Some(CliTaskOutcome::Success),
        0,
        1,
        &memory,
        &Config::default(),
    )
    .await
    .unwrap();

    assert_eq!(list.total_count, 2, "total counts the matched population");
    assert_eq!(list.filtered_count, 1, "the limit only truncates");
    assert_eq!(list.episodes[0].episode_id, older.to_string());
    assert_ne!(list.episodes[0].episode_id, newer.to_string());
}

// ── Date-bound validation (issue #1428) ───────────────────────────────────

async fn list_with_bounds(
    memory: &SelfLearningMemory,
    since: Option<&str>,
    until: Option<&str>,
) -> anyhow::Result<EpisodeListFiltered> {
    prepare_list_results(
        None,
        None,
        None,
        since.map(str::to_string),
        until.map(str::to_string),
        EpisodeSortOrder::Oldest,
        None,
        None,
        None,
        0,
        100,
        memory,
        &Config::default(),
    )
    .await
}

#[tokio::test]
async fn malformed_since_names_the_flag_and_value() {
    let memory = SelfLearningMemory::new();

    let err = list_with_bounds(&memory, Some("not-a-date"), None)
        .await
        .expect_err("a malformed --since must fail");

    let text = err.to_string();
    assert!(text.contains("--since"), "got: {text}");
    assert!(text.contains("not-a-date"), "got: {text}");
    assert!(text.contains("RFC 3339"), "got: {text}");
}

#[tokio::test]
async fn malformed_until_names_the_flag_and_value() {
    let memory = SelfLearningMemory::new();

    let err = list_with_bounds(&memory, None, Some("31/01/2026"))
        .await
        .expect_err("a malformed --until must fail");

    let text = err.to_string();
    assert!(text.contains("--until"), "got: {text}");
    assert!(text.contains("31/01/2026"), "got: {text}");
}

#[tokio::test]
async fn reversed_range_is_an_error_not_an_empty_result() {
    let memory = SelfLearningMemory::new();

    let err = list_with_bounds(
        &memory,
        Some("2026-02-01T00:00:00Z"),
        Some("2026-01-01T00:00:00Z"),
    )
    .await
    .expect_err("a reversed range must fail");

    let text = err.to_string();
    assert!(text.contains("--since"), "got: {text}");
    assert!(text.contains("--until"), "got: {text}");
}

#[tokio::test]
async fn equivalent_rfc3339_spellings_select_the_same_episodes() {
    let memory = SelfLearningMemory::new();
    let instant = chrono::DateTime::parse_from_rfc3339("2026-01-31T12:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    let earlier = seed_episode(
        &memory,
        "before the bound",
        "default",
        vec![],
        instant - chrono::Duration::hours(1),
    )
    .await;
    let at_bound = seed_episode(&memory, "at the bound", "default", vec![], instant).await;
    assert_ne!(earlier, at_bound);

    let utc = list_with_bounds(&memory, Some("2026-01-31T12:00:00Z"), None)
        .await
        .unwrap();
    let offset = list_with_bounds(&memory, Some("2026-01-31T13:00:00+01:00"), None)
        .await
        .unwrap();

    assert_eq!(utc.total_count, 1, "only the episode at the bound matches");
    assert_eq!(
        utc.episodes
            .iter()
            .map(|e| &e.episode_id)
            .collect::<Vec<_>>(),
        offset
            .episodes
            .iter()
            .map(|e| &e.episode_id)
            .collect::<Vec<_>>()
    );
    assert_eq!(utc.episodes[0].episode_id, at_bound.to_string());
}

#[tokio::test]
async fn bounds_are_inclusive_and_omitted_sides_are_unbounded() {
    let memory = SelfLearningMemory::new();
    let instant = chrono::DateTime::parse_from_rfc3339("2026-01-31T12:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    let before = seed_episode(
        &memory,
        "an hour before",
        "default",
        vec![],
        instant - chrono::Duration::hours(1),
    )
    .await;
    let at_bound = seed_episode(&memory, "exactly on the bound", "default", vec![], instant).await;
    let after = seed_episode(
        &memory,
        "an hour after",
        "default",
        vec![],
        instant + chrono::Duration::hours(1),
    )
    .await;

    let both = list_with_bounds(
        &memory,
        Some("2026-01-31T12:00:00Z"),
        Some("2026-01-31T12:00:00Z"),
    )
    .await
    .unwrap();
    assert_eq!(both.total_count, 1, "both ends are inclusive");
    assert_eq!(both.episodes[0].episode_id, at_bound.to_string());

    let since_only = list_with_bounds(&memory, Some("2026-01-31T12:00:00Z"), None)
        .await
        .unwrap();
    let ids: Vec<&str> = since_only
        .episodes
        .iter()
        .map(|e| e.episode_id.as_str())
        .collect();
    assert_eq!(
        ids,
        vec![at_bound.to_string(), after.to_string()],
        "an omitted --until leaves the upper side unbounded"
    );
    assert_ne!(at_bound.to_string(), before.to_string());
    assert_ne!(after.to_string(), before.to_string());
}

/// Seed an episode whose user-managed tags are separate from its context tags.
async fn seed_user_tagged_episode(
    memory: &SelfLearningMemory,
    description: &str,
    context_tags: Vec<String>,
    user_tags: Vec<String>,
    start: chrono::DateTime<chrono::Utc>,
) -> uuid::Uuid {
    let mut episode = do_memory_core::Episode::new(
        description.to_string(),
        do_memory_core::types::TaskContext::default(),
        do_memory_core::types::TaskType::Testing,
    );
    episode.context.tags = context_tags;
    episode.tags = user_tags;
    episode.start_time = start;
    memory.update_episode_full(&episode).await.unwrap();
    episode.episode_id
}

#[tokio::test]
async fn tag_filter_finds_user_managed_tags_and_keeps_context_tags() {
    let memory = SelfLearningMemory::new();
    let base = chrono::Utc::now();
    let managed = seed_user_tagged_episode(
        &memory,
        "tag added by episode update",
        vec![],
        vec!["review".to_string()],
        base - chrono::Duration::minutes(3),
    )
    .await;
    let context_only = seed_user_tagged_episode(
        &memory,
        "tag written into context",
        vec!["review".to_string()],
        vec![],
        base - chrono::Duration::minutes(2),
    )
    .await;
    seed_user_tagged_episode(
        &memory,
        "tag in both collections",
        vec!["review".to_string()],
        vec!["review".to_string()],
        base - chrono::Duration::minutes(1),
    )
    .await;
    seed_user_tagged_episode(
        &memory,
        "untagged",
        vec!["other".to_string()],
        vec!["other".to_string()],
        base,
    )
    .await;

    let list = prepare_list_results(
        None,
        None,
        None,
        None,
        None,
        EpisodeSortOrder::Oldest,
        None,
        Some("review".to_string()),
        None,
        0,
        10,
        &memory,
        &Config::default(),
    )
    .await
    .unwrap();

    let ids: Vec<&str> = list
        .episodes
        .iter()
        .map(|episode| episode.episode_id.as_str())
        .collect();
    assert_eq!(list.total_count, 3, "each matching episode once");
    assert_eq!(ids.len(), 3, "a tag in both collections is not duplicated");
    assert_eq!(
        &ids[..2],
        &[managed.to_string(), context_only.to_string()],
        "user-managed and context matches both lead the oldest-first list"
    );
}
