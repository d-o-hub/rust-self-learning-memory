//! The backend double the backup tests drive on purpose.
//!
//! The guards in `export.rs` and `restore.rs` exist for backends this workspace
//! does not ship: one that cannot page, one that repeats a page, one that pages
//! forever, one that cannot read its whole store in one pass (or reads it
//! wrongly), one whose writes fail, one whose reads fail for a single record,
//! and one that already holds a record the archive offers. Testing them with a
//! real store is impossible, so this double answers exactly as much of
//! [`StorageBackend`] as those paths touch — and counts every read and write, so
//! a test can assert that an export scanned once and that a preview wrote
//! nothing.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use do_memory_core::{
    Episode, Error, Heuristic, MAX_QUERY_LIMIT, MemoryConfig, Pattern, PatternEffectiveness,
    PatternScan, RejectedPattern, SelfLearningMemory, StorageBackend, StorageBackendCapabilities,
    TaskContext, TaskType,
};
use uuid::Uuid;

use super::commands::plan_create;
use super::types::BackupFormat;
use crate::config::Config;

/// How the double should answer the episode queries.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Behaviour {
    /// Paged query reports `CapabilityUnavailable`; the window holds `records`.
    CannotPage { records: usize },
    /// Every page is identical, so the keyset loop never advances.
    RepeatsTheSamePage,
    /// Every page advances forever.
    PagesForever,
    /// The paged query fails.
    PagedQueryFails,
    /// Paged query works and the store is empty.
    Empty,
    /// The store holds a pattern row the backend cannot decode.
    UnreadablePattern,
    /// Paged query works: `records` rows, one per page, each with its own id.
    PagesOneAtATime { records: usize },
}

/// The double's answer to the single-pass store read (issue #1386).
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Scan {
    /// The trait default: this backend cannot read its whole store in one pass.
    Unsupported,
    /// One pass over `records` rows.
    Supported { records: usize },
    /// A broken read that hands back one episode id twice.
    RepeatsAnId,
    /// The read fails outright: a broken backend, not a missing capability.
    Fails,
}

/// A backend that answers a scripted contract and counts what it was asked.
pub(super) struct Stub {
    pub(super) behaviour: Behaviour,
    pub(super) scan: Scan,
    /// Episode IDs `get_episode` answers with a record.
    pub(super) holds_episodes: Vec<Uuid>,
    /// Pattern IDs `get_pattern` answers with a record.
    pub(super) holds_patterns: Vec<Uuid>,
    /// Record whose read fails instead of answering: the undecided read.
    pub(super) unreadable_episode: Option<Uuid>,
    /// Pattern whose read fails instead of answering: the undecided read.
    pub(super) unreadable_pattern: Option<Uuid>,
    pub(super) episode_reads: AtomicUsize,
    pub(super) pattern_reads: AtomicUsize,
    pub(super) episode_writes: AtomicUsize,
    pub(super) pattern_writes: AtomicUsize,
    pub(super) paged_calls: AtomicUsize,
    pub(super) fail_writes: bool,
}

impl Stub {
    pub(super) fn new(behaviour: Behaviour, scan: Scan) -> Self {
        Self {
            behaviour,
            scan,
            holds_episodes: Vec::new(),
            holds_patterns: Vec::new(),
            unreadable_episode: None,
            unreadable_pattern: None,
            episode_reads: AtomicUsize::new(0),
            pattern_reads: AtomicUsize::new(0),
            episode_writes: AtomicUsize::new(0),
            pattern_writes: AtomicUsize::new(0),
            paged_calls: AtomicUsize::new(0),
            fail_writes: false,
        }
    }

    /// Hold these records, so a restore sees them as conflicts.
    #[must_use]
    pub(super) fn holding(mut self, episodes: Vec<Uuid>, patterns: Vec<Uuid>) -> Self {
        self.holds_episodes = episodes;
        self.holds_patterns = patterns;
        self
    }

    /// Refuse the episode read, as an outage would.
    #[must_use]
    pub(super) fn unable_to_read_episode(mut self, id: Uuid) -> Self {
        self.unreadable_episode = Some(id);
        self
    }

    /// Refuse the pattern read, as an outage would.
    #[must_use]
    pub(super) fn unable_to_read_pattern(mut self, id: Uuid) -> Self {
        self.unreadable_pattern = Some(id);
        self
    }

    /// Refuse every write.
    #[must_use]
    pub(super) fn refusing_writes(mut self) -> Self {
        self.fail_writes = true;
        self
    }
}

#[async_trait]
impl StorageBackend for Stub {
    async fn store_episode(&self, _episode: &Episode) -> do_memory_core::Result<()> {
        self.episode_writes.fetch_add(1, Ordering::SeqCst);
        if self.fail_writes {
            return Err(Error::Storage("stub refused the episode write".to_string()));
        }
        Ok(())
    }

    async fn store_pattern(&self, _pattern: &Pattern) -> do_memory_core::Result<()> {
        self.pattern_writes.fetch_add(1, Ordering::SeqCst);
        if self.fail_writes {
            return Err(Error::Storage("stub refused the pattern write".to_string()));
        }
        Ok(())
    }

    async fn get_episode(&self, id: Uuid) -> do_memory_core::Result<Option<Episode>> {
        self.episode_reads.fetch_add(1, Ordering::SeqCst);
        if self.unreadable_episode == Some(id) {
            return Err(Error::Storage(format!("stub cannot read episode {id}")));
        }
        Ok(self.holds_episodes.contains(&id).then(|| held_episode(id)))
    }

    async fn get_pattern(
        &self,
        id: do_memory_core::PatternId,
    ) -> do_memory_core::Result<Option<Pattern>> {
        self.pattern_reads.fetch_add(1, Ordering::SeqCst);
        if self.unreadable_pattern == Some(id) {
            return Err(Error::Storage(format!("stub cannot read pattern {id}")));
        }
        Ok(self.holds_patterns.contains(&id).then(|| held_pattern(id)))
    }

    async fn delete_episode(&self, _id: Uuid) -> do_memory_core::Result<()> {
        Ok(())
    }

    async fn store_heuristic(&self, _heuristic: &Heuristic) -> do_memory_core::Result<()> {
        Ok(())
    }

    async fn get_heuristic(&self, _id: Uuid) -> do_memory_core::Result<Option<Heuristic>> {
        Ok(None)
    }

    async fn query_episodes_since(
        &self,
        _since: chrono::DateTime<chrono::Utc>,
        limit: Option<usize>,
    ) -> do_memory_core::Result<Vec<Episode>> {
        let requested = limit.unwrap_or(100).min(MAX_QUERY_LIMIT);
        let records = match self.behaviour {
            Behaviour::CannotPage { records } => records,
            _ => 0,
        };
        let mut episodes = Vec::new();
        for _ in 0..records.min(requested) {
            episodes.push(episode());
        }
        Ok(episodes)
    }

    async fn query_episodes_modified_since_paged(
        &self,
        _since: chrono::DateTime<chrono::Utc>,
        cursor: Option<(chrono::DateTime<chrono::Utc>, Uuid)>,
        _limit: Option<usize>,
    ) -> do_memory_core::Result<Vec<(Episode, chrono::DateTime<chrono::Utc>)>> {
        self.paged_calls.fetch_add(1, Ordering::SeqCst);
        match self.behaviour {
            Behaviour::CannotPage { .. } => Err(Error::capability_unavailable("paged query")),
            Behaviour::PagedQueryFails => {
                Err(Error::Storage("stub paged query failed".to_string()))
            }
            Behaviour::Empty | Behaviour::UnreadablePattern => Ok(Vec::new()),
            Behaviour::RepeatsTheSamePage => {
                let mut repeated = episode();
                repeated.episode_id = Uuid::nil();
                Ok(vec![(repeated, chrono::DateTime::<chrono::Utc>::default())])
            }
            Behaviour::PagesForever => {
                // A new tuple every time, so only the page ceiling stops it.
                let offset = cursor.map(|(at, _)| at).unwrap_or_else(chrono::Utc::now);
                Ok(vec![(episode(), offset + chrono::Duration::seconds(1))])
            }
            Behaviour::PagesOneAtATime { records } => {
                // Row `i` sits at epoch + i seconds, so the cursor names the next row.
                let next = cursor.map_or(0, |(at, _)| {
                    usize::try_from(at.timestamp()).unwrap_or(usize::MAX) + 1
                });
                if next >= records {
                    return Ok(Vec::new());
                }
                #[expect(clippy::cast_possible_wrap)]
                let at = chrono::DateTime::<chrono::Utc>::from_timestamp(next as i64, 0)
                    .unwrap_or_default();
                let mut row = episode();
                row.episode_id = Uuid::from_u128(next as u128 + 1);
                Ok(vec![(row, at)])
            }
        }
    }

    async fn scan_all_episodes(&self) -> do_memory_core::Result<Vec<Episode>> {
        match self.scan {
            Scan::Unsupported => Err(Error::capability_unavailable("scan_all_episodes")),
            Scan::Supported { records } => Ok((0..records).map(|_| episode()).collect()),
            Scan::RepeatsAnId => {
                let repeated = episode();
                Ok(vec![repeated.clone(), repeated])
            }
            Scan::Fails => Err(Error::Storage("stub scan failed".to_string())),
        }
    }

    async fn query_episodes_by_metadata(
        &self,
        _key: &str,
        _value: &str,
        _limit: Option<usize>,
    ) -> do_memory_core::Result<Vec<Episode>> {
        Ok(Vec::new())
    }

    async fn store_embedding(&self, _id: &str, _embedding: Vec<f32>) -> do_memory_core::Result<()> {
        Ok(())
    }

    async fn get_embedding(&self, _id: &str) -> do_memory_core::Result<Option<Vec<f32>>> {
        Ok(None)
    }

    async fn delete_embedding(&self, _id: &str) -> do_memory_core::Result<bool> {
        Ok(false)
    }

    async fn store_embeddings_batch(
        &self,
        _embeddings: Vec<(String, Vec<f32>)>,
    ) -> do_memory_core::Result<()> {
        Ok(())
    }

    async fn get_embeddings_batch(
        &self,
        ids: &[String],
    ) -> do_memory_core::Result<Vec<Option<Vec<f32>>>> {
        Ok(vec![None; ids.len()])
    }

    async fn scan_all_patterns(&self) -> do_memory_core::Result<PatternScan> {
        let mut scan = PatternScan::new();
        if self.behaviour == Behaviour::UnreadablePattern {
            scan.rejected.push(RejectedPattern::new(
                "stale-row",
                "postcard: unexpected end of input",
            ));
        }
        Ok(scan)
    }
}

impl StorageBackendCapabilities for Stub {}

/// A plain episode, the record every export fixture is built from.
pub(super) fn episode() -> Episode {
    Episode::new(
        "a task".to_string(),
        TaskContext::default(),
        TaskType::Testing,
    )
}

/// The record `id` names, as a backend holding it would return it.
pub(super) fn held_episode(id: Uuid) -> Episode {
    let mut episode = episode();
    episode.episode_id = id;
    episode.task_description = format!("held episode {id}");
    episode
}

/// The pattern `id` names, as a backend holding it would return it.
pub(super) fn held_pattern(id: Uuid) -> Pattern {
    Pattern::ContextPattern {
        id,
        context_features: Vec::new(),
        recommended_approach: format!("held pattern {id}"),
        evidence: Vec::new(),
        success_rate: 0.5,
        effectiveness: PatternEffectiveness::default(),
    }
}

/// A memory whose durable and cache slots are the same handle.
pub(super) fn memory_with(stub: Arc<Stub>) -> SelfLearningMemory {
    memory_over(Arc::clone(&stub), stub)
}

/// A memory with two distinct handles, as a Turso-plus-redb deployment has.
pub(super) fn memory_over(durable: Arc<Stub>, cache: Arc<Stub>) -> SelfLearningMemory {
    SelfLearningMemory::with_storage(
        MemoryConfig {
            quality_threshold: 0.0,
            batch_config: None,
            ..MemoryConfig::default()
        },
        durable,
        cache,
    )
}

pub(super) fn stub(behaviour: Behaviour) -> Arc<Stub> {
    stub_with(behaviour, Scan::Unsupported)
}

pub(super) fn stub_with(behaviour: Behaviour, scan: Scan) -> Arc<Stub> {
    Arc::new(Stub::new(behaviour, scan))
}

/// A private scratch directory inside the build tree.
pub(super) fn scratch() -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("target")
        .join("backup-archive-stub")
        .join(Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

pub(super) async fn export(behaviour: Behaviour) -> anyhow::Result<super::types::BackupResult> {
    export_with(stub(behaviour)).await
}

pub(super) async fn export_with(stub: Arc<Stub>) -> anyhow::Result<super::types::BackupResult> {
    plan_create(
        &memory_with(stub),
        &Config::default(),
        scratch(),
        BackupFormat::Json,
        false,
        true,
    )
    .await
}
