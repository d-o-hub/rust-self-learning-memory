//! Tests for exhaustive episode scans (issue #1446).

use super::get_all_episodes;
use crate::episode::Episode;
use crate::memory::write_stub::{RecordingBackend, StubOp};
use crate::storage::StorageBackend;
use crate::types::{TaskContext, TaskType};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::sync::RwLock;
use uuid::Uuid;

fn episode(description: &str) -> Episode {
    Episode::new(
        description.to_string(),
        TaskContext::default(),
        TaskType::Testing,
    )
}

fn fallback() -> RwLock<HashMap<Uuid, Arc<Episode>>> {
    RwLock::new(HashMap::new())
}

#[tokio::test]
async fn an_aliased_store_reports_one_scan_and_one_page_free_read() {
    let episodes: Vec<Episode> = (0..1_005).map(|i| episode(&format!("task {i}"))).collect();
    let store = Arc::new(RecordingBackend::with_episodes(episodes));

    let all = get_all_episodes(
        &fallback(),
        Some(&(store.clone() as Arc<dyn StorageBackend>)),
        Some(&(store.clone() as Arc<dyn StorageBackend>)),
    )
    .await
    .expect("scan succeeds");

    assert_eq!(all.len(), 1_005);
    assert_eq!(
        store.scan_calls.load(Ordering::SeqCst),
        1,
        "one backend scan for an aliased store"
    );
    assert_eq!(
        store.page_calls.load(Ordering::SeqCst),
        0,
        "the single-pass read needs no pages"
    );
}

#[tokio::test]
async fn distinct_tiers_are_both_scanned() {
    let cache = Arc::new(RecordingBackend::with_episodes(vec![episode("cache row")]));
    let durable = Arc::new(RecordingBackend::with_episodes(vec![episode(
        "durable row",
    )]));

    let all = get_all_episodes(
        &fallback(),
        Some(&(cache.clone() as Arc<dyn StorageBackend>)),
        Some(&(durable.clone() as Arc<dyn StorageBackend>)),
    )
    .await
    .expect("scan succeeds");

    assert_eq!(all.len(), 2, "records from both tiers are returned");
    assert_eq!(cache.scan_calls.load(Ordering::SeqCst), 1);
    assert_eq!(durable.scan_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_backend_without_a_single_pass_read_uses_pages() {
    let store: Arc<dyn StorageBackend> = Arc::new(RecordingBackend::paged_only(vec![
        episode("one"),
        episode("two"),
    ]));

    let all = get_all_episodes(&fallback(), Some(&store), None)
        .await
        .expect("paged fallback succeeds");

    assert_eq!(all.len(), 2);
}

#[tokio::test]
async fn a_failed_scan_is_an_error_not_a_partial_result() {
    let store = Arc::new(RecordingBackend::with_episodes(vec![episode("one")]));
    store.refuse(StubOp::Scan);

    let error = get_all_episodes(&fallback(), Some(&(store as Arc<dyn StorageBackend>)), None)
        .await
        .expect_err("a failed read must not degrade to a partial result");

    assert!(error.to_string().contains("scan failed"), "{error}");
}
