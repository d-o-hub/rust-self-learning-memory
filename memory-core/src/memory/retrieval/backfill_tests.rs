//! Tests for cold-corpus backfill coalescing (issue #1448).

use super::BackfillFlights;
use crate::episode::{Episode, PatternId};
use crate::memory::SelfLearningMemory;
use crate::patterns::{Heuristic, Pattern};
use crate::storage::{StorageBackend, StorageBackendCapabilities};
use crate::types::TaskContext;
use crate::{MemoryConfig, Result};
use async_trait::async_trait;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Semaphore;
use uuid::Uuid;

fn key() -> super::BackfillKey {
    (0, Some(1), Some(2))
}

#[tokio::test]
async fn concurrent_identical_requests_share_one_leader() {
    let flights = Arc::new(BackfillFlights::default());
    let leader = flights
        .join_or_lead(key())
        .await
        .expect("first caller leads");

    let follower = {
        let flights = Arc::clone(&flights);
        tokio::spawn(async move { flights.join_or_lead(key()).await.is_none() })
    };
    tokio::task::yield_now().await;
    assert!(!follower.is_finished(), "the follower waits for the leader");

    leader.complete();

    assert!(
        follower.await.expect("follower task"),
        "the follower reports the shared flight instead of reading again"
    );
}

#[tokio::test]
async fn a_failed_leader_does_not_poison_the_next_request() {
    let flights = Arc::new(BackfillFlights::default());
    {
        let leader = flights
            .join_or_lead(key())
            .await
            .expect("first caller leads");
        drop(leader); // a failed or cancelled read, never completed
    }

    assert!(
        flights.join_or_lead(key()).await.is_some(),
        "the next caller takes the lead instead of trusting a failed flight"
    );
}

#[tokio::test]
async fn a_follower_retries_when_its_leader_is_dropped() {
    let flights = Arc::new(BackfillFlights::default());
    let leader = flights
        .join_or_lead(key())
        .await
        .expect("first caller leads");

    let follower = {
        let flights = Arc::clone(&flights);
        tokio::spawn(async move { flights.join_or_lead(key()).await.is_some() })
    };
    tokio::task::yield_now().await;
    assert!(!follower.is_finished());

    drop(leader);

    assert!(
        follower.await.expect("follower task"),
        "an unfinished flight must not be reported as a performed read"
    );
}

#[tokio::test]
async fn a_different_backend_identity_is_not_shared() {
    let flights = Arc::new(BackfillFlights::default());
    let _leader = flights
        .join_or_lead(key())
        .await
        .expect("first caller leads");

    let other = flights.join_or_lead((0, Some(1), Some(9))).await;

    assert!(
        other.is_some(),
        "a different durable backend is a different backfill"
    );
}

/// Counts episode reads and holds the first one until the test releases it.
struct GatedBackend {
    reads: AtomicUsize,
    entered: Arc<Semaphore>,
    release: Arc<Semaphore>,
}

impl GatedBackend {
    fn new() -> Self {
        Self {
            reads: AtomicUsize::new(0),
            entered: Arc::new(Semaphore::new(0)),
            release: Arc::new(Semaphore::new(0)),
        }
    }

    fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl StorageBackendCapabilities for GatedBackend {}

#[async_trait]
impl StorageBackend for GatedBackend {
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
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.entered.add_permits(1);
        let _permit = self
            .release
            .acquire()
            .await
            .expect("release permit available in tests");
        Ok(vec![])
    }

    async fn query_episodes_by_metadata(
        &self,
        _key: &str,
        _value: &str,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        Ok(vec![])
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn overlapping_cold_requests_read_a_tier_once() {
    let backend = Arc::new(GatedBackend::new());
    // Both slots alias one handle: the tier must still be read once.
    let memory = crate::memory::init::with_storage(
        MemoryConfig::default(),
        Arc::clone(&backend) as Arc<dyn StorageBackend>,
        Arc::clone(&backend) as Arc<dyn StorageBackend>,
    );

    let first = {
        let memory = memory.clone();
        tokio::spawn(async move {
            memory
                .retrieve_relevant_context("first query".to_string(), TaskContext::default(), 5)
                .await
        })
    };

    // The leader is inside its read now.
    let permit = backend.entered.acquire().await.expect("entry permit");
    permit.forget();

    let second = {
        let memory = memory.clone();
        tokio::spawn(async move {
            memory
                .retrieve_relevant_context("second query".to_string(), TaskContext::default(), 6)
                .await
        })
    };

    // Give the second request time to join the running flight.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    backend.release.add_permits(4);

    let _ = first.await.expect("first task");
    let _ = second.await.expect("second task");

    assert_eq!(
        backend.reads(),
        1,
        "one read: the aliased tier is read once and the overlapping request joined it"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_later_request_reads_again_and_sees_new_episodes() {
    let backend = Arc::new(GatedBackend::new());
    let memory = crate::memory::init::with_storage(
        MemoryConfig::default(),
        Arc::clone(&backend) as Arc<dyn StorageBackend>,
        Arc::clone(&backend) as Arc<dyn StorageBackend>,
    );
    backend.release.add_permits(8);

    memory
        .retrieve_relevant_context("first query".to_string(), TaskContext::default(), 5)
        .await;
    assert_eq!(backend.reads(), 1);

    memory
        .retrieve_relevant_context("second query".to_string(), TaskContext::default(), 5)
        .await;
    assert_eq!(
        backend.reads(),
        2,
        "a request after the flight re-reads the corpus instead of trusting a cached miss"
    );
}

#[test]
fn the_memory_type_is_constructible_for_the_flight_tests() {
    // Guards the test fixture against a signature change in `with_storage`.
    fn assert_memory(_: &SelfLearningMemory) {}
    let memory = SelfLearningMemory::new();
    assert_memory(&memory);
}
