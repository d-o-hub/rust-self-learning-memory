use crate::embeddings::{EmbeddingConfig, SemanticService};
use crate::episode::{Episode, EpisodeRelationship, PatternId};
use crate::extraction::PatternExtractor;
use crate::learning::LearningOrchestrator;
use crate::learning::queue::PatternExtractionQueue;
use crate::memory::attribution::{RankingIndex, RecommendationTracker};
use crate::memory::playbook::PlaybookGenerator;
use crate::monitoring::AgentMonitor;
use crate::patterns::extractors::HeuristicExtractor;
use crate::patterns::{Heuristic, Pattern};
use crate::pre_storage::{QualityAssessor, SalientExtractor};
use crate::procedural::ProceduralMemory;
use crate::security::audit::AuditLogger;
use crate::semantic::EpisodeSummary;
use crate::storage::StorageBackend;
use crate::types::emitter::EventEmitter;
use crate::types::{MemoryConfig, MemoryEvent};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{RwLock, Semaphore, broadcast};
use uuid::Uuid;

use super::step_buffer::StepBuffer;

/// Main self-learning memory system with semantic search capabilities.
///
/// `SelfLearningMemory` is the primary interface for episodic learning. It manages:
/// - **Episode lifecycle**: Create, track, and complete task executions
/// - **Pre-storage reasoning**: Quality assessment and salient feature extraction (`PREMem`)
/// - **Learning analysis**: Calculate rewards, generate reflections, extract patterns
/// - **Pattern storage**: Persist learnings to durable (Turso) and cache (redb) storage
/// - **Context retrieval**: Find relevant past episodes for new tasks using semantic search
/// - **Agent monitoring**: Track agent utilization, performance, and task completion rates
///
/// # Semantic Search
///
/// When available, `SelfLearningMemory` uses semantic embeddings to find
/// contextually relevant episodes:
/// - **Local provider**: Offline, privacy-preserving (default)
/// - **`OpenAI` provider**: Higher accuracy, requires API key
/// - **Fallback**: Automatic fallback chain (Local → `OpenAI` → Mock)
///
/// # Architecture
///
/// The system uses a dual-storage approach:
/// - **Turso (libSQL)**: Durable, queryable storage for long-term retention
/// - **redb**: Fast embedded cache for hot data and quick lookups
/// - **In-memory**: Fallback when external storage is not configured
///
/// # Learning Cycle
///
/// 1. **Start Episode** - [`start_episode()`](SelfLearningMemory::start_episode) creates a new task record
/// 2. **Log Steps** - [`log_step()`](SelfLearningMemory::log_step) tracks execution steps
/// 3. **Complete** - [`complete_episode()`](SelfLearningMemory::complete_episode) finalizes and analyzes
/// 4. **Retrieve** - [`retrieve_relevant_context()`](SelfLearningMemory::retrieve_relevant_context) queries for similar episodes
/// 5. **Monitor** - [`record_agent_execution()`](SelfLearningMemory::record_agent_execution) tracks agent performance
#[derive(Clone)]
pub struct SelfLearningMemory {
    /// Configuration
    pub(super) config: MemoryConfig,
    /// Quality assessor for pre-storage reasoning
    pub(super) quality_assessor: QualityAssessor,
    /// Salient feature extractor for pre-storage reasoning
    pub(super) salient_extractor: SalientExtractor,
    /// Learning-cycle coordinator (reward, reflection, pattern dispatch)
    pub(super) learning: LearningOrchestrator,
    /// Pattern extractor
    pub(super) pattern_extractor: PatternExtractor,
    /// Heuristic extractor
    pub(super) heuristic_extractor: HeuristicExtractor,
    /// Agent monitoring system
    pub(super) agent_monitor: AgentMonitor,
    /// Durable storage backend (Turso)
    pub(super) turso_storage: Option<Arc<dyn StorageBackend>>,
    /// Cache storage backend (redb)
    pub(super) cache_storage: Option<Arc<dyn StorageBackend>>,
    /// In-memory fallback for episodes (used when no storage configured)
    /// Uses `Arc<Episode>` to avoid cloning when sharing episodes across operations
    pub(super) episodes_fallback: Arc<RwLock<HashMap<Uuid, Arc<Episode>>>>,
    /// In-memory fallback for patterns (used when no storage configured)
    pub(super) patterns_fallback: Arc<RwLock<HashMap<PatternId, Pattern>>>,
    /// In-memory fallback for heuristics (used when no storage configured)
    pub(super) heuristics_fallback: Arc<RwLock<HashMap<Uuid, Heuristic>>>,
    /// In-memory fallback for procedural memory (used when no storage configured)
    pub(super) procedural_fallback: Arc<RwLock<HashMap<Uuid, ProceduralMemory>>>,
    /// In-memory fallback for relationships (used when no storage configured)
    pub(super) relationships_fallback: Arc<RwLock<HashMap<Uuid, EpisodeRelationship>>>,
    /// Async pattern extraction queue (optional)
    pub(super) pattern_queue: Option<Arc<PatternExtractionQueue>>,
    /// Background durable write queue for Turso (optional, #967)
    pub(super) durable_write_queue: Option<Arc<super::durable_write_queue::DurableWriteQueue>>,
    /// Step buffers for batching I/O operations
    pub(super) step_buffers: Arc<RwLock<HashMap<Uuid, StepBuffer>>>,
    /// Semaphore to limit concurrent cache operations and prevent async runtime blocking
    #[allow(dead_code)] // API reserve: for rate limiting in future cache operations
    pub(super) cache_semaphore: Arc<Semaphore>,
    /// Semaphore to limit concurrent CloudEvents emission tasks
    pub(super) event_emitter_semaphore: Arc<Semaphore>,

    // Phase 2 (GENESIS) - Capacity management
    /// Capacity manager for episodic storage with eviction policies
    pub(super) capacity_manager: Option<crate::episode::CapacityManager>,

    // Phase 2 (GENESIS) - Semantic summarization
    /// Semantic summarizer for episode compression
    pub(super) semantic_summarizer: Option<crate::semantic::SemanticSummarizer>,

    // Phase 3 (Spatiotemporal) - Hierarchical retrieval and indexing
    /// Spatiotemporal index for domain -> `task_type` -> temporal clustering
    pub(super) spatiotemporal_index:
        Option<Arc<RwLock<crate::spatiotemporal::SpatiotemporalIndex>>>,
    /// Hierarchical retriever for efficient episode search
    pub(super) hierarchical_retriever: Option<crate::spatiotemporal::HierarchicalRetriever>,
    /// Diversity maximizer using MMR for result set optimization
    pub(super) diversity_maximizer: Option<crate::spatiotemporal::DiversityMaximizer>,
    /// ANN-backed semantic retriever for hybrid search
    pub(super) semantic_retriever: Option<Arc<crate::retrieval::SemanticRetriever>>,
    /// Context-aware embeddings for task-specific similarity (future)
    #[allow(dead_code)] // Future feature: context-aware embedding integration (Phase 3)
    pub(super) context_aware_embeddings: Option<crate::spatiotemporal::ContextAwareEmbeddings>,

    // Semantic Search Integration
    /// Semantic service for embedding generation and search
    pub(super) semantic_service: Option<Arc<SemanticService>>,
    /// Configuration for semantic search
    pub(super) semantic_config: EmbeddingConfig,
    /// Runtime embedding activation slot — swapped atomically by
    /// [`Self::activate_semantic_service`].
    ///
    /// Holds the whole activation snapshot (service + revision + identity +
    /// reindex flag) so readers observe either the previous or the next
    /// activation, never a half-installed one. Async readers clone the snapshot
    /// and drop the guard before awaiting any provider call; the synchronous
    /// cache-identity projection uses a non-blocking read (see
    /// [`Self::effective_provider_identity`]). The struct derives `Clone`, so
    /// the `Arc` wrapper makes cloning cheap.
    pub(super) active_embedding:
        Arc<tokio::sync::RwLock<Option<crate::embeddings::EmbeddingActivation>>>,

    // v0.1.12: Query Caching
    /// Query cache for retrieval performance (LRU + TTL)
    pub(super) query_cache: Arc<crate::retrieval::QueryCache>,
    /// Single-flight gate for concurrent cold-corpus backfills (issue #1448)
    pub(super) backfill_flights: Arc<super::retrieval::backfill::BackfillFlights>,
    /// Episodes whose last write did not reach every tier (issue #1422)
    pub(super) pending_repairs: Arc<RwLock<std::collections::HashSet<Uuid>>>,

    // Phase 3 (DBSCAN) - Anomaly Detection
    /// DBSCAN anomaly detector for identifying unusual episodes
    #[allow(dead_code)] // Stored for anomaly detection integration (Phase 3)
    pub(super) dbscan_detector: crate::patterns::DBSCANAnomalyDetector,

    // Security - Audit logging
    /// Audit logger for security compliance and incident investigation
    pub(super) audit_logger: AuditLogger,

    // ADR-044 Feature 1 - Playbook Generation
    /// Playbook generator for synthesizing actionable playbooks
    pub(super) playbook_generator: PlaybookGenerator,
    /// Cache for episode summaries (ADR-044: persist semantic summary)
    pub(super) summaries_fallback: Arc<RwLock<HashMap<Uuid, EpisodeSummary>>>,

    // ADR-044 Feature 2 - Recommendation Attribution
    /// Tracker for recommendation sessions and feedback
    pub(super) recommendation_tracker: RecommendationTracker,

    // ADR-082 - Feedback-to-ranking adaptation
    /// Derived per-pattern learned weights re-ranking pattern recommendations.
    /// Pure deterministic function of durable history; rebuilt on demand.
    pub(super) ranking_index: Arc<tokio::sync::RwLock<RankingIndex>>,
    /// Whether `ranking_index` has been loaded from durable history once.
    pub(super) ranking_loaded: Arc<std::sync::atomic::AtomicBool>,

    // Event Broadcasting (WG-103)
    /// Event broadcast channel sender for lifecycle notifications
    pub(super) event_sender: broadcast::Sender<MemoryEvent>,

    // CloudEvents EventEmitter (WG-149)
    /// External event emitter for CloudEvents interoperability.
    /// Uses NoOpEmitter by default (zero overhead) unless configured.
    pub(super) event_emitter: Arc<dyn EventEmitter>,

    // S1.4b — capacity eviction partial-failure reconciliation
    /// Identity-stamped queue of backend delete failures awaiting retry (#1381)
    pub(super) eviction_failures: Arc<super::eviction_queue::EvictionFailureQueue>,

    // F4.2 — durable operation journal (eviction / delete intents)
    /// Append-only journal for multi-backend repair
    pub(super) op_journal: super::op_journal::SharedJournal,
}

impl SelfLearningMemory {
    /// Subscribe to memory lifecycle events.
    ///
    /// Returns a broadcast receiver that gets notified when episodes are
    /// created, completed, or garbage collected.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use do_memory_core::memory::SelfLearningMemory;
    ///
    /// let memory = SelfLearningMemory::new();
    /// let mut receiver = memory.subscribe();
    ///
    /// // In an async task, receive events
    /// // while let Ok(event) = receiver.recv().await {
    /// //     println!("Got event: {:?}", event);
    /// // }
    /// ```
    pub fn subscribe(&self) -> broadcast::Receiver<MemoryEvent> {
        self.event_sender.subscribe()
    }

    /// Emit a memory event to all subscribers.
    ///
    /// Kept for backward compatibility; lifecycle methods now use
    /// [`emit_event_with_cloud`](Self::emit_event_with_cloud) (WG-163, ADR-055).
    #[allow(dead_code)] // retained for downstream callers that don't need CloudEvents
    pub(super) fn emit_event(&self, event: MemoryEvent) {
        // Ignore send errors (happens when no receivers)
        let _ = self.event_sender.send(event);
    }
    /// Get a reference to the in-memory patterns fallback storage.
    #[must_use]
    pub fn patterns_fallback(&self) -> &Arc<RwLock<HashMap<PatternId, Pattern>>> {
        &self.patterns_fallback
    }

    /// Emit a memory event to both internal subscribers and the external event emitter.
    ///
    /// This sends the event through the broadcast channel for internal subscribers
    /// and concurrently emits it as a CloudEvent to the configured external emitter.
    /// External emission is fire-and-forget with backpressure: if the semaphore
    /// is exhausted the event is dropped with a warning rather than unbounded queuing.
    ///
    /// # Panics
    ///
    /// Panics if called outside of a Tokio runtime context.
    pub(super) fn emit_event_with_cloud(&self, event: MemoryEvent) {
        // Internal broadcast (existing behavior)
        let _ = self.event_sender.send(event.clone());

        // External CloudEvents emission with backpressure.
        // Uses try_acquire_owned to avoid blocking — if the semaphore is
        // exhausted the event is dropped with a logged warning instead of
        // unbounded queuing.
        let Ok(permit) = self.event_emitter_semaphore.clone().try_acquire_owned() else {
            tracing::warn!(
                "Event emitter semaphore exhausted, dropping CloudEvent for {:?}",
                event.entity_id()
            );
            return;
        };

        let emitter = self.event_emitter.clone();
        tokio::spawn(async move {
            let cloud_event = crate::types::emitter::CloudEvent::from_memory_event(&event);
            if let Err(e) = emitter.emit(cloud_event).await {
                tracing::warn!(
                    error = %e,
                    "Failed to emit CloudEvent for {:?}",
                    event.entity_id()
                );
            }
            // Permit is dropped here, releasing the semaphore slot
            drop(permit);
        });
    }
}
