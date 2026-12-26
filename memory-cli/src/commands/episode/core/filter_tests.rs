//! Dry-run and real-path coverage for saved episode filters (issue #1414).

use super::{
    delete_filter_file, filter_file_path, preview_filter_delete, preview_filter_save, save_filter,
};
use crate::commands::episode::core::types::SavedFilter;

fn sample_filter(name: &str) -> SavedFilter {
    SavedFilter {
        name: name.to_string(),
        task_type: Some("coding".to_string()),
        status: None,
        since: None,
        until: None,
        domain: None,
        tags: None,
        outcome: None,
        limit: Some(10),
        created_at: "2026-12-22T00:00:00Z".to_string(),
    }
}

#[test]
fn preview_save_creates_no_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let filters = dir.path().join("filters");
    let filter = sample_filter("review");

    let path = preview_filter_save(&filters, &filter);

    assert_eq!(path, filters.join("review.json"));
    assert!(
        !filters.exists(),
        "dry run must not create the filters directory"
    );
}

#[test]
fn preview_save_leaves_existing_bytes_unchanged() {
    let dir = tempfile::tempdir().expect("tempdir");
    let filters = dir.path().join("filters");
    std::fs::create_dir_all(&filters).expect("create filters dir");
    let path = filter_file_path(&filters, "review");
    let original = b"{\"name\":\"review\"}";
    std::fs::write(&path, original).expect("seed filter file");

    let reported = preview_filter_save(&filters, &sample_filter("review"));

    assert_eq!(reported, path);
    assert_eq!(std::fs::read(&path).expect("read back"), original);
}

#[test]
fn preview_delete_keeps_the_file_in_place() {
    let dir = tempfile::tempdir().expect("tempdir");
    let filters = dir.path().join("filters");
    std::fs::create_dir_all(&filters).expect("create filters dir");
    let path = filter_file_path(&filters, "review");
    std::fs::write(&path, b"{}").expect("seed filter file");

    let reported = preview_filter_delete(&filters, "review");

    assert_eq!(reported, path);
    assert!(path.exists(), "dry run must leave the filter file in place");
}

#[test]
fn preview_delete_of_an_absent_filter_is_not_an_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let filters = dir.path().join("filters");

    let reported = preview_filter_delete(&filters, "review");

    assert_eq!(reported, filters.join("review.json"));
    assert!(!filters.exists());
}

#[test]
fn real_save_and_delete_still_mutate_the_filesystem() {
    let dir = tempfile::tempdir().expect("tempdir");
    let filters = dir.path().join("filters");
    let filter = sample_filter("review");

    save_filter(&filters, &filter).expect("save filter");
    let path = filter_file_path(&filters, "review");
    assert!(path.exists(), "real save must write the filter file");
    let stored: SavedFilter =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("read stored filter"))
            .expect("stored filter is valid json");
    assert_eq!(stored.name, "review");

    delete_filter_file(&filters, "review").expect("delete filter");
    assert!(!path.exists(), "real delete must remove the filter file");
}

/// An episode seeded directly into the in-memory store.
async fn seed(
    memory: &do_memory_core::SelfLearningMemory,
    description: &str,
    completed: bool,
) -> uuid::Uuid {
    let mut episode = do_memory_core::Episode::new(
        description.to_string(),
        do_memory_core::types::TaskContext::default(),
        do_memory_core::types::TaskType::Testing,
    );
    if completed {
        episode.complete(do_memory_core::TaskOutcome::Success {
            verdict: "done".to_string(),
            artifacts: vec![],
        });
    }
    memory.update_episode_full(&episode).await.unwrap();
    episode.episode_id
}

fn saved_filter(status: Option<&str>, outcome: Option<&str>, limit: Option<usize>) -> SavedFilter {
    SavedFilter {
        name: "review".to_string(),
        task_type: None,
        status: status.map(str::to_string),
        since: None,
        until: None,
        domain: None,
        tags: None,
        outcome: outcome.map(str::to_string),
        limit,
        created_at: "2026-12-22T00:00:00Z".to_string(),
    }
}

#[tokio::test]
async fn apply_runs_the_saved_filter_instead_of_printing_a_command() {
    let memory = do_memory_core::SelfLearningMemory::new();
    let in_progress = seed(&memory, "open task", false).await;
    let completed = seed(&memory, "finished task", true).await;

    let all = super::saved_filter_results(
        &saved_filter(None, None, None),
        None,
        None,
        &memory,
        &crate::config::Config::default(),
    )
    .await
    .expect("apply runs");
    assert_eq!(all.total_count, 2);
    assert_eq!(all.filtered_count, 2);

    let open = super::saved_filter_results(
        &saved_filter(Some("InProgress"), None, None),
        None,
        None,
        &memory,
        &crate::config::Config::default(),
    )
    .await
    .expect("status decodes");
    let ids: Vec<&str> = open
        .episodes
        .iter()
        .map(|episode| episode.episode_id.as_str())
        .collect();
    assert_eq!(ids, vec![in_progress.to_string().as_str()]);

    let finished = super::saved_filter_results(
        &saved_filter(Some("Completed"), Some("Success"), None),
        None,
        None,
        &memory,
        &crate::config::Config::default(),
    )
    .await
    .expect("outcome decodes");
    assert_eq!(finished.total_count, 1);
    assert_eq!(finished.episodes[0].episode_id, completed.to_string());
}

#[tokio::test]
async fn apply_honors_offset_and_overrides_the_saved_limit() {
    let memory = do_memory_core::SelfLearningMemory::new();
    let first = seed(&memory, "first task", false).await;
    let second = seed(&memory, "second task", false).await;

    let saved = saved_filter(None, None, Some(10));
    let page = super::saved_filter_results(
        &saved,
        Some(1),
        Some(1),
        &memory,
        &crate::config::Config::default(),
    )
    .await
    .expect("apply runs");

    assert_eq!(page.applied_filters.limit, 1, "explicit --limit wins");
    assert_eq!(page.applied_filters.offset, 1);
    assert_eq!(page.total_count, 2, "the total counts the whole match set");
    assert_eq!(page.filtered_count, 1);
    let listed = [first.to_string(), second.to_string()];
    assert!(listed.contains(&page.episodes[0].episode_id));

    let default_limit = super::saved_filter_results(
        &saved_filter(None, None, None),
        None,
        None,
        &memory,
        &crate::config::Config::default(),
    )
    .await
    .expect("apply runs");
    assert_eq!(default_limit.applied_filters.limit, 10);
}

#[tokio::test]
async fn apply_rejects_a_stored_value_that_does_not_decode() {
    let memory = do_memory_core::SelfLearningMemory::new();

    let err = super::saved_filter_results(
        &saved_filter(Some("NotAStatus"), None, None),
        None,
        None,
        &memory,
        &crate::config::Config::default(),
    )
    .await
    .expect_err("an undecodable status is an error, not an unfiltered success");
    assert!(err.to_string().contains("NotAStatus"), "{err}");

    let err = super::saved_filter_results(
        &saved_filter(None, Some("Partial"), None),
        None,
        None,
        &memory,
        &crate::config::Config::default(),
    )
    .await
    .expect_err("an undecodable outcome is an error");
    assert!(err.to_string().contains("Partial"), "{err}");
}

#[tokio::test]
async fn apply_of_an_empty_match_reports_zero_counts() {
    let memory = do_memory_core::SelfLearningMemory::new();

    let empty = super::saved_filter_results(
        &saved_filter(Some("completed"), None, None),
        None,
        None,
        &memory,
        &crate::config::Config::default(),
    )
    .await
    .expect("apply runs");

    assert_eq!(empty.total_count, 0);
    assert_eq!(empty.filtered_count, 0);
    assert!(empty.episodes.is_empty());
}
