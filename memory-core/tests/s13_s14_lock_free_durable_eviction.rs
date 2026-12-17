//! S1.3 / S1.4: lock-free backend awaits and durable capacity eviction.

#![allow(clippy::unwrap_used)] // test-only recording backend

use async_trait::async_trait;
use chrono::Utc;
use do_memory_core::episode::{EvictionPolicy, PatternId};
use do_memory_core::storage::{StorageBackend, StorageBackendCapabilities};
use do_memory_core::{
    Episode, ExecutionStep, Heuristic, MemoryConfig, Pattern, Result, SelfLearningMemory,
    TaskContext, TaskOutcome, TaskType,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::Mutex;
use tokio::sync::Notify;
use uuid::Uuid;

/// Records `delete_episode` calls for durable eviction assertions (S1.4).
#[derive(Default)]
struct RecordingBackend {
    deleted: Mutex<HashSet<Uuid>>,
    stored: Mutex<HashSet<Uuid>>,
}

impl StorageBackendCapabilities for RecordingBackend {}

#[async_trait]
impl StorageBackend for RecordingBackend {
    async fn store_episode(&self, episode: &Episode) -> Result<()> {
        self.stored.lock().unwrap().insert(episode.episode_id);
        Ok(())
    }
    async fn get_episode(&self, _id: Uuid) -> Result<Option<Episode>> {
        Ok(None)
    }
    async fn delete_episode(&self, id: Uuid) -> Result<()> {
        self.deleted.lock().unwrap().insert(id);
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
        _since: chrono::DateTime<Utc>,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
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
        Ok(true)
    }
    async fn store_embeddings_batch(&self, _embeddings: Vec<(String, Vec<f32>)>) -> Result<()> {
        Ok(())
    }
    async fn get_embeddings_batch(&self, _ids: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        Ok(vec![])
    }
}

fn success_outcome() -> TaskOutcome {
    TaskOutcome::Success {
        verdict: "ok".into(),
        artifacts: vec![],
    }
}

#[tokio::test]
async fn s14_capacity_eviction_deletes_from_backends() {
    let cache = Arc::new(RecordingBackend::default());
    let turso = Arc::new(RecordingBackend::default());

    let config = MemoryConfig {
        max_episodes: Some(1),
        eviction_policy: Some(EvictionPolicy::LRU),
        quality_threshold: 0.0, // allow empty episodes for capacity path
        batch_config: None,
        ..MemoryConfig::default()
    };

    let memory = SelfLearningMemory::with_storage(
        config,
        Arc::clone(&turso) as Arc<dyn StorageBackend>,
        Arc::clone(&cache) as Arc<dyn StorageBackend>,
    );

    let ctx = TaskContext::default();
    let ep1 = memory
        .start_episode("first".into(), ctx.clone(), TaskType::Testing)
        .await;
    memory
        .log_step(ep1, ExecutionStep::new(1, "tool".into(), "act".into()))
        .await;
    memory
        .complete_episode(ep1, success_outcome())
        .await
        .expect("complete first");

    // At capacity: completing second episode should evict the first from backends.
    let ep2 = memory
        .start_episode("second".into(), ctx, TaskType::Testing)
        .await;
    memory
        .log_step(ep2, ExecutionStep::new(1, "tool".into(), "act".into()))
        .await;
    memory
        .complete_episode(ep2, success_outcome())
        .await
        .expect("complete second");

    assert!(
        cache.deleted.lock().unwrap().contains(&ep1),
        "cache backend should delete capacity-evicted episode"
    );
    assert!(
        turso.deleted.lock().unwrap().contains(&ep1),
        "durable backend should delete capacity-evicted episode"
    );
    // Evicted episode must not remain in in-memory map.
    assert!(memory.get_episode(ep1).await.is_err());
    assert!(memory.get_episode(ep2).await.is_ok());
    assert!(
        memory.pending_eviction_failures().await.is_empty(),
        "successful durable deletes leave no reconciliation debt"
    );
}

/// Failing durable backend for S1.4b partial-failure reconciliation.
#[derive(Default)]
struct FlakyDurable {
    fail_deletes: Mutex<bool>,
    deleted: Mutex<HashSet<Uuid>>,
    stored: Mutex<HashSet<Uuid>>,
}

impl StorageBackendCapabilities for FlakyDurable {}

#[async_trait]
impl StorageBackend for FlakyDurable {
    async fn store_episode(&self, episode: &Episode) -> Result<()> {
        self.stored.lock().unwrap().insert(episode.episode_id);
        Ok(())
    }
    async fn get_episode(&self, _id: Uuid) -> Result<Option<Episode>> {
        Ok(None)
    }
    async fn delete_episode(&self, id: Uuid) -> Result<()> {
        if *self.fail_deletes.lock().unwrap() {
            return Err(do_memory_core::Error::Storage(
                "injected delete failure".into(),
            ));
        }
        self.deleted.lock().unwrap().insert(id);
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
        _since: chrono::DateTime<Utc>,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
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
        Ok(true)
    }
    async fn store_embeddings_batch(&self, _embeddings: Vec<(String, Vec<f32>)>) -> Result<()> {
        Ok(())
    }
    async fn get_embeddings_batch(&self, _ids: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        Ok(vec![])
    }
}

#[tokio::test]
async fn s14b_partial_eviction_failure_is_reconcilable() {
    let cache = Arc::new(RecordingBackend::default());
    let durable = Arc::new(FlakyDurable {
        fail_deletes: Mutex::new(true),
        ..Default::default()
    });

    let config = MemoryConfig {
        max_episodes: Some(1),
        eviction_policy: Some(EvictionPolicy::LRU),
        quality_threshold: 0.0,
        batch_config: None,
        ..MemoryConfig::default()
    };

    let memory = SelfLearningMemory::with_storage(
        config,
        Arc::clone(&durable) as Arc<dyn StorageBackend>,
        Arc::clone(&cache) as Arc<dyn StorageBackend>,
    );

    let ctx = TaskContext::default();
    let ep1 = memory
        .start_episode("first".into(), ctx.clone(), TaskType::Testing)
        .await;
    memory
        .log_step(ep1, ExecutionStep::new(1, "tool".into(), "act".into()))
        .await;
    memory
        .complete_episode(ep1, success_outcome())
        .await
        .expect("complete first");

    let ep2 = memory
        .start_episode("second".into(), ctx, TaskType::Testing)
        .await;
    memory
        .log_step(ep2, ExecutionStep::new(1, "tool".into(), "act".into()))
        .await;
    memory
        .complete_episode(ep2, success_outcome())
        .await
        .expect("complete second even when durable eviction fails");

    let pending = memory.pending_eviction_failures().await;
    assert!(
        !pending.is_empty(),
        "durable delete failure must surface as pending reconciliation"
    );
    assert!(
        pending
            .iter()
            .any(|f| f.episode_id == ep1 && f.backend == do_memory_core::EvictionBackend::Durable),
        "pending failure should reference durable backend for evicted episode"
    );

    // Heal the backend and reconcile.
    *durable.fail_deletes.lock().unwrap() = false;
    let remaining = memory
        .reconcile_pending_evictions()
        .await
        .expect("reconcile");
    assert!(remaining.is_empty(), "reconcile should clear failures");
    assert_eq!(memory.pending_eviction_failures().await.len(), 0);
    assert!(
        durable.deleted.lock().unwrap().contains(&ep1),
        "reconcile must delete the previously failed episode"
    );
}

#[tokio::test]
async fn s13_concurrent_unique_steps_persist_exactly_once() {
    // Immediate persistence path (no batching) — short locks must not drop steps.
    let config = MemoryConfig {
        batch_config: None,
        ..MemoryConfig::default()
    };
    let memory = Arc::new(SelfLearningMemory::with_config(config));

    let episode_id = memory
        .start_episode(
            "concurrent steps".into(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;

    let n = 50usize;
    let mut handles = Vec::with_capacity(n);
    for i in 1..=n {
        let mem = Arc::clone(&memory);
        handles.push(tokio::spawn(async move {
            let step = ExecutionStep::new(i, format!("tool_{i}"), format!("action_{i}"));
            mem.log_step(episode_id, step).await;
        }));
    }
    for h in handles {
        h.await.expect("step task");
    }

    let episode = memory.get_episode(episode_id).await.expect("episode");
    let mut numbers: Vec<usize> = episode.steps.iter().map(|s| s.step_number).collect();
    numbers.sort_unstable();
    numbers.dedup();
    assert_eq!(
        numbers.len(),
        n,
        "expected {n} unique step numbers, got {} (lost concurrent updates?)",
        numbers.len()
    );
}

// ============================================================================
// Issue #1381 — eviction retry queue identity and serialized reconciliation
// ============================================================================

/// Scripted outcome for one [`BarrierDurable::delete_episode`] call.
#[derive(Debug, Clone, Copy)]
enum ScriptStep {
    /// The delete succeeds.
    Ok,
    /// The delete fails with the given error text.
    Fail(&'static str),
    /// Wait for the test barrier, then succeed.
    GateThenOk,
    /// Wait for the test barrier, then fail with the given error text.
    GateThenFail(&'static str),
}

impl ScriptStep {
    /// True when the call must wait for the test barrier before answering.
    fn is_gated(self) -> bool {
        matches!(self, Self::GateThenOk | Self::GateThenFail(_))
    }

    /// Error text the call answers with, if it fails.
    fn error(self) -> Option<&'static str> {
        match self {
            Self::Fail(error) | Self::GateThenFail(error) => Some(error),
            Self::Ok | Self::GateThenOk => None,
        }
    }
}

/// Durable backend whose `delete_episode` calls follow a per-episode script and
/// can hold inside the call until the test releases the barrier.
///
/// This is what makes the reconciliation ordering deterministic: the test knows
/// the retry reached the backend (via [`Self::entered`]) before it appends a
/// competing failure, with no timing sleeps anywhere.
#[derive(Default)]
struct BarrierDurable {
    stored: Mutex<HashMap<Uuid, Episode>>,
    scripts: Mutex<HashMap<Uuid, VecDeque<ScriptStep>>>,
    attempts: Mutex<Vec<Uuid>>,
    deleted: Mutex<Vec<Uuid>>,
    entered: Notify,
    release: Notify,
}

impl StorageBackendCapabilities for BarrierDurable {}

impl BarrierDurable {
    /// Queue the outcomes for `id`'s next `delete_episode` calls.
    fn script(&self, id: Uuid, steps: &[ScriptStep]) {
        self.scripts
            .lock()
            .unwrap()
            .insert(id, steps.iter().copied().collect::<VecDeque<_>>());
    }

    /// `delete_episode` calls that reached this backend for `id`.
    fn attempts_for(&self, id: Uuid) -> usize {
        self.attempts
            .lock()
            .unwrap()
            .iter()
            .filter(|seen| **seen == id)
            .count()
    }

    /// Whether a `delete_episode` call for `id` ever succeeded.
    fn deleted(&self, id: Uuid) -> bool {
        self.deleted.lock().unwrap().contains(&id)
    }

    /// Resolves once a gated delete call is waiting on the barrier.
    async fn entered(&self) {
        self.entered.notified().await;
    }

    /// Let the waiting gated call answer.
    fn release(&self) {
        self.release.notify_one();
    }
}

#[async_trait]
impl StorageBackend for BarrierDurable {
    async fn store_episode(&self, episode: &Episode) -> Result<()> {
        self.stored
            .lock()
            .unwrap()
            .insert(episode.episode_id, episode.clone());
        Ok(())
    }
    async fn get_episode(&self, id: Uuid) -> Result<Option<Episode>> {
        Ok(self.stored.lock().unwrap().get(&id).cloned())
    }
    async fn delete_episode(&self, id: Uuid) -> Result<()> {
        let step = {
            let mut attempts = self.attempts.lock().unwrap();
            attempts.push(id);
            self.scripts
                .lock()
                .unwrap()
                .get_mut(&id)
                .and_then(VecDeque::pop_front)
                .unwrap_or(ScriptStep::Ok)
        };
        if step.is_gated() {
            self.entered.notify_one();
            self.release.notified().await;
        }
        match step.error() {
            None => {
                self.deleted.lock().unwrap().push(id);
                Ok(())
            }
            Some(error) => Err(do_memory_core::Error::Storage(error.to_string())),
        }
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
        _since: chrono::DateTime<Utc>,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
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
        Ok(true)
    }
    async fn store_embeddings_batch(&self, _embeddings: Vec<(String, Vec<f32>)>) -> Result<()> {
        Ok(())
    }
    async fn get_embeddings_batch(&self, _ids: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        Ok(vec![])
    }
}

/// A memory that evicts down to one completed episode, over `durable` + `cache`.
fn eviction_memory(
    cache: &Arc<RecordingBackend>,
    durable: &Arc<BarrierDurable>,
) -> SelfLearningMemory {
    let config = MemoryConfig {
        max_episodes: Some(1),
        eviction_policy: Some(EvictionPolicy::LRU),
        quality_threshold: 0.0,
        batch_config: None,
        ..MemoryConfig::default()
    };
    SelfLearningMemory::with_storage(
        config,
        Arc::clone(durable) as Arc<dyn StorageBackend>,
        Arc::clone(cache) as Arc<dyn StorageBackend>,
    )
}

/// Start an episode and record one step so it survives the quality gate.
async fn open_episode(memory: &SelfLearningMemory, task: &str) -> Uuid {
    let episode_id = memory
        .start_episode(task.into(), TaskContext::default(), TaskType::Testing)
        .await;
    memory
        .log_step(
            episode_id,
            ExecutionStep::new(1, "tool".into(), "act".into()),
        )
        .await;
    episode_id
}

/// Complete a started episode, letting capacity eviction run.
async fn finish_episode(memory: &SelfLearningMemory, episode_id: Uuid) {
    memory
        .complete_episode(episode_id, success_outcome())
        .await
        .expect("complete episode");
}

/// Queue one failed durable eviction: `ep1` fails while `ep2`'s completion evicts it.
async fn queue_one_failed_eviction(
    memory: &SelfLearningMemory,
    durable: &BarrierDurable,
) -> (Uuid, Uuid) {
    let first = open_episode(memory, "first").await;
    finish_episode(memory, first).await;
    durable.script(first, &[ScriptStep::Fail("evicting the first episode")]);
    let second = open_episode(memory, "second").await;
    finish_episode(memory, second).await;

    let queued = memory.pending_eviction_failures().await;
    assert_eq!(queued.len(), 1, "one failed eviction is queued: {queued:?}");
    assert_eq!(queued[0].episode_id, first);
    (first, second)
}

/// Case (a): a pass must keep the failure appended while it awaited its retry,
/// and the next pass must retry it.
#[tokio::test]
async fn evict_reconcile_keeps_a_failure_appended_during_its_retry() {
    let cache = Arc::new(RecordingBackend::default());
    let durable = Arc::new(BarrierDurable::default());
    let memory = Arc::new(eviction_memory(&cache, &durable));
    let (ep1, ep2) = queue_one_failed_eviction(&memory, &durable).await;

    // Hold ep1's retry inside the backend, then append ep2's failure.
    durable.script(ep1, &[ScriptStep::GateThenOk]);
    let pass = tokio::spawn({
        let memory = Arc::clone(&memory);
        async move { memory.reconcile_pending_evictions().await }
    });
    durable.entered().await;

    durable.script(ep2, &[ScriptStep::Fail("evicting the second episode")]);
    let third = open_episode(&memory, "third").await;
    finish_episode(&memory, third).await;
    assert_eq!(
        memory.pending_eviction_failures().await.len(),
        2,
        "ep2's failure is appended while the pass is in flight"
    );

    durable.release();
    let remaining = pass
        .await
        .expect("reconcile task")
        .expect("reconcile first pass");
    assert_eq!(
        remaining.len(),
        1,
        "only the failure appended during the pass survives: {remaining:?}"
    );
    assert_eq!(remaining[0].episode_id, ep2);
    assert_eq!(
        remaining.len(),
        memory.pending_eviction_failures().await.len(),
        "the reported pending count matches the queue"
    );
    assert!(
        durable.deleted(ep1),
        "ep1's retry succeeded and left the queue"
    );
    assert!(
        !durable.deleted(ep2),
        "the finished pass never attempted ep2"
    );

    // The next pass retries the entry the in-flight pass never saw.
    let remaining = memory
        .reconcile_pending_evictions()
        .await
        .expect("reconcile second pass");
    assert!(
        remaining.is_empty(),
        "the next pass retries ep2: {remaining:?}"
    );
    assert!(durable.deleted(ep2), "ep2 is retried on the next pass");
    assert!(
        memory.pending_eviction_failures().await.is_empty(),
        "the queue is drained after the pass"
    );
}

/// Case (b): a failed retry plus a new append for the SAME episode id — the
/// append keeps its own identity and survives the pass that retried the id.
#[tokio::test]
async fn evict_reconcile_keeps_a_second_failure_for_the_same_episode() {
    let cache = Arc::new(RecordingBackend::default());
    let durable = Arc::new(BarrierDurable::default());
    let memory = Arc::new(eviction_memory(&cache, &durable));
    let (ep1, _ep2) = queue_one_failed_eviction(&memory, &durable).await;

    // Re-cache ep1 from durable storage so it can be evicted a second time.
    memory
        .get_episode(ep1)
        .await
        .expect("re-read the evicted episode");

    // Hold ep1's retry inside the backend; it fails again.
    durable.script(ep1, &[ScriptStep::GateThenFail("retry of ep1 failed")]);
    let pass = tokio::spawn({
        let memory = Arc::clone(&memory);
        async move { memory.reconcile_pending_evictions().await }
    });
    durable.entered().await;

    // While that retry is in flight, ep1 is evicted again: same id, new row.
    durable.script(ep1, &[ScriptStep::Fail("re-eviction of ep1 failed")]);
    let third = open_episode(&memory, "third").await;
    finish_episode(&memory, third).await;

    durable.release();
    let remaining = pass
        .await
        .expect("reconcile task")
        .expect("reconcile first pass");
    let errors: Vec<&str> = remaining.iter().map(|f| f.error.as_str()).collect();
    assert_eq!(
        remaining.len(),
        2,
        "the same-id append survives as its own row: {remaining:?}"
    );
    assert!(
        remaining
            .iter()
            .all(|f| f.episode_id == ep1 && f.backend == do_memory_core::EvictionBackend::Durable),
        "both rows are ep1's durable delete: {remaining:?}"
    );
    assert!(
        errors
            .iter()
            .any(|error| error.contains("retry of ep1 failed")),
        "the retried row keeps the new error: {errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|error| error.contains("re-eviction of ep1 failed")),
        "the row appended during the pass is untouched: {errors:?}"
    );
    assert_eq!(
        remaining.len(),
        memory.pending_eviction_failures().await.len(),
        "the reported pending count matches the queue"
    );

    // Both rows are retried by the next pass.
    durable.script(ep1, &[ScriptStep::Ok, ScriptStep::Ok]);
    let remaining = memory
        .reconcile_pending_evictions()
        .await
        .expect("reconcile second pass");
    assert!(
        remaining.is_empty(),
        "the next pass retries both rows: {remaining:?}"
    );
    assert!(durable.deleted(ep1));
    assert!(
        memory.pending_eviction_failures().await.is_empty(),
        "the queue is drained after the pass"
    );
}

/// Case (c): two concurrent reconcilers never retry the same entry twice.
#[tokio::test]
async fn evict_reconcile_serializes_concurrent_passes() {
    let cache = Arc::new(RecordingBackend::default());
    let durable = Arc::new(BarrierDurable::default());
    let memory = Arc::new(eviction_memory(&cache, &durable));
    let (ep1, _ep2) = queue_one_failed_eviction(&memory, &durable).await;

    // A second `Ok` is scripted so a non-serialized second pass would show up
    // as an extra attempt rather than hanging.
    durable.script(ep1, &[ScriptStep::GateThenOk, ScriptStep::Ok]);
    let first = tokio::spawn({
        let memory = Arc::clone(&memory);
        async move { memory.reconcile_pending_evictions().await }
    });
    durable.entered().await;

    let second_started = Arc::new(Notify::new());
    let second = tokio::spawn({
        let memory = Arc::clone(&memory);
        let started = Arc::clone(&second_started);
        async move {
            started.notify_one();
            memory.reconcile_pending_evictions().await
        }
    });
    second_started.notified().await;
    tokio::task::yield_now().await;

    durable.release();
    let first_remaining = first
        .await
        .expect("first pass task")
        .expect("first reconcile pass");
    let second_remaining = second
        .await
        .expect("second pass task")
        .expect("second reconcile pass");
    assert!(
        first_remaining.is_empty(),
        "the first pass clears the queue: {first_remaining:?}"
    );
    assert!(
        second_remaining.is_empty(),
        "the serialized second pass finds the queue drained: {second_remaining:?}"
    );
    assert_eq!(
        durable.attempts_for(ep1),
        2,
        "one failed eviction plus exactly one retry, not two"
    );
    assert!(
        memory.pending_eviction_failures().await.is_empty(),
        "the queue is drained after the pass"
    );
}

/// Case (d): dropping a pass mid-retry leaves the entry queued for the next pass.
#[tokio::test]
async fn evict_reconcile_cancelled_mid_retry_leaves_work_retryable() {
    let cache = Arc::new(RecordingBackend::default());
    let durable = Arc::new(BarrierDurable::default());
    let memory = Arc::new(eviction_memory(&cache, &durable));
    let (ep1, _ep2) = queue_one_failed_eviction(&memory, &durable).await;

    durable.script(ep1, &[ScriptStep::GateThenOk, ScriptStep::Ok]);
    let mut completed = None;
    {
        let pass = memory.reconcile_pending_evictions();
        tokio::pin!(pass);
        let cancelled = tokio::select! {
            result = &mut pass => {
                completed = Some(result);
                false
            }
            () = durable.entered() => true,
        };
        assert!(
            cancelled,
            "the pass is still retrying when it is dropped: {completed:?}"
        );
        // `pass` is dropped here, mid-retry: the future (and its pass guard) go
        // away without touching the queue.
    }

    let still_queued = memory.pending_eviction_failures().await;
    assert_eq!(
        still_queued.len(),
        1,
        "cancellation leaves the entry queued: {still_queued:?}"
    );
    assert_eq!(
        still_queued[0].error,
        do_memory_core::Error::Storage("evicting the first episode".into()).to_string(),
        "the queued entry is untouched by the cancelled retry"
    );
    assert!(!durable.deleted(ep1), "the cancelled retry deleted nothing");

    // A follow-up pass acquires the released pass guard and retries the work.
    let remaining = memory
        .reconcile_pending_evictions()
        .await
        .expect("follow-up pass");
    assert!(
        remaining.is_empty(),
        "the follow-up pass retries the cancelled work: {remaining:?}"
    );
    assert!(durable.deleted(ep1));
    assert_eq!(
        durable.attempts_for(ep1),
        3,
        "failed eviction, cancelled retry, follow-up retry"
    );
}
