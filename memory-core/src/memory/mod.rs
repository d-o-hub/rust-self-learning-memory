//! # Self Learning Memory
//!
//! Main orchestrator for the episodic learning system.
//!
//! Provides a complete learning cycle:
//! 1. **Start Episode** - Initialize task tracking
//! 2. **Log Steps** - Record execution steps
//! 3. **Complete Episode** - Analyze, score, reflect, and extract patterns
//! 4. **Retrieve Context** - Query relevant episodes and patterns
//!
//! ## Example
//!
//! ```no_run
//! use do_memory_core::memory::SelfLearningMemory;
//! use do_memory_core::{TaskContext, TaskType, TaskOutcome, ExecutionStep};
//!
//! #[tokio::main]
//! async fn main() {
//!     let memory = SelfLearningMemory::new();
//!
//!     // Start an episode
//!     let context = TaskContext::default();
//!     let episode_id = memory.start_episode(
//!         "Implement user authentication".to_string(),
//!         context,
//!         TaskType::CodeGeneration,
//!     ).await;
//!
//!     // Log execution steps
//!     let step = ExecutionStep::new(1, "read_file".to_string(), "Read config".to_string());
//!     memory.log_step(episode_id, step).await;
//!
//!     // Complete the episode
//!     let outcome = TaskOutcome::Success {
//!         verdict: "Authentication implemented successfully".to_string(),
//!         artifacts: vec!["auth.rs".to_string()],
//!     };
//!     memory.complete_episode(episode_id, outcome).await.unwrap();
//!
//!     // Retrieve relevant context for future tasks
//!     let relevant = memory.retrieve_relevant_context(
//!         "Add authorization logic".to_string(),
//!         TaskContext::default(),
//!         5,
//!     ).await;
//! }
//! ```

pub mod api;
pub mod attribution;
pub mod checkpoint;
mod completion;
mod completion_embedding;
mod completion_receipt;
pub(crate) mod durable_write_barrier;
pub mod durable_write_config;
pub mod durable_write_queue;
pub mod embedding_activation;
mod episode;
mod episode_cleanup;
mod episode_deletion;
mod episode_read;
mod eviction;
mod eviction_queue;
mod feedback_revision;
pub mod filters;
mod init;
mod learning;
#[cfg(test)]
#[path = "learning_write_tests.rs"]
mod learning_write_tests;
mod management;
#[cfg(test)]
#[path = "management_write_tests.rs"]
mod management_write_tests;
mod monitoring;
mod op_journal;
pub mod pattern_api;
mod pattern_search;
mod persistence;
pub mod playbook;
mod queries;
pub mod query_api;
mod ranking;
pub mod relationship_query;
mod relationships;
mod retrieval;
pub mod step_buffer;
mod tags;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "write_stub.rs"]
pub(super) mod write_stub;
pub use init::default_db_path;
pub mod types;
pub mod validation;

use crate::embeddings::SemanticService;
use crate::types::MemoryConfig;
use std::sync::Arc;

// Re-export completion receipts and durable-write queue types for the public API
pub use completion_receipt::{EpisodeCompletionReceipt, EpisodeDurability};
pub use durable_write_queue::{DurableWriteQueue, WriteQueueConfig, WriteQueueStats};
pub use eviction::{EvictionBackend, EvictionBackendFailure, EvictionOutcome};
pub use op_journal::{
    JournalEntry, JournalOpKind, JournalOutcome, OperationJournal, SharedJournal,
};
pub use pattern_search::{PatternSearchResult, ScoreBreakdown, SearchConfig};
pub use retrieval::playbooks_attributed::AttributedPlaybookRequest;
pub use retrieval::{ProvenancedRetrieval, RetrievalExecution};
pub use types::SelfLearningMemory;

impl Default for SelfLearningMemory {
    fn default() -> Self {
        Self::new()
    }
}

impl SelfLearningMemory {
    /// Create a new self-learning memory system with default configuration (in-memory only)
    #[must_use]
    pub fn new() -> Self {
        init::with_config(MemoryConfig::default())
    }

    /// Create a memory system with custom configuration (in-memory only)
    #[must_use]
    pub fn with_config(config: MemoryConfig) -> Self {
        init::with_config(config)
    }

    /// Create a memory system with storage backends
    pub fn with_storage(
        config: MemoryConfig,
        turso: Arc<dyn crate::storage::StorageBackend>,
        cache: Arc<dyn crate::storage::StorageBackend>,
    ) -> Self {
        init::with_storage(config, turso, cache)
    }

    /// Create memory with custom semantic config
    #[must_use]
    pub fn with_semantic_config(
        config: MemoryConfig,
        semantic_config: crate::embeddings::EmbeddingConfig,
    ) -> Self {
        init::with_semantic_config(config, semantic_config)
    }

    /// Enable async pattern extraction with a worker pool
    #[must_use]
    pub fn enable_async_extraction(
        self,
        queue_config: crate::learning::queue::QueueConfig,
    ) -> Self {
        init::enable_async_extraction(self, queue_config)
    }

    /// Start async pattern extraction workers
    pub async fn start_workers(&self) {
        init::start_workers(self).await;
    }

    /// Stop async workers gracefully.
    ///
    /// Drains the durable write queue first (remote durability), then the
    /// pattern extraction queue. Signals workers to shut down and waits for
    /// the queues to drain up to the given timeout. Returns `true` if both
    /// queues emptied within the timeout, `false` otherwise.
    pub async fn stop_workers(&self, timeout: std::time::Duration) -> bool {
        init::stop_workers(self, timeout).await
    }

    /// Enable the background durable write queue (#967).
    ///
    /// When enabled, `complete_episode` commits local state synchronously
    /// and persists to Turso through the bounded queue instead of blocking
    /// on the remote write. Has no effect without a Turso backend.
    #[must_use]
    pub fn enable_durable_writes(self, queue_config: WriteQueueConfig) -> Self {
        init::enable_durable_writes(self, queue_config)
    }

    /// Start the durable write worker (no-op unless the queue is enabled).
    pub fn start_durable_workers(&self) {
        init::start_durable_workers(self);
    }

    /// Snapshot of durable write queue statistics, if the queue is enabled.
    pub async fn durable_write_stats(&self) -> Option<WriteQueueStats> {
        match &self.durable_write_queue {
            Some(queue) => Some(queue.get_stats().await),
            None => None,
        }
    }

    /// Drain the durable write queue and surface permanent failures (#967).
    ///
    /// No-op success when the queue is not enabled. Used by CLI shutdown,
    /// tests, and operators that need the remote durability guarantee.
    ///
    /// # Errors
    ///
    /// Returns error on drain timeout or permanent write failures.
    pub async fn flush_durable_writes(
        &self,
        timeout: std::time::Duration,
    ) -> crate::error::Result<()> {
        match &self.durable_write_queue {
            Some(queue) => queue.flush(timeout).await,
            None => Ok(()),
        }
    }

    /// Get a reference to semantic service (if configured)
    #[must_use]
    pub fn semantic_service(&self) -> Option<&Arc<SemanticService>> {
        self.semantic_service.as_ref()
    }

    /// Get a reference to the batch configuration.
    ///
    /// Returns `Some(&BatchConfig)` if step batching is enabled,
    /// or `None` if batching is disabled.
    #[must_use]
    pub fn batch_config(&self) -> Option<&step_buffer::BatchConfig> {
        self.config.batch_config.as_ref()
    }

    /// Get the quality threshold for episode acceptance.
    ///
    /// Episodes with quality scores below this threshold are rejected
    /// during [`complete_episode()`](SelfLearningMemory::complete_episode).
    /// Value is between 0.0 and 1.0.
    #[must_use]
    pub fn quality_threshold(&self) -> f32 {
        self.config.quality_threshold
    }

    /// Get the storage backends for this memory system.
    ///
    /// Returns `(Option<Arc<dyn StorageBackend>>, Option<Arc<dyn StorageBackend>>)`
    /// where the first element is the primary storage and the second is the cache.
    #[must_use]
    pub fn storage_backends(
        &self,
    ) -> (
        Option<Arc<dyn crate::storage::StorageBackend>>,
        Option<Arc<dyn crate::storage::StorageBackend>>,
    ) {
        (self.turso_storage.clone(), self.cache_storage.clone())
    }
}

impl SelfLearningMemory {
    /// Get a reference to the semantic retriever
    #[must_use]
    pub fn semantic_retriever(&self) -> Option<&Arc<crate::retrieval::SemanticRetriever>> {
        self.semantic_retriever.as_ref()
    }
}
