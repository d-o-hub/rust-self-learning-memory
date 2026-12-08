//! Issue #1336: one accepted feedback revision for direct reads and ranking.
//!
//! A replacement feedback write can succeed on Turso and fail on redb (or the
//! reverse), producing a `PartiallyPersisted` receipt with two durable rows that
//! disagree. Before the fix, the two readers of that state disagreed too: the
//! direct lookup returned the first backend that answered, while the cold
//! ranking rebuild merged into a map keyed by session ID, so the *later*
//! backend replaced the newer row. A session could therefore show the new
//! contribution through the lookup while ranking still credited the old one —
//! in the reverse direction the lookup silently reverted to the old value.
//!
//! These regression tests drive the public `SelfLearningMemory` surface only:
//! seed feedback A in both stores, replace it with B, fail exactly one store,
//! cold start, ask for recommendations *before* looking the feedback up, and
//! require both paths to name the same contribution. They are written to fail on
//! the pre-fix code in both failure directions.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test fixtures

use async_trait::async_trait;
use chrono::Utc;
use do_memory_core::episode::PatternId;
use do_memory_core::memory::attribution::{
    PersistenceReceipt, RankingIndex, RecommendationFeedback, RecommendationSession,
};
use do_memory_core::storage::{StorageBackend, StorageBackendCapabilities};
use do_memory_core::{
    ComplexityLevel, Episode, Error, Heuristic, MemoryConfig, Pattern, Result, SelfLearningMemory,
    TaskContext, TaskOutcome,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

// ============================================================================
// Harness: two stores, one shared process, per-store write failure injection
// ============================================================================

/// Durable store for attribution rows with an injectable feedback-write failure.
///
/// Two instances play Turso and redb. Sharing them across two
/// `SelfLearningMemory` values simulates a restart: the rows survive, the
/// in-process tracker does not.
#[derive(Default)]
struct RevisionBackend {
    sessions: Mutex<HashMap<Uuid, RecommendationSession>>,
    feedback: Mutex<HashMap<Uuid, RecommendationFeedback>>,
    /// When set, `store_recommendation_feedback` fails, leaving the previous row.
    fail_feedback_writes: AtomicBool,
}

impl RevisionBackend {
    fn fail_writes(&self) {
        self.fail_feedback_writes.store(true, Ordering::Release);
    }

    fn repair_writes(&self) {
        self.fail_feedback_writes.store(false, Ordering::Release);
    }

    /// The row this store currently holds (test inspection, not memory API).
    fn stored_feedback(&self, session_id: Uuid) -> Option<RecommendationFeedback> {
        self.feedback.lock().unwrap().get(&session_id).cloned()
    }

    /// Seed a row directly, as a pre-fix process would have persisted it.
    fn seed_feedback(&self, feedback: RecommendationFeedback) {
        self.feedback
            .lock()
            .unwrap()
            .insert(feedback.session_id, feedback);
    }
}

impl StorageBackendCapabilities for RevisionBackend {
    fn supports_recommendation_attribution(&self) -> bool {
        true
    }

    fn supports_ranking_adaptation(&self) -> bool {
        true
    }
}

#[async_trait]
impl StorageBackend for RevisionBackend {
    async fn store_recommendation_session(&self, session: &RecommendationSession) -> Result<()> {
        self.sessions
            .lock()
            .unwrap()
            .insert(session.session_id, session.clone());
        Ok(())
    }

    async fn get_recommendation_session(
        &self,
        session_id: Uuid,
    ) -> Result<Option<RecommendationSession>> {
        Ok(self.sessions.lock().unwrap().get(&session_id).cloned())
    }

    async fn get_recommendation_session_for_episode(
        &self,
        episode_id: Uuid,
    ) -> Result<Option<RecommendationSession>> {
        Ok(self
            .sessions
            .lock()
            .unwrap()
            .values()
            .filter(|s| s.episode_id == episode_id)
            .max_by_key(|s| s.timestamp)
            .cloned())
    }

    async fn store_recommendation_feedback(&self, feedback: &RecommendationFeedback) -> Result<()> {
        if self.fail_feedback_writes.load(Ordering::Acquire) {
            return Err(do_memory_core::error::Error::Storage(
                "injected feedback write failure".to_string(),
            ));
        }
        self.feedback
            .lock()
            .unwrap()
            .insert(feedback.session_id, feedback.clone());
        Ok(())
    }

    async fn get_recommendation_feedback(
        &self,
        session_id: Uuid,
    ) -> Result<Option<RecommendationFeedback>> {
        Ok(self.feedback.lock().unwrap().get(&session_id).cloned())
    }

    async fn list_recommendation_sessions(&self) -> Result<Vec<RecommendationSession>> {
        Ok(self.sessions.lock().unwrap().values().cloned().collect())
    }

    async fn list_recommendation_feedback(&self) -> Result<Vec<RecommendationFeedback>> {
        Ok(self.feedback.lock().unwrap().values().cloned().collect())
    }

    // --- required trait surface: unscripted, so answer `CapabilityUnavailable`
    // (ADR-081) rather than a silent no-op that would look like a stored row. ---
    async fn store_episode(&self, _episode: &Episode) -> Result<()> {
        Err(Error::capability_unavailable("store_episode"))
    }
    async fn get_episode(&self, _id: Uuid) -> Result<Option<Episode>> {
        Err(Error::capability_unavailable("get_episode"))
    }
    async fn delete_episode(&self, _id: Uuid) -> Result<()> {
        Err(Error::capability_unavailable("delete_episode"))
    }
    async fn store_pattern(&self, _pattern: &Pattern) -> Result<()> {
        Err(Error::capability_unavailable("store_pattern"))
    }
    async fn get_pattern(&self, _id: PatternId) -> Result<Option<Pattern>> {
        Err(Error::capability_unavailable("get_pattern"))
    }
    async fn store_heuristic(&self, _heuristic: &Heuristic) -> Result<()> {
        Err(Error::capability_unavailable("store_heuristic"))
    }
    async fn get_heuristic(&self, _id: Uuid) -> Result<Option<Heuristic>> {
        Err(Error::capability_unavailable("get_heuristic"))
    }
    async fn query_episodes_since(
        &self,
        _since: chrono::DateTime<Utc>,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        Err(Error::capability_unavailable("query_episodes_since"))
    }
    async fn query_episodes_by_metadata(
        &self,
        _key: &str,
        _value: &str,
        _limit: Option<usize>,
    ) -> Result<Vec<Episode>> {
        Err(Error::capability_unavailable("query_episodes_by_metadata"))
    }
    async fn store_embedding(&self, _id: &str, _embedding: Vec<f32>) -> Result<()> {
        Err(Error::capability_unavailable("store_embedding"))
    }
    async fn get_embedding(&self, _id: &str) -> Result<Option<Vec<f32>>> {
        Err(Error::capability_unavailable("get_embedding"))
    }
    async fn delete_embedding(&self, _id: &str) -> Result<bool> {
        Err(Error::capability_unavailable("delete_embedding"))
    }
    async fn store_embeddings_batch(&self, _embeddings: Vec<(String, Vec<f32>)>) -> Result<()> {
        Err(Error::capability_unavailable("store_embeddings_batch"))
    }
    async fn get_embeddings_batch(&self, _ids: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        Err(Error::capability_unavailable("get_embeddings_batch"))
    }
}

/// A running "process": one `SelfLearningMemory` over the two shared stores.
fn process(durable: &Arc<RevisionBackend>, cache: &Arc<RevisionBackend>) -> SelfLearningMemory {
    SelfLearningMemory::with_storage(
        MemoryConfig::default(),
        Arc::clone(durable) as Arc<dyn StorageBackend>,
        Arc::clone(cache) as Arc<dyn StorageBackend>,
    )
}

// ============================================================================
// Fixtures
// ============================================================================

fn create_pattern(success_rate: f32) -> Pattern {
    Pattern::ToolSequence {
        id: Uuid::new_v4(),
        tools: vec!["tool1".to_string(), "tool2".to_string()],
        context: TaskContext {
            domain: "web-api".to_string(),
            language: Some("rust".to_string()),
            framework: None,
            complexity: ComplexityLevel::Moderate,
            tags: vec!["rust".to_string()],
        },
        success_rate,
        avg_latency: chrono::Duration::milliseconds(100),
        occurrence_count: 5,
        effectiveness: do_memory_core::patterns::PatternEffectiveness::new(),
    }
}

fn recommend_context() -> TaskContext {
    TaskContext {
        domain: "web-api".to_string(),
        language: Some("rust".to_string()),
        framework: None,
        complexity: ComplexityLevel::Moderate,
        tags: vec!["rust".to_string()],
    }
}

async fn seed_patterns(memory: &SelfLearningMemory, patterns: &[Pattern]) {
    let mut map = memory.patterns_fallback().write().await;
    for pattern in patterns {
        map.insert(pattern.id(), pattern.clone());
    }
}

/// Two patterns at the same low base relevance, plus a high-relevance control:
/// only a learned contribution can lift one of the low ones to the top.
struct Fixture {
    durable: Arc<RevisionBackend>,
    cache: Arc<RevisionBackend>,
    p_high: Pattern,
    p_a: Pattern,
    p_b: Pattern,
}

impl Fixture {
    fn new() -> Self {
        Self {
            durable: Arc::new(RevisionBackend::default()),
            cache: Arc::new(RevisionBackend::default()),
            p_high: create_pattern(0.9),
            p_a: create_pattern(0.1),
            p_b: create_pattern(0.1),
        }
    }

    fn memory(&self) -> SelfLearningMemory {
        process(&self.durable, &self.cache)
    }

    async fn seed(&self, memory: &SelfLearningMemory) {
        seed_patterns(
            memory,
            &[self.p_high.clone(), self.p_a.clone(), self.p_b.clone()],
        )
        .await;
    }

    fn session(&self, episode_id: Uuid) -> RecommendationSession {
        RecommendationSession {
            session_id: Uuid::new_v4(),
            episode_id,
            timestamp: Utc::now(),
            recommended_pattern_ids: vec![self.p_a.id().to_string(), self.p_b.id().to_string()],
            recommended_playbook_ids: vec![],
        }
    }

    /// Feedback A: `p_a` applied, success.
    fn feedback_a(&self, session_id: Uuid) -> RecommendationFeedback {
        Self::feedback(session_id, &self.p_a)
    }

    /// Feedback B: `p_b` applied, success.
    fn feedback_b(&self, session_id: Uuid) -> RecommendationFeedback {
        Self::feedback(session_id, &self.p_b)
    }

    fn feedback(session_id: Uuid, pattern: &Pattern) -> RecommendationFeedback {
        RecommendationFeedback {
            session_id,
            applied_pattern_ids: vec![pattern.id().to_string()],
            consulted_episode_ids: vec![],
            outcome: TaskOutcome::Success {
                verdict: "done".to_string(),
                artifacts: vec![],
            },
            agent_rating: Some(0.9),
            revision: 0,
        }
    }

    /// The boost a single accepted contribution must produce for `pattern`.
    fn single_contribution_boost(
        session: &RecommendationSession,
        feedback: &RecommendationFeedback,
        pattern: &Pattern,
    ) -> f32 {
        RankingIndex::from_history(
            std::slice::from_ref(session),
            std::slice::from_ref(feedback),
        )
        .boost(&pattern.id().to_string())
    }
}

/// Seed A in both stores through the public API, so the row shape is exactly
/// what the memory layer writes.
async fn seed_feedback_a(
    memory: &SelfLearningMemory,
    session: &RecommendationSession,
    feedback: &RecommendationFeedback,
) {
    memory
        .record_recommendation_session_checked(session.clone())
        .await;
    memory
        .record_recommendation_feedback(feedback.clone())
        .await
        .expect("feedback A must be accepted");
}

/// Compare two learned weights without relying on exact float equality.
fn assert_boost_eq(actual: f32, expected: f32, message: &str) {
    assert!(
        (actual - expected).abs() < 1e-6,
        "{message}: expected {expected}, got {actual}"
    );
}

// ============================================================================
// AC-1: a partial replacement resolves to ONE accepted contribution
// ============================================================================

/// Turso takes the replacement, redb fails: the direct lookup and the cold
/// ranking rebuild must both credit B.
#[tokio::test]
async fn cache_failure_keeps_direct_read_and_ranking_on_the_same_revision() {
    // Arrange: A is accepted in both stores, then B replaces it with redb down.
    let fixture = Fixture::new();
    let memory = fixture.memory();
    fixture.seed(&memory).await;
    let episode_id = memory
        .start_episode(
            "Build an async REST API".to_string(),
            recommend_context(),
            do_memory_core::TaskType::CodeGeneration,
        )
        .await;
    let session = fixture.session(episode_id);
    let session_id = session.session_id;
    seed_feedback_a(&memory, &session, &fixture.feedback_a(session_id)).await;

    fixture.cache.fail_writes();
    let receipt = memory
        .record_recommendation_feedback_checked(fixture.feedback_b(session_id))
        .await
        .expect("the replacement must be accepted");
    assert_eq!(
        receipt,
        PersistenceReceipt::PartiallyPersisted {
            session_id,
            episode_id,
            failed_backends: vec!["redb".to_string()],
        },
        "the receipt must keep its partial-persistence semantics"
    );

    // Act: cold start — recommendations first, feedback lookup second.
    let restarted = fixture.memory();
    fixture.seed(&restarted).await;
    let recommended = restarted
        .recommend_patterns_for_task("Build an async REST API", recommend_context(), 3)
        .await
        .expect("recommendations must be served");
    let stored = restarted
        .get_recommendation_feedback(session_id)
        .await
        .expect("feedback must be resolvable after restart");

    // Assert: one contribution, named identically by both paths.
    assert_eq!(
        stored.applied_pattern_ids,
        vec![fixture.p_b.id().to_string()],
        "direct read must return the accepted replacement B"
    );
    assert_eq!(
        recommended[0].pattern.id(),
        fixture.p_b.id(),
        "ranking must credit the same contribution B, got order: {:?}",
        recommended
            .iter()
            .map(|r| r.pattern.id())
            .collect::<Vec<_>>()
    );
    assert!(
        restarted
            .learned_feedback_boost(&fixture.p_a.id().to_string())
            .await
            .abs()
            < f32::EPSILON,
        "the replaced contribution A must not be credited"
    );
    assert_boost_eq(
        restarted
            .learned_feedback_boost(&fixture.p_b.id().to_string())
            .await,
        Fixture::single_contribution_boost(&session, &stored, &fixture.p_b),
        "B must be counted exactly once",
    );
}

/// Turso fails and redb takes the replacement: the direct lookup must not fall
/// back to the stale Turso row.
#[tokio::test]
async fn durable_failure_keeps_direct_read_and_ranking_on_the_same_revision() {
    // Arrange
    let fixture = Fixture::new();
    let memory = fixture.memory();
    fixture.seed(&memory).await;
    let episode_id = memory
        .start_episode(
            "Build an async REST API".to_string(),
            recommend_context(),
            do_memory_core::TaskType::CodeGeneration,
        )
        .await;
    let session = fixture.session(episode_id);
    let session_id = session.session_id;
    seed_feedback_a(&memory, &session, &fixture.feedback_a(session_id)).await;

    fixture.durable.fail_writes();
    let receipt = memory
        .record_recommendation_feedback_checked(fixture.feedback_b(session_id))
        .await
        .expect("the replacement must be accepted");
    assert_eq!(
        receipt,
        PersistenceReceipt::PartiallyPersisted {
            session_id,
            episode_id,
            failed_backends: vec!["turso".to_string()],
        },
        "the receipt must name the backend that failed"
    );

    // Act
    let restarted = fixture.memory();
    fixture.seed(&restarted).await;
    let recommended = restarted
        .recommend_patterns_for_task("Build an async REST API", recommend_context(), 3)
        .await
        .expect("recommendations must be served");
    let stored = restarted
        .get_recommendation_feedback(session_id)
        .await
        .expect("feedback must be resolvable after restart");

    // Assert
    assert_eq!(
        stored.applied_pattern_ids,
        vec![fixture.p_b.id().to_string()],
        "the direct read must return the newer revision, not the stale Turso row"
    );
    assert_eq!(
        recommended[0].pattern.id(),
        fixture.p_b.id(),
        "ranking must credit the same contribution B"
    );
    assert!(
        restarted
            .learned_feedback_boost(&fixture.p_a.id().to_string())
            .await
            .abs()
            < f32::EPSILON,
        "the replaced contribution A must not be credited"
    );
}

// ============================================================================
// AC-2: repair, restart, repeat — no revert to A, no double count
// ============================================================================

/// Repair the failed store, restart again, and require the accepted
/// replacement to survive without being counted twice.
#[tokio::test]
async fn repairing_a_failed_cache_write_survives_restart_without_double_counting() {
    // Arrange: partial write (redb stale A), cold process, repair.
    let fixture = Fixture::new();
    let memory = fixture.memory();
    fixture.seed(&memory).await;
    let episode_id = memory
        .start_episode(
            "Build an async REST API".to_string(),
            recommend_context(),
            do_memory_core::TaskType::CodeGeneration,
        )
        .await;
    let session = fixture.session(episode_id);
    let session_id = session.session_id;
    seed_feedback_a(&memory, &session, &fixture.feedback_a(session_id)).await;

    fixture.cache.fail_writes();
    memory
        .record_recommendation_feedback_checked(fixture.feedback_b(session_id))
        .await
        .expect("partial replacement accepted");

    let restarted = fixture.memory();
    fixture.seed(&restarted).await;
    fixture.cache.repair_writes();

    // The cold process must already agree before any repair: recommendations
    // first, feedback lookup second.
    let pre_repair = restarted
        .recommend_patterns_for_task("Build an async REST API", recommend_context(), 3)
        .await
        .expect("recommendations must be served");
    let pre_repair_feedback = restarted
        .get_recommendation_feedback(session_id)
        .await
        .expect("feedback must be resolvable before the repair");
    assert_eq!(
        pre_repair[0].pattern.id(),
        fixture.p_b.id(),
        "ranking must credit B before the repair, not the stale cache row"
    );
    assert_eq!(
        pre_repair_feedback.applied_pattern_ids,
        vec![fixture.p_b.id().to_string()],
        "the direct read must agree with ranking before the repair"
    );

    // Act: repair the store that missed the replacement.
    let receipt = restarted
        .repair_recommendation_feedback(session_id)
        .await
        .expect("repair must succeed once the store is healthy");

    // Assert: the repair reports full persistence and both stores agree on B.
    assert_eq!(
        receipt,
        PersistenceReceipt::Persisted {
            session_id,
            episode_id,
        },
        "a repair with healthy stores must report Persisted"
    );
    assert_eq!(
        fixture
            .cache
            .stored_feedback(session_id)
            .expect("cache row")
            .applied_pattern_ids,
        vec![fixture.p_b.id().to_string()],
        "repair must copy the accepted revision into the store that failed"
    );

    // Restart again: the same contribution, once.
    let after_repair = fixture.memory();
    fixture.seed(&after_repair).await;
    let recommended = after_repair
        .recommend_patterns_for_task("Build an async REST API", recommend_context(), 3)
        .await
        .expect("recommendations must be served");
    let stored = after_repair
        .get_recommendation_feedback(session_id)
        .await
        .expect("feedback must be resolvable");

    assert_eq!(
        stored.applied_pattern_ids,
        vec![fixture.p_b.id().to_string()],
        "a repair must not revert to A"
    );
    assert_eq!(
        recommended[0].pattern.id(),
        fixture.p_b.id(),
        "ranking must still credit B after the repair and restart"
    );
    assert_boost_eq(
        after_repair
            .learned_feedback_boost(&fixture.p_b.id().to_string())
            .await,
        Fixture::single_contribution_boost(&session, &stored, &fixture.p_b),
        "the repaired session must contribute exactly once",
    );
}

/// The same replay in the other failure direction, and the repair is repeated
/// (idempotent): no revert, no second contribution.
#[tokio::test]
async fn repairing_a_failed_durable_write_is_idempotent_across_restarts() {
    // Arrange: partial write (Turso stale A), cold process, repair twice.
    let fixture = Fixture::new();
    let memory = fixture.memory();
    fixture.seed(&memory).await;
    let episode_id = memory
        .start_episode(
            "Build an async REST API".to_string(),
            recommend_context(),
            do_memory_core::TaskType::CodeGeneration,
        )
        .await;
    let session = fixture.session(episode_id);
    let session_id = session.session_id;
    seed_feedback_a(&memory, &session, &fixture.feedback_a(session_id)).await;

    fixture.durable.fail_writes();
    memory
        .record_recommendation_feedback_checked(fixture.feedback_b(session_id))
        .await
        .expect("partial replacement accepted");

    let restarted = fixture.memory();
    fixture.seed(&restarted).await;
    fixture.durable.repair_writes();

    // The cold process must already agree before any repair.
    let pre_repair = restarted
        .recommend_patterns_for_task("Build an async REST API", recommend_context(), 3)
        .await
        .expect("recommendations must be served");
    let pre_repair_feedback = restarted
        .get_recommendation_feedback(session_id)
        .await
        .expect("feedback must be resolvable before the repair");
    assert_eq!(
        pre_repair[0].pattern.id(),
        fixture.p_b.id(),
        "ranking must credit the replacement even though the durable write failed"
    );
    assert_eq!(
        pre_repair_feedback.applied_pattern_ids,
        vec![fixture.p_b.id().to_string()],
        "the direct read must not fall back to the stale durable row"
    );

    // Act
    let first = restarted
        .repair_recommendation_feedback(session_id)
        .await
        .expect("first repair");
    let second = restarted
        .repair_recommendation_feedback(session_id)
        .await
        .expect("repeated repair must stay a no-op success");

    // Assert: both repairs are full successes and the durable row is B.
    assert_eq!(
        first,
        PersistenceReceipt::Persisted {
            session_id,
            episode_id,
        }
    );
    assert_eq!(second, first, "repair must be idempotent");
    assert_eq!(
        fixture
            .durable
            .stored_feedback(session_id)
            .expect("durable row")
            .applied_pattern_ids,
        vec![fixture.p_b.id().to_string()],
        "the durable store must hold the accepted revision B"
    );

    // Restart again: still B, still counted once.
    let after_repair = fixture.memory();
    fixture.seed(&after_repair).await;
    let stored = after_repair
        .get_recommendation_feedback(session_id)
        .await
        .expect("feedback must be resolvable");
    assert_eq!(
        stored.applied_pattern_ids,
        vec![fixture.p_b.id().to_string()],
        "repeating the repair must not revert to A"
    );
    assert_boost_eq(
        after_repair
            .learned_feedback_boost(&fixture.p_b.id().to_string())
            .await,
        Fixture::single_contribution_boost(&session, &stored, &fixture.p_b),
        "repeating the repair must not double-count the session",
    );
}

// ============================================================================
// AC-3: legacy rows without ordering metadata
// ============================================================================

/// Legacy feedback (revision 0, written by a pre-fix process) stays readable
/// and contributes exactly once, identically through both paths.
#[tokio::test]
async fn legacy_feedback_without_ordering_metadata_is_read_once_per_session() {
    // Arrange: identical legacy rows in both stores, no ordering metadata.
    let fixture = Fixture::new();
    let memory = fixture.memory();
    fixture.seed(&memory).await;
    let episode_id = memory
        .start_episode(
            "Build an async REST API".to_string(),
            recommend_context(),
            do_memory_core::TaskType::CodeGeneration,
        )
        .await;
    let session = fixture.session(episode_id);
    let session_id = session.session_id;
    memory
        .record_recommendation_session_checked(session.clone())
        .await;
    let legacy = fixture.feedback_a(session_id);
    assert_eq!(
        legacy.revision,
        RecommendationFeedback::UNORDERED_REVISION,
        "precondition: the fixture must carry no ordering metadata"
    );
    fixture.durable.seed_feedback(legacy.clone());
    fixture.cache.seed_feedback(legacy.clone());

    // Act: cold start, recommendations before the lookup.
    let restarted = fixture.memory();
    fixture.seed(&restarted).await;
    let recommended = restarted
        .recommend_patterns_for_task("Build an async REST API", recommend_context(), 3)
        .await
        .expect("recommendations must be served");
    let stored = restarted
        .get_recommendation_feedback(session_id)
        .await
        .expect("legacy feedback must stay readable");

    // Assert
    assert_eq!(
        stored, legacy,
        "the legacy record must round-trip unchanged"
    );
    assert_eq!(
        recommended[0].pattern.id(),
        fixture.p_a.id(),
        "the legacy contribution must still lift its pattern"
    );
    assert_boost_eq(
        restarted
            .learned_feedback_boost(&fixture.p_a.id().to_string())
            .await,
        Fixture::single_contribution_boost(&session, &legacy, &fixture.p_a),
        "a legacy session must contribute exactly once",
    );
}

/// Legacy rows that disagree (both revision 0) are unrepairable by revision, so
/// the tie-break must still be the *same* one on both paths — the durable store
/// wins, exactly as the direct lookup always resolved it.
#[tokio::test]
async fn conflicting_legacy_rows_resolve_identically_on_both_paths() {
    // Arrange: durable holds A, cache holds B, both without ordering metadata.
    let fixture = Fixture::new();
    let memory = fixture.memory();
    fixture.seed(&memory).await;
    let episode_id = memory
        .start_episode(
            "Build an async REST API".to_string(),
            recommend_context(),
            do_memory_core::TaskType::CodeGeneration,
        )
        .await;
    let session = fixture.session(episode_id);
    let session_id = session.session_id;
    memory
        .record_recommendation_session_checked(session.clone())
        .await;
    let legacy_a = fixture.feedback_a(session_id);
    let legacy_b = fixture.feedback_b(session_id);
    fixture.durable.seed_feedback(legacy_a.clone());
    fixture.cache.seed_feedback(legacy_b);

    // Act
    let restarted = fixture.memory();
    fixture.seed(&restarted).await;
    let recommended = restarted
        .recommend_patterns_for_task("Build an async REST API", recommend_context(), 3)
        .await
        .expect("recommendations must be served");
    let stored = restarted
        .get_recommendation_feedback(session_id)
        .await
        .expect("feedback must be resolvable");

    // Assert: both readers picked the durable record, so they agree.
    assert_eq!(
        stored.applied_pattern_ids,
        vec![fixture.p_a.id().to_string()],
        "the durable legacy row must win the tie"
    );
    assert_eq!(
        recommended[0].pattern.id(),
        fixture.p_a.id(),
        "ranking must credit the same legacy row, not the cache's"
    );
    assert!(
        restarted
            .learned_feedback_boost(&fixture.p_b.id().to_string())
            .await
            .abs()
            < f32::EPSILON,
        "the losing legacy row must not be credited"
    );
}

// ============================================================================
// AC-3: receipt semantics are unchanged
// ============================================================================

/// Both backends healthy → `Persisted`; both failing → `PersistenceFailed`
/// naming both, and no feedback is persisted anywhere.
#[tokio::test]
async fn receipt_states_are_unchanged_by_the_revision_stamp() {
    // Arrange
    let fixture = Fixture::new();
    let memory = fixture.memory();
    fixture.seed(&memory).await;
    let episode_id = memory
        .start_episode(
            "Build an async REST API".to_string(),
            recommend_context(),
            do_memory_core::TaskType::CodeGeneration,
        )
        .await;
    let session = fixture.session(episode_id);
    let session_id = session.session_id;
    memory
        .record_recommendation_session_checked(session.clone())
        .await;

    // Act: healthy pair.
    let persisted = memory
        .record_recommendation_feedback_checked(fixture.feedback_a(session_id))
        .await
        .expect("feedback must be accepted");

    // Assert
    assert_eq!(
        persisted,
        PersistenceReceipt::Persisted {
            session_id,
            episode_id,
        }
    );

    // Act: both stores down.
    fixture.durable.fail_writes();
    fixture.cache.fail_writes();
    let failed = memory
        .record_recommendation_feedback_checked(fixture.feedback_b(session_id))
        .await
        .expect("the in-process tracker still accepts the replacement");

    // Assert
    assert_eq!(
        failed,
        PersistenceReceipt::PersistenceFailed {
            session_id,
            episode_id,
            failed_backends: vec!["turso".to_string(), "redb".to_string()],
        }
    );
    assert_eq!(
        fixture
            .durable
            .stored_feedback(session_id)
            .expect("durable row")
            .applied_pattern_ids,
        vec![fixture.p_a.id().to_string()],
        "a failed write must leave the previous durable row untouched"
    );
}
