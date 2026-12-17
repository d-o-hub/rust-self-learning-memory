//! Export and restore guards against a backend that misbehaves on purpose.
//!
//! The double itself, and the helpers that build it, live in
//! [`super::tests_backend_stub`]; these tests assert what each guard does with
//! the answers it gives.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use do_memory_core::{Error, Heuristic, MAX_QUERY_LIMIT, StorageBackend};
use uuid::Uuid;

use super::commands::{plan_create, restore_backup};
use super::tests_backend_stub::{
    Behaviour, Scan, Stub, episode, export, export_with, memory_with, scratch, stub, stub_with,
};
use super::types::BackupFormat;
use crate::config::Config;
use crate::output::OutputFormat;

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

/// A whole-store read that fails for a reason other than a missing capability
/// is the backend's failure, not an invitation to page: the export reports it
/// with its own context and publishes nothing (#1386).
#[tokio::test]
async fn an_export_reports_a_scan_that_fails() {
    let dir = scratch();
    let archive = dir.join("scan-failed.json");
    let stub = stub_with(Behaviour::Empty, Scan::Fails);

    let error = plan_create(
        &memory_with(stub),
        &Config::default(),
        archive.clone(),
        BackupFormat::Json,
        false,
        false,
    )
    .await
    .expect_err("a failing scan must not be reported as a backup");

    let message = format!("{error:#}");
    assert!(message.contains("scan episodes"), "{message}");
    assert!(message.contains("stub scan failed"), "{message}");
    assert!(!archive.exists(), "a failed export writes no archive");
    assert_eq!(
        std::fs::read_dir(&dir).expect("list directory").count(),
        0,
        "and leaves no staging file behind"
    );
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
