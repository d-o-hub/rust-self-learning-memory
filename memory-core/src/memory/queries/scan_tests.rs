//! Tests for exhaustive episode scans (issue #1446).

use super::get_all_episodes;
use crate::Error;
use crate::Result;
use crate::episode::{Episode, PatternId};
use crate::patterns::{Heuristic, Pattern};
use crate::storage::{StorageBackend, StorageBackendCapabilities};
use crate::types::{TaskContext, TaskType};
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::RwLock;
use uuid::Uuid;

fn episode(description: &str) -> Episode {
    Episode::new(
        description.to_string(),
        TaskContext::default(),
        TaskType::Testing,
    )
}

/// A backend that counts scans and pages and answers from a fixed store.
struct CountingStore {
    episodes: Vec<Episode>,
    /// `None` means "cannot read the store in one pass".
    single_pass: bool,
    scan_calls: AtomicUsize,
    page_calls: AtomicUsize,
    page_size: usize,
    fail_scan: bool,
}

impl CountingStore {
    fn new(episodes: Vec<Episode>) -> Self {
        Self {
            episodes,
            single_pass: true,
            scan_calls: AtomicUsize::new(0),
            page_calls: AtomicUsize::new(0),
            page_size: 2,
            fail_scan: false,
        }
    }

    fn paged_only(episodes: Vec<Episode>) -> Self {
        Self {
            single_pass: false,
            ..Self::new(episodes)
        }
    }
}

#[async_trait]
impl StorageBackendCapabilities for CountingStore {}

#[async_trait]
impl StorageBackend for CountingStore {
    async fn store_episode(&self, _episode: &Episode) -> Result<()> {
        Ok(())
    }

    async fn get_episode(&self, _id: Uuid) -> Result<Option<Episode>> {
        Ok(None)
    }

    async fn delete_episode(&self, _id: Uuid) -> Result<()> {
        Ok(())
    }

    async fn store_pattern(&self, _pattern: &Pattern) -> Result<()> {
        Ok(())
    }

    async fn get_pattern(&self, _id: PatternId) -> Result<Option<Pattern>> {
        Ok(None)
    }

    async fn store_heuristic(&self, _heuristic: &Heuristic) -> Result<()> {
        Ok(())
    }

    async fn get_heuristic(&self, _id: Uuid) -> Result<Option<Heuristic>> {
        Ok(None)
    }

    async fn query_episodes_since(
        &self,
        _since: chrono::DateTime<chrono::Utc>,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        Ok(self.episodes.clone())
    }

    async fn query_episodes_by_metadata(
        &self,
        _key: &str,
        _value: &str,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        Ok(vec![])
    }

    async fn scan_all_episodes(&self) -> Result<Vec<Episode>> {
        if self.fail_scan {
            return Err(Error::Storage("scan failed".to_string()));
        }
        if !self.single_pass {
            return Err(Error::capability_unavailable("scan_all_episodes"));
        }
        self.scan_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.episodes.clone())
    }

    async fn query_episodes_modified_since_paged(
        &self,
        _since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<(Episode, chrono::DateTime<chrono::Utc>)>> {
        self.page_calls.fetch_add(1, Ordering::SeqCst);
        let page_limit = limit.unwrap_or(self.page_size).min(self.page_size);
        let start = cursor.as_ref().map_or(0, |(_, id)| {
            self.episodes
                .iter()
                .position(|episode| episode.episode_id == *id)
                .map_or(0, |index| index + 1)
        });
        Ok(self
            .episodes
            .iter()
            .skip(start)
            .take(page_limit)
            .map(|episode| {
                (
                    episode.clone(),
                    episode.end_time.unwrap_or_else(|| episode.start_time),
                )
            })
            .collect())
    }

    async fn store_embedding(&self, _id: &str, _embedding: Vec<f32>) -> Result<()> {
        Ok(())
    }

    async fn get_embedding(&self, _id: &str) -> Result<Option<Vec<f32>>> {
        Ok(None)
    }

    async fn delete_embedding(&self, _id: &str) -> Result<bool> {
        Ok(false)
    }

    async fn store_embeddings_batch(&self, _embeddings: Vec<(String, Vec<f32>)>) -> Result<()> {
        Ok(())
    }

    async fn get_embeddings_batch(&self, ids: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        Ok(vec![None; ids.len()])
    }
}

fn fallback() -> RwLock<HashMap<Uuid, Arc<Episode>>> {
    RwLock::new(HashMap::new())
}

#[tokio::test]
async fn an_aliased_store_reports_one_scan_and_one_page_free_read() {
    let episodes: Vec<Episode> = (0..1_005).map(|i| episode(&format!("task {i}"))).collect();
    let store = Arc::new(CountingStore::new(episodes));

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
    let cache = Arc::new(CountingStore::new(vec![episode("cache row")]));
    let durable = Arc::new(CountingStore::new(vec![episode("durable row")]));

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
    let store: Arc<dyn StorageBackend> = Arc::new(CountingStore::paged_only(vec![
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
    let store = Arc::new(CountingStore {
        fail_scan: true,
        ..CountingStore::new(vec![episode("one")])
    });

    let error = get_all_episodes(&fallback(), Some(&(store as Arc<dyn StorageBackend>)), None)
        .await
        .expect_err("a failed read must not degrade to a partial result");

    assert!(error.to_string().contains("scan failed"), "{error}");
}
