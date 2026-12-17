//! S1.3 / S1.4: lock-free backend awaits and durable capacity eviction.

#![allow(clippy::unwrap_used)] // test-only recording backend

use async_trait::async_trait;
use chrono::Utc;
use do_memory_core::episode::{EvictionPolicy, PatternId};
use do_memory_core::storage::{StorageBackend, StorageBackendCapabilities};
use do_memory_core::{
    Episode, EvictionBackendFailure, ExecutionStep, Heuristic, MemoryConfig, Pattern, Result,
    SelfLearningMemory, TaskContext, TaskOutcome, TaskType,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::Mutex;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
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

/// Scripted outcome for one `delete_episode` call on [`ScriptedDurable`].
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

/// Durable double for the capacity-eviction cases.
///
/// `fail_deletes` fails every delete when no script is armed (S1.4b); a
/// per-episode script overrides that call by call, and a gated step holds the
/// call inside the backend until the test releases the barrier (#1381). The
/// barrier is what makes reconciliation ordering deterministic: a test knows its
/// retry reached the backend before it appends a competing failure, with no
/// timing sleeps anywhere.
#[derive(Default)]
struct ScriptedDurable {
    fail_deletes: Mutex<bool>,
    scripts: Mutex<HashMap<Uuid, VecDeque<ScriptStep>>>,
    attempts: Mutex<Vec<Uuid>>,
    deleted: Mutex<HashSet<Uuid>>,
    stored: Mutex<HashMap<Uuid, Episode>>,
    entered: Notify,
    release: Notify,
}

impl StorageBackendCapabilities for ScriptedDurable {}

impl ScriptedDurable {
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

    /// The step this call follows: its next scripted one, else the switch.
    fn next_step(&self, id: Uuid) -> ScriptStep {
        let scripted = {
            let mut attempts = self.attempts.lock().unwrap();
            attempts.push(id);
            self.scripts
                .lock()
                .unwrap()
                .get_mut(&id)
                .and_then(VecDeque::pop_front)
        };
        match scripted {
            Some(step) => step,
            None if *self.fail_deletes.lock().unwrap() => {
                ScriptStep::Fail("injected delete failure")
            }
            None => ScriptStep::Ok,
        }
    }
}

#[async_trait]
impl StorageBackend for ScriptedDurable {
    async fn store_episode(&self, episode: &Episode) -> Result<()> {
        self.stored
            .lock()
            .unwrap()
            .insert(episode.episode_id, episode.clone());
        Ok(())
    }
    async fn get_episode(&self, id: Uuid) -> Result<Option<Episode>> {
        // Serving a stored episode lets a test re-cache an evicted one.
        Ok(self.stored.lock().unwrap().get(&id).cloned())
    }
    async fn delete_episode(&self, id: Uuid) -> Result<()> {
        let step = self.next_step(id);
        if step.is_gated() {
            self.entered.notify_one();
            self.release.notified().await;
        }
        match step.error() {
            None => {
                self.deleted.lock().unwrap().insert(id);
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

#[tokio::test]
async fn s14b_partial_eviction_failure_is_reconcilable() {
    let cache = Arc::new(RecordingBackend::default());
    let durable = Arc::new(ScriptedDurable {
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

/// A memory that evicts down to one completed episode, over `durable` and a
/// permissive recording cache.
fn eviction_memory(durable: &Arc<ScriptedDurable>) -> SelfLearningMemory {
    let cache = Arc::new(RecordingBackend::default());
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
        cache as Arc<dyn StorageBackend>,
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

/// Await a spawned reconciliation pass.
async fn join_pass(
    pass: JoinHandle<Result<Vec<EvictionBackendFailure>>>,
) -> Vec<EvictionBackendFailure> {
    pass.await.expect("reconcile task").expect("reconcile pass")
}

/// Seeded state for the #1381 cases: one failed durable eviction is queued.
struct QueuedEviction {
    memory: Arc<SelfLearningMemory>,
    durable: Arc<ScriptedDurable>,
    /// Episode whose durable delete failed — the queued row under retry.
    queued: Uuid,
    /// Episode still resident, evicted again by the next completion.
    resident: Uuid,
}

impl QueuedEviction {
    /// Queue one failed eviction: `queued` fails while `resident`'s completion
    /// evicts it.
    async fn seed() -> Self {
        let durable = Arc::new(ScriptedDurable::default());
        let memory = Arc::new(eviction_memory(&durable));

        let queued = open_episode(&memory, "first").await;
        finish_episode(&memory, queued).await;
        durable.script(queued, &[ScriptStep::Fail("evicting the first episode")]);
        let resident = open_episode(&memory, "second").await;
        finish_episode(&memory, resident).await;

        let seeded = Self {
            memory,
            durable,
            queued,
            resident,
        };
        let pending = seeded.pending().await;
        assert_eq!(
            pending.len(),
            1,
            "one failed eviction is queued: {pending:?}"
        );
        assert_eq!(pending[0].episode_id, queued, "the queued row is `queued`");
        seeded
    }

    /// The failures still queued.
    async fn pending(&self) -> Vec<EvictionBackendFailure> {
        self.memory.pending_eviction_failures().await
    }

    /// One reconciliation pass, expected to succeed.
    async fn pass(&self) -> Vec<EvictionBackendFailure> {
        self.memory
            .reconcile_pending_evictions()
            .await
            .expect("reconcile pass")
    }

    /// Script `steps` for the queued row and start a pass, which blocks on the
    /// first gated step until [`Self::release_retry`].
    fn hold_retry(&self, steps: &[ScriptStep]) -> JoinHandle<Result<Vec<EvictionBackendFailure>>> {
        self.script_queued(steps);
        let memory = Arc::clone(&self.memory);
        tokio::spawn(async move { memory.reconcile_pending_evictions().await })
    }

    /// Start another pass that reports it began before awaiting the queue.
    async fn start_signalled_pass(&self) -> JoinHandle<Result<Vec<EvictionBackendFailure>>> {
        let started = Arc::new(Notify::new());
        let memory = Arc::clone(&self.memory);
        let signal = Arc::clone(&started);
        let pass = tokio::spawn(async move {
            signal.notify_one();
            memory.reconcile_pending_evictions().await
        });
        started.notified().await;
        tokio::task::yield_now().await;
        pass
    }

    /// Wait until an in-flight retry reached the backend (no timing sleeps).
    async fn retry_entered(&self) {
        self.durable.entered().await;
    }

    /// Let the gated retry answer.
    fn release_retry(&self) {
        self.durable.release();
    }

    /// Complete another episode, evicting `victim` and queueing its failure.
    async fn append_eviction_failure(&self, victim: Uuid, error: &'static str) {
        self.durable.script(victim, &[ScriptStep::Fail(error)]);
        let next = open_episode(&self.memory, "third").await;
        finish_episode(&self.memory, next).await;
    }

    /// Re-cache the queued episode from durable storage, so the next completion
    /// can evict the same id again and append a second failure for it.
    async fn recache_queued(&self) {
        self.memory
            .get_episode(self.queued)
            .await
            .expect("re-read the evicted episode");
    }

    /// Script the queued row's next retries.
    fn script_queued(&self, steps: &[ScriptStep]) {
        self.durable.script(self.queued, steps);
    }

    /// Whether a delete for `episode_id` ever succeeded.
    fn deleted(&self, episode_id: Uuid) -> bool {
        self.durable.deleted(episode_id)
    }

    /// `delete_episode` calls that reached the backend for `episode_id`.
    fn attempts(&self, episode_id: Uuid) -> usize {
        self.durable.attempts_for(episode_id)
    }

    /// The pass reported exactly the failures the queue still holds.
    async fn assert_reported_matches_queue(&self, reported: &[EvictionBackendFailure]) {
        assert_eq!(
            reported.len(),
            self.pending().await.len(),
            "the reported pending count matches the queue"
        );
    }

    /// Nothing is queued any more, after `context`.
    async fn assert_queue_drained(&self, context: &str) {
        assert!(
            self.pending().await.is_empty(),
            "the queue is drained after {context}"
        );
    }
}

/// Case (a): a pass must keep the failure appended while it awaited its retry,
/// and the next pass must retry it.
#[tokio::test]
async fn evict_reconcile_keeps_a_failure_appended_during_its_retry() {
    let fixture = QueuedEviction::seed().await;

    // Hold the queued row's retry inside the backend, then append a failure for
    // the resident episode.
    let pass = fixture.hold_retry(&[ScriptStep::GateThenOk]);
    fixture.retry_entered().await;
    fixture
        .append_eviction_failure(fixture.resident, "evicting the second episode")
        .await;
    assert_eq!(
        fixture.pending().await.len(),
        2,
        "ep2's failure is appended while the pass is in flight"
    );

    fixture.release_retry();
    let remaining = join_pass(pass).await;
    assert_eq!(
        remaining.len(),
        1,
        "only the failure appended during the pass survives: {remaining:?}"
    );
    assert_eq!(remaining[0].episode_id, fixture.resident);
    fixture.assert_reported_matches_queue(&remaining).await;
    assert!(
        fixture.deleted(fixture.queued),
        "ep1's retry succeeded and left the queue"
    );
    assert!(
        !fixture.deleted(fixture.resident),
        "the finished pass never attempted ep2"
    );

    // The next pass retries the entry the in-flight pass never saw.
    let remaining = fixture.pass().await;
    assert!(
        remaining.is_empty(),
        "the next pass retries ep2: {remaining:?}"
    );
    assert!(
        fixture.deleted(fixture.resident),
        "ep2 is retried on the next pass"
    );
    fixture.assert_queue_drained("the next pass").await;
}

/// Case (b): a failed retry plus a new append for the SAME episode id — the
/// append keeps its own identity and survives the pass that retried the id.
#[tokio::test]
async fn evict_reconcile_keeps_a_second_failure_for_the_same_episode() {
    let fixture = QueuedEviction::seed().await;
    fixture.recache_queued().await;

    // Hold the retry inside the backend; it fails again while the same id is
    // evicted a second time, which appends a second row for that id.
    let pass = fixture.hold_retry(&[ScriptStep::GateThenFail("retry of ep1 failed")]);
    fixture.retry_entered().await;
    fixture
        .append_eviction_failure(fixture.queued, "re-eviction of ep1 failed")
        .await;

    fixture.release_retry();
    let remaining = join_pass(pass).await;
    let errors: Vec<&str> = remaining.iter().map(|f| f.error.as_str()).collect();
    assert_eq!(
        remaining.len(),
        2,
        "the same-id append survives as its own row: {remaining:?}"
    );
    assert!(
        remaining.iter().all(|f| f.episode_id == fixture.queued
            && f.backend == do_memory_core::EvictionBackend::Durable),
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
    fixture.assert_reported_matches_queue(&remaining).await;

    // Both rows are retried by the next pass.
    fixture.script_queued(&[ScriptStep::Ok, ScriptStep::Ok]);
    let remaining = fixture.pass().await;
    assert!(
        remaining.is_empty(),
        "the next pass retries both rows: {remaining:?}"
    );
    assert!(fixture.deleted(fixture.queued), "ep1 is retried");
    fixture.assert_queue_drained("the next pass").await;
}

/// Case (c): two concurrent reconcilers never retry the same entry twice.
#[tokio::test]
async fn evict_reconcile_serializes_concurrent_passes() {
    let fixture = QueuedEviction::seed().await;

    // A second `Ok` is scripted so a non-serialized second pass would show up
    // as an extra attempt rather than hanging on the barrier.
    let first = fixture.hold_retry(&[ScriptStep::GateThenOk, ScriptStep::Ok]);
    fixture.retry_entered().await;
    let second = fixture.start_signalled_pass().await;

    fixture.release_retry();
    let first_remaining = join_pass(first).await;
    let second_remaining = join_pass(second).await;
    assert!(
        first_remaining.is_empty(),
        "the first pass clears the queue: {first_remaining:?}"
    );
    assert!(
        second_remaining.is_empty(),
        "the serialized second pass finds the queue drained: {second_remaining:?}"
    );
    assert_eq!(
        fixture.attempts(fixture.queued),
        2,
        "one failed eviction plus exactly one retry, not two"
    );
    fixture.assert_queue_drained("both passes").await;
}

/// Case (d): dropping a pass mid-retry leaves the entry queued for the next pass.
#[tokio::test]
async fn evict_reconcile_cancelled_mid_retry_leaves_work_retryable() {
    let fixture = QueuedEviction::seed().await;
    fixture.script_queued(&[ScriptStep::GateThenOk, ScriptStep::Ok]);

    let mut completed = None;
    {
        let pass = fixture.memory.reconcile_pending_evictions();
        tokio::pin!(pass);
        let cancelled = tokio::select! {
            result = &mut pass => {
                completed = Some(result);
                false
            }
            () = fixture.retry_entered() => true,
        };
        assert!(
            cancelled,
            "the pass is still retrying when it is dropped: {completed:?}"
        );
        // `pass` is dropped here, mid-retry: the future (and its pass guard) go
        // away without touching the queue.
    }

    let still_queued = fixture.pending().await;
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
    assert!(
        !fixture.deleted(fixture.queued),
        "the cancelled retry deleted nothing"
    );

    // A follow-up pass acquires the released pass guard and retries the work.
    let remaining = fixture.pass().await;
    assert!(
        remaining.is_empty(),
        "the follow-up pass retries the cancelled work: {remaining:?}"
    );
    assert!(
        fixture.deleted(fixture.queued),
        "the follow-up pass deletes ep1"
    );
    assert_eq!(
        fixture.attempts(fixture.queued),
        3,
        "failed eviction, cancelled retry, follow-up retry"
    );
}
