//! Tests for exhaustive episode enumeration and deterministic pagination
//! (issue #1326) and list ordering tie-breakers (issue #1327).

use super::*;
use crate::EpisodeFilter;
use crate::apply_query_limit;
use crate::patterns::Pattern;
use crate::storage::{StorageBackend, StorageBackendCapabilities};
use crate::types::{TaskContext, TaskType};
use crate::{Heuristic, PatternId};
use async_trait::async_trait;
use chrono::DateTime;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Modification time of an episode, mirroring `sync::episode_revision_info`:
/// `modified_at` metadata (RFC3339 or epoch millis) else end/start time.
fn revision_time(episode: &Episode) -> DateTime<Utc> {
    if let Some(raw) = episode.metadata.get("modified_at") {
        if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
            return dt.with_timezone(&Utc);
        }
        if let Ok(ms) = raw.parse::<i64>() {
            if let Some(dt) = DateTime::from_timestamp_millis(ms) {
                return dt;
            }
        }
    }
    episode.end_time.unwrap_or(episode.start_time)
}

/// In-memory backend that answers keyset pagination like a watermark-capable
/// store: ascending by `(modified_at, episode_id)`.
struct FakeWatermarkBackend {
    episodes: std::sync::RwLock<Vec<Episode>>,
    keyset: bool,
    fail_after_pages: AtomicUsize,
    pages_served: AtomicUsize,
}

impl FakeWatermarkBackend {
    fn new() -> Self {
        Self {
            episodes: std::sync::RwLock::new(Vec::new()),
            keyset: true,
            fail_after_pages: AtomicUsize::new(usize::MAX),
            pages_served: AtomicUsize::new(0),
        }
    }

    fn without_keyset(mut self) -> Self {
        self.keyset = false;
        self
    }

    fn fail_after(&self, pages: usize) -> &Self {
        self.fail_after_pages.store(pages, Ordering::SeqCst);
        self
    }

    fn sorted_rows(&self) -> Vec<(DateTime<Utc>, Uuid, Episode)> {
        let mut rows: Vec<_> = self
            .episodes
            .read()
            .unwrap()
            .iter()
            .map(|e| (revision_time(e), e.episode_id, e.clone()))
            .collect();
        rows.sort_by_key(|(t, id, _)| (*t, *id));
        rows
    }
}

#[async_trait]
impl StorageBackend for FakeWatermarkBackend {
    async fn store_episode(&self, episode: &Episode) -> Result<()> {
        self.episodes.write().unwrap().push(episode.clone());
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
        since: DateTime<Utc>,
        limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        let effective = apply_query_limit(limit);
        let mut episodes: Vec<Episode> = self
            .episodes
            .read()
            .unwrap()
            .iter()
            .filter(|e| e.start_time >= since)
            .cloned()
            .collect();
        episodes.sort_by_key(|e| std::cmp::Reverse(e.start_time));
        episodes.truncate(effective);
        Ok(episodes)
    }

    async fn query_episodes_by_metadata(
        &self,
        _key: &str,
        _value: &str,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        Ok(Vec::new())
    }

    async fn query_episodes_modified_since_paged(
        &self,
        since: DateTime<Utc>,
        cursor: Option<(DateTime<Utc>, Uuid)>,
        limit: Option<usize>,
    ) -> Result<Vec<(Episode, DateTime<Utc>)>> {
        if !self.keyset {
            return Err(Error::capability_unavailable(
                "query_episodes_modified_since_paged",
            ));
        }
        let served = self.pages_served.fetch_add(1, Ordering::SeqCst) + 1;
        if served > self.fail_after_pages.load(Ordering::SeqCst) {
            return Err(Error::Storage("injected read failure".to_string()));
        }
        let effective = apply_query_limit(limit);
        let mut out: Vec<(Episode, DateTime<Utc>)> = self
            .sorted_rows()
            .into_iter()
            .filter(|(t, _, _)| *t >= since)
            .filter(|(t, id, _)| match cursor {
                Some((cursor_at, cursor_id)) => (*t, *id) > (cursor_at, cursor_id),
                None => true,
            })
            .map(|(t, _, episode)| (episode, t))
            .collect();
        out.truncate(effective);
        Ok(out)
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

    async fn get_embeddings_batch(&self, _ids: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        Ok(Vec::new())
    }
}

impl StorageBackendCapabilities for FakeWatermarkBackend {}

fn empty_fallback() -> tokio::sync::RwLock<HashMap<Uuid, Arc<Episode>>> {
    tokio::sync::RwLock::new(HashMap::new())
}

#[tokio::test]
async fn scan_sees_every_stored_episode_across_pages() {
    let backend = Arc::new(FakeWatermarkBackend::new());
    let now = Utc::now();

    // 1,001 episodes sharing one timestamp so equal-timestamp rows straddle
    // the first page boundary.
    for i in 0..1001u32 {
        let mut episode = Episode::new(
            format!("recent {i}"),
            TaskContext::default(),
            TaskType::Testing,
        );
        episode.start_time = now;
        backend.store_episode(&episode).await.unwrap();
    }

    // One old episode that sorts outside the first page.
    let mut old = Episode::new(
        "old 2020".to_string(),
        TaskContext::default(),
        TaskType::Testing,
    );
    old.start_time = DateTime::from_timestamp(1_577_836_800, 0).unwrap();
    let old_id = old.episode_id;
    backend.store_episode(&old).await.unwrap();

    let fallback = empty_fallback();
    let backend_dyn: Arc<dyn StorageBackend> = backend;
    let all = get_all_episodes(&fallback, Some(&backend_dyn), None)
        .await
        .unwrap();

    assert_eq!(all.len(), 1002, "every stored episode must be enumerated");
    assert!(
        all.iter().any(|e| e.episode_id == old_id),
        "episode beyond the first page must be found"
    );
    let ids: std::collections::HashSet<_> = all.iter().map(|e| e.episode_id).collect();
    assert_eq!(
        ids.len(),
        1002,
        "no duplicate or skipped IDs across equal-timestamp page boundaries"
    );
}

#[tokio::test]
async fn scan_keeps_winner_selection_for_duplicate_ids_across_tiers() {
    let cache = Arc::new(FakeWatermarkBackend::new());
    let turso = Arc::new(FakeWatermarkBackend::new());
    let context = TaskContext::default();

    let mut stale = Episode::new(
        "stale cache".to_string(),
        context.clone(),
        TaskType::Testing,
    );
    let stale_time = Utc::now() - chrono::Duration::minutes(5);
    stale.start_time = stale_time;
    stale
        .metadata
        .insert("modified_at".to_string(), stale_time.to_rfc3339());
    cache.store_episode(&stale).await.unwrap();

    let mut fresh = Episode::new("fresh turso".to_string(), context, TaskType::Testing);
    fresh.episode_id = stale.episode_id;
    let fresh_time = Utc::now();
    fresh.start_time = fresh_time;
    fresh
        .metadata
        .insert("modified_at".to_string(), fresh_time.to_rfc3339());
    turso.store_episode(&fresh).await.unwrap();

    let fallback = empty_fallback();
    let cache_dyn: Arc<dyn StorageBackend> = cache;
    let turso_dyn: Arc<dyn StorageBackend> = turso;
    let all = get_all_episodes(&fallback, Some(&cache_dyn), Some(&turso_dyn))
        .await
        .unwrap();

    assert_eq!(all.len(), 1, "duplicate IDs must collapse to one winner");
    assert_eq!(all[0].task_description, "fresh turso");
}

#[tokio::test]
async fn injected_read_failure_propagates_instead_of_empty_result() {
    let backend = Arc::new(FakeWatermarkBackend::new());
    for i in 0..2000u32 {
        let episode = Episode::new(format!("ep {i}"), TaskContext::default(), TaskType::Testing);
        backend.store_episode(&episode).await.unwrap();
    }
    backend.fail_after(1); // first page succeeds, second fails

    let fallback = empty_fallback();
    let backend_dyn: Arc<dyn StorageBackend> = backend;
    let err = get_all_episodes(&fallback, Some(&backend_dyn), None)
        .await
        .unwrap_err();
    assert!(
        matches!(err, Error::Storage(_)),
        "read failure must propagate, got {err}"
    );
}

#[tokio::test]
async fn backend_without_keyset_paging_falls_back_to_legacy_page() {
    let backend = Arc::new(FakeWatermarkBackend::new().without_keyset());
    for i in 0..1500u32 {
        let episode = Episode::new(format!("ep {i}"), TaskContext::default(), TaskType::Testing);
        backend.store_episode(&episode).await.unwrap();
    }

    let fallback = empty_fallback();
    let backend_dyn: Arc<dyn StorageBackend> = backend;
    let all = get_all_episodes(&fallback, Some(&backend_dyn), None)
        .await
        .unwrap();
    assert_eq!(
        all.len(),
        crate::MAX_QUERY_LIMIT,
        "legacy fallback returns one bounded page"
    );
}

#[tokio::test]
async fn filtered_list_limit_one_is_prefix_of_limit_two() {
    let backend = Arc::new(FakeWatermarkBackend::new());
    let now = Utc::now();

    let mut alpha = Episode::new(
        "alpha".to_string(),
        TaskContext::default(),
        TaskType::Testing,
    );
    alpha.start_time = now;
    let mut beta = Episode::new(
        "beta".to_string(),
        TaskContext::default(),
        TaskType::Testing,
    );
    beta.start_time = now; // equal sort key
    backend.store_episode(&alpha).await.unwrap();
    backend.store_episode(&beta).await.unwrap();

    let fallback = empty_fallback();
    let backend_dyn: Arc<dyn StorageBackend> = backend;
    let filter = EpisodeFilter::builder().build();
    let one = list_episodes_filtered(
        &fallback,
        Some(&backend_dyn),
        None,
        filter.clone(),
        Some(1),
        None,
    )
    .await
    .unwrap();
    let two = list_episodes_filtered(&fallback, Some(&backend_dyn), None, filter, Some(2), None)
        .await
        .unwrap();

    assert_eq!(one.len(), 1);
    assert_eq!(two.len(), 2);
    assert_eq!(
        one[0].episode_id, two[0].episode_id,
        "limit=1 must return the first entry of limit=2"
    );
    assert_ne!(two[0].episode_id, two[1].episode_id);
}
