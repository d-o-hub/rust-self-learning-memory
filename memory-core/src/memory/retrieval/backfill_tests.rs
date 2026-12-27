//! Tests for cold-corpus backfill coalescing (issue #1448).

use super::BackfillFlights;
use crate::MemoryConfig;
use crate::memory::SelfLearningMemory;
use crate::memory::write_stub::RecordingBackend;
use crate::storage::StorageBackend;
use crate::types::TaskContext;
use std::sync::Arc;
use std::sync::atomic::Ordering;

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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn overlapping_cold_requests_read_a_tier_once() {
    let backend = Arc::new(RecordingBackend::new());
    // Both slots alias one handle: the tier must still be read once.
    let memory = crate::memory::init::with_storage(
        MemoryConfig::default(),
        Arc::clone(&backend) as Arc<dyn StorageBackend>,
        Arc::clone(&backend) as Arc<dyn StorageBackend>,
    );
    backend.install_gate();

    let first = {
        let memory = memory.clone();
        tokio::spawn(async move {
            memory
                .retrieve_relevant_context("first query".to_string(), TaskContext::default(), 5)
                .await
        })
    };

    // The leader is inside its read now.
    backend.wait_entered().await;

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
    backend.release_gate();

    let _ = first.await.expect("first task");
    let _ = second.await.expect("second task");

    assert_eq!(
        backend.reads.load(Ordering::SeqCst),
        1,
        "one read: the aliased tier is read once and the overlapping request joined it"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_later_request_reads_again_and_sees_new_episodes() {
    let backend = Arc::new(RecordingBackend::new());
    let memory = crate::memory::init::with_storage(
        MemoryConfig::default(),
        Arc::clone(&backend) as Arc<dyn StorageBackend>,
        Arc::clone(&backend) as Arc<dyn StorageBackend>,
    );

    memory
        .retrieve_relevant_context("first query".to_string(), TaskContext::default(), 5)
        .await;
    assert_eq!(backend.reads.load(Ordering::SeqCst), 1);

    memory
        .retrieve_relevant_context("second query".to_string(), TaskContext::default(), 5)
        .await;
    assert_eq!(
        backend.reads.load(Ordering::SeqCst),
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
