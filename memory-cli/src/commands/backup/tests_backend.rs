//! Export and restore against a backend that misbehaves on purpose.
//!
//! The guards in `export.rs` exist for backends this workspace does not ship:
//! one that cannot page, one that repeats a page, one that pages forever, and
//! one whose writes fail. Testing them with a real store is impossible, so this
//! double answers exactly as much of [`StorageBackend`] as those paths touch.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use do_memory_core::{
    Episode, Error, Heuristic, MAX_QUERY_LIMIT, MemoryConfig, Pattern, PatternScan,
    RejectedPattern, SelfLearningMemory, StorageBackend, StorageBackendCapabilities, TaskContext,
    TaskType,
};
use uuid::Uuid;

use super::commands::{plan_create, restore_backup};
use super::types::BackupFormat;
use crate::config::Config;
use crate::output::OutputFormat;

/// How the double should answer the episode queries.
#[derive(Clone, Copy, PartialEq)]
enum Behaviour {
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
enum Scan {
    /// The trait default: this backend cannot read its whole store in one pass.
    Unsupported,
    /// One pass over `records` rows.
    Supported { records: usize },
    /// A broken read that hands back one episode id twice.
    RepeatsAnId,
}

struct Stub {
    behaviour: Behaviour,
    scan: Scan,
    episode_writes: AtomicUsize,
    pattern_writes: AtomicUsize,
    paged_calls: AtomicUsize,
    fail_writes: bool,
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

    async fn get_episode(&self, _id: Uuid) -> do_memory_core::Result<Option<Episode>> {
        Ok(None)
    }

    async fn get_pattern(
        &self,
        _id: do_memory_core::PatternId,
    ) -> do_memory_core::Result<Option<Pattern>> {
        Ok(None)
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

fn episode() -> Episode {
    Episode::new(
        "a task".to_string(),
        TaskContext::default(),
        TaskType::Testing,
    )
}

fn memory_with(stub: Arc<Stub>) -> SelfLearningMemory {
    let backend: Arc<dyn StorageBackend> = stub;
    SelfLearningMemory::with_storage(
        MemoryConfig {
            quality_threshold: 0.0,
            batch_config: None,
            ..MemoryConfig::default()
        },
        Arc::clone(&backend),
        backend,
    )
}

fn stub(behaviour: Behaviour) -> Arc<Stub> {
    stub_with(behaviour, Scan::Unsupported)
}

fn stub_with(behaviour: Behaviour, scan: Scan) -> Arc<Stub> {
    Arc::new(Stub {
        behaviour,
        scan,
        episode_writes: AtomicUsize::new(0),
        pattern_writes: AtomicUsize::new(0),
        paged_calls: AtomicUsize::new(0),
        fail_writes: false,
    })
}

fn scratch() -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("target")
        .join("backup-archive-stub")
        .join(Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

async fn export(behaviour: Behaviour) -> anyhow::Result<super::types::BackupResult> {
    export_with(stub(behaviour)).await
}

async fn export_with(stub: Arc<Stub>) -> anyhow::Result<super::types::BackupResult> {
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

/// A backend without the single-pass read must still export through the keyset
/// loop, which is the fallback Turso and every older backend keeps (#1386).
#[tokio::test]
async fn an_export_pages_when_the_backend_cannot_scan() {
    let stub = stub_with(Behaviour::PagesOneAtATime { records: 3 }, Scan::Unsupported);
    let exported = export_with(Arc::clone(&stub))
        .await
        .expect("a backend that only pages still exports");

    assert_eq!(exported.episodes_count, 3);
    assert!(
        stub.paged_calls.load(Ordering::SeqCst) > 0,
        "the keyset loop must run"
    );
}

/// A backend with the single-pass read is exported with it, and the paged loop
/// that decoded the store once per page must not run at all (#1386).
#[tokio::test]
async fn an_export_uses_one_scan_when_the_backend_supports_it() {
    let stub = stub_with(Behaviour::Empty, Scan::Supported { records: 4 });
    let exported = export_with(Arc::clone(&stub))
        .await
        .expect("a single-pass backend exports");

    assert_eq!(exported.episodes_count, 4);
    assert_eq!(
        stub.paged_calls.load(Ordering::SeqCst),
        0,
        "the paged loop must not run when the backend can scan"
    );
}

/// A scan that returns one id twice would ship an archive that cannot be
/// verified, so the export refuses it and writes nothing.
#[tokio::test]
async fn an_export_refuses_a_scan_that_repeats_an_episode_id() {
    let dir = scratch();
    let archive = dir.join("duplicates.json");
    let stub = stub_with(Behaviour::Empty, Scan::RepeatsAnId);

    let error = plan_create(
        &memory_with(stub),
        &Config::default(),
        archive.clone(),
        BackupFormat::Json,
        false,
        false,
    )
    .await
    .expect_err("a duplicate episode id must not be published");

    assert!(error.to_string().contains("duplicate"), "{error}");
    assert!(!archive.exists(), "a refused export must write no archive");
}

#[tokio::test]
async fn an_export_accepts_a_window_that_is_not_full() {
    let exported = export(Behaviour::CannotPage { records: 3 })
        .await
        .expect("a short window is complete");
    assert_eq!(exported.episodes_count, 3);
}

#[tokio::test]
async fn an_export_refuses_a_full_window_from_a_backend_that_cannot_page() {
    let error = export(Behaviour::CannotPage {
        records: MAX_QUERY_LIMIT,
    })
    .await
    .expect_err("a full window may be truncated");
    assert!(
        error.to_string().contains("cannot page"),
        "unexpected error: {error}"
    );
}

#[tokio::test]
async fn an_export_refuses_a_repeated_page_and_the_page_ceiling() {
    let repeated = export(Behaviour::RepeatsTheSamePage)
        .await
        .expect_err("a page that never advances is a loop");
    assert!(
        repeated.to_string().contains("same page twice"),
        "unexpected error: {repeated}"
    );

    let forever = export(Behaviour::PagesForever)
        .await
        .expect_err("the page ceiling stops an endless backend");
    assert!(
        forever.to_string().contains("pages"),
        "unexpected error: {forever}"
    );
}

#[tokio::test]
async fn an_export_reports_a_paged_query_failure() {
    let error = export(Behaviour::PagedQueryFails)
        .await
        .expect_err("a failing backend is reported");
    assert!(
        format!("{error:#}").contains("query episodes"),
        "unexpected error: {error:#}"
    );
}

#[tokio::test]
async fn a_restore_reports_store_failures_and_a_nonzero_exit() {
    let dir = scratch();
    let stub = Arc::new(Stub {
        behaviour: Behaviour::Empty,
        scan: Scan::Unsupported,
        episode_writes: AtomicUsize::new(0),
        pattern_writes: AtomicUsize::new(0),
        paged_calls: AtomicUsize::new(0),
        fail_writes: true,
    });
    let memory = memory_with(stub);

    let archive = dir.join("failing.json");
    let record = episode();
    let mut archive_body = super::archive::Archive::new(
        Uuid::new_v4(),
        BackupFormat::Json,
        false,
        vec![record],
        vec![super::tests_archive::pattern(vec![])],
    );
    std::fs::write(
        &archive,
        archive_body
            .encode(BackupFormat::Json, false)
            .expect("encode"),
    )
    .expect("write archive");
    let id = archive_body.header.take().expect("envelope").backup_id;

    let error = restore_backup(
        &memory,
        &Config::default(),
        OutputFormat::Json,
        archive,
        id.to_string(),
        false,
        false,
    )
    .await
    .expect_err("a failed write must not look like success");
    assert!(
        error.to_string().contains("error(s)"),
        "unexpected error: {error}"
    );
}

/// The double is test support, but its answers are part of the contract the
/// failing paths rely on; exercise each one so the support code is not dead
/// weight in the coverage report.
#[tokio::test]
async fn the_double_answers_every_implemented_method() {
    let stub = stub(Behaviour::Empty);
    let record = episode();
    let pattern = super::tests_archive::pattern(vec![]);

    stub.store_episode(&record).await.expect("store episode");
    stub.store_pattern(&pattern).await.expect("store pattern");
    assert!(
        stub.get_episode(record.episode_id)
            .await
            .expect("get episode")
            .is_none()
    );
    assert!(
        stub.get_pattern(pattern.id())
            .await
            .expect("get pattern")
            .is_none()
    );
    stub.delete_episode(record.episode_id)
        .await
        .expect("delete episode");
    stub.store_heuristic(&Heuristic::new(
        "a condition".to_string(),
        "an action".to_string(),
        0.5,
    ))
    .await
    .expect("store heuristic");
    assert!(
        stub.get_heuristic(Uuid::new_v4())
            .await
            .expect("get heuristic")
            .is_none()
    );
    assert_eq!(
        stub.query_episodes_by_metadata("domain", "test", None)
            .await
            .expect("metadata query")
            .len(),
        0
    );
    assert!(
        matches!(
            stub.scan_all_episodes().await,
            Err(Error::CapabilityUnavailable { operation }) if operation == "scan_all_episodes"
        ),
        "the double reports the single-pass read as unsupported"
    );
    stub.store_embedding("id", vec![0.0])
        .await
        .expect("store embedding");
    assert!(
        stub.get_embedding("id")
            .await
            .expect("get embedding")
            .is_none()
    );
    assert!(!stub.delete_embedding("id").await.expect("delete embedding"));
    stub.store_embeddings_batch(vec![("id".to_string(), vec![0.0])])
        .await
        .expect("store embeddings");
    assert_eq!(
        stub.get_embeddings_batch(&["id".to_string()])
            .await
            .expect("get embeddings"),
        vec![None]
    );
    assert!(
        stub.scan_all_patterns()
            .await
            .expect("scan patterns")
            .is_complete(),
        "a backend that decoded every row reports a complete scan"
    );
}

#[tokio::test]
async fn an_export_and_a_preview_both_refuse_a_pattern_the_backend_cannot_decode() {
    for dry_run in [true, false] {
        let error = plan_create(
            &memory_with(stub(Behaviour::UnreadablePattern)),
            &Config::default(),
            scratch().join("backup.json"),
            BackupFormat::Json,
            false,
            dry_run,
        )
        .await
        .expect_err("an incomplete read must not be reported as a backup");
        let message = format!("{error:#}");
        assert!(
            message.contains("stale-row"),
            "the refused row is named (dry_run={dry_run}): {message}"
        );
        assert!(
            message.contains("could not be read"),
            "unexpected error (dry_run={dry_run}): {message}"
        );
    }
}

#[tokio::test]
async fn a_refused_pattern_leaves_an_earlier_archive_untouched() {
    let dir = scratch();
    let archive = dir.join("backup.json");
    std::fs::write(&archive, "precious").expect("write existing archive");

    plan_create(
        &memory_with(stub(Behaviour::UnreadablePattern)),
        &Config::default(),
        archive.clone(),
        BackupFormat::Json,
        false,
        false,
    )
    .await
    .expect_err("the export refuses an incomplete read");

    assert_eq!(
        std::fs::read_to_string(&archive).expect("existing archive survives"),
        "precious",
        "a refused export must not replace a good archive"
    );
    assert_eq!(
        std::fs::read_dir(&dir).expect("list directory").count(),
        1,
        "and it leaves no staging file behind"
    );
}
