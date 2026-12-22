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
