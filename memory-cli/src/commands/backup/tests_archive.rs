//! Envelope, decoder and report tests for the backup archive contract.
//!
//! The round-trip file covers the happy paths against a real store; this one
//! pins what the decoder and the reports do with input that is wrong in a
//! specific way, and what a rejection says.

use std::path::PathBuf;

use do_memory_core::patterns::Pattern;
use do_memory_core::{
    MemoryConfig, PatternEffectiveness, SelfLearningMemory, TaskContext, TaskType,
};
use uuid::Uuid;

use super::archive::{ARCHIVE_VERSION, Archive, ArchiveHeader};
use super::commands::{collect_backups, plan_create, plan_restore, verify_backup};
use super::types::{BackupFormat, VerifyResult};
use crate::config::Config;
use crate::output::Output;
use crate::output::OutputFormat;

fn scratch() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("target")
        .join("backup-archive-unit")
        .join(Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

fn blank() -> SelfLearningMemory {
    SelfLearningMemory::with_config(MemoryConfig {
        quality_threshold: 0.0,
        batch_config: None,
        ..MemoryConfig::default()
    })
}

async fn episode(memory: &SelfLearningMemory, task: &str) -> do_memory_core::Episode {
    let id = memory
        .start_episode(task.to_string(), TaskContext::default(), TaskType::Testing)
        .await;
    memory.get_episode(id).await.expect("episode")
}

pub(super) fn pattern(evidence: Vec<Uuid>) -> Pattern {
    Pattern::ContextPattern {
        id: Uuid::new_v4(),
        context_features: vec!["rust".to_string()],
        recommended_approach: "reuse the archive envelope".to_string(),
        evidence,
        success_rate: 0.5,
        effectiveness: PatternEffectiveness::default(),
    }
}

#[tokio::test]
async fn validate_reports_duplicates_version_and_counts() {
    let memory = blank();
    let record = episode(&memory, "duplicate me").await;
    let repeated = pattern(vec![]);
    let mut archive = Archive::new(
        Uuid::new_v4(),
        BackupFormat::Json,
        false,
        vec![record.clone(), record.clone()],
        vec![repeated.clone(), repeated],
    );
    let header = archive.header.as_mut().expect("envelope");
    header.version = ARCHIVE_VERSION + 7;
    header.episode_count = 9;
    header.pattern_count = 9;

    let issues = archive.validate().join("\n");
    assert!(issues.contains("appears more than once"), "{issues}");
    assert!(issues.contains("is not supported"), "{issues}");
    assert!(issues.contains("advertises 9 episodes"), "{issues}");
    assert!(issues.contains("advertises 9 patterns"), "{issues}");
}

#[tokio::test]
async fn jsonl_carries_patterns_and_tolerates_blank_lines() {
    let memory = blank();
    let record = episode(&memory, "jsonl").await;
    let archive = Archive::new(
        Uuid::new_v4(),
        BackupFormat::Jsonl,
        false,
        vec![record],
        vec![pattern(vec![])],
    );
    let encoded = archive.encode(BackupFormat::Jsonl, false).expect("encode");
    let text = String::from_utf8(encoded).expect("utf8");
    assert!(text.contains("\"pattern\""), "patterns are written");
    // A blank line is not a record; a stream may contain one.
    let with_blank = text.replace('\n', "\n\n");
    let decoded = super::archive::decode(with_blank.as_bytes()).expect("decode");
    assert_eq!(decoded.episodes.len(), 1);
    assert_eq!(decoded.patterns.len(), 1);
}

#[test]
fn decode_rejects_records_it_cannot_read() {
    let not_an_object = format!(
        "{:#}",
        super::archive::decode(b"[1,2,3]").expect_err("an array is not an archive")
    );
    assert!(
        not_an_object.contains("not a JSON object"),
        "{not_an_object}"
    );

    // A first line that is not an envelope is skipped; the record after it
    // must still be one this decoder understands.
    let unknown = format!(
        "{}\n{}\n",
        serde_json::json!({"note": "no envelope"}),
        serde_json::json!({"something": "else"})
    );
    let unknown_record = format!(
        "{:#}",
        super::archive::decode(unknown.as_bytes()).expect_err("an unknown record is rejected")
    );
    assert!(
        unknown_record.contains("neither an episode nor a pattern"),
        "{unknown_record}"
    );

    let bad_pattern = format!(
        "{}\n{}\n",
        serde_json::json!({"note": "no envelope"}),
        serde_json::json!({"pattern": {"not": "a pattern"}})
    );
    let json_patterns = serde_json::json!({
        "episodes": [],
        "patterns": [{"broken": true}],
    });
    let invalid_json_pattern = format!(
        "{:#}",
        super::archive::decode(json_patterns.to_string().as_bytes())
            .expect_err("an invalid pattern in a JSON archive is rejected")
    );
    assert!(
        invalid_json_pattern.contains("invalid pattern record"),
        "{invalid_json_pattern}"
    );

    let invalid_pattern = format!(
        "{:#}",
        super::archive::decode(bad_pattern.as_bytes()).expect_err("an invalid pattern is rejected")
    );
    assert!(
        invalid_pattern.contains("invalid pattern record"),
        "{invalid_pattern}"
    );
}

#[test]
fn a_header_only_jsonl_archive_decodes_as_an_empty_store() {
    // An empty store still writes its envelope, and the header line alone parses
    // as one JSON value — which used to be routed to the JSON reader and rejected
    // for having no `episodes` array (issue #1383).
    let archive = Archive::new(
        Uuid::new_v4(),
        BackupFormat::Jsonl,
        false,
        Vec::new(),
        Vec::new(),
    );
    let bytes = archive.encode(BackupFormat::Jsonl, false).expect("encode");
    let decoded = super::archive::decode(&bytes).expect("a header-only archive is valid");

    let header = decoded
        .header
        .expect("the envelope survives the round trip");
    assert_eq!(header.episode_count, 0);
    assert_eq!(header.pattern_count, 0);
    assert_eq!(decoded.episodes.len(), 0, "an empty store has no episodes");
    assert_eq!(decoded.patterns.len(), 0, "an empty store has no patterns");
}

#[test]
fn decode_rejects_a_payload_that_holds_nothing() {
    for payload in [b"".as_slice(), b"  \n\t\n".as_slice()] {
        let message = format!(
            "{:#}",
            super::archive::decode(payload).expect_err("an empty payload is not an archive")
        );
        assert!(message.contains("archive is empty"), "{message}");
    }

    // The same guard applies after inflation: gzip of nothing is still nothing.
    use std::io::Write;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(b"").expect("write gzip payload");
    let gz = encoder.finish().expect("finish gzip payload");
    let message = format!(
        "{:#}",
        super::archive::decode(&gz).expect_err("an empty gzip payload is not an archive")
    );
    assert!(message.contains("archive is empty"), "{message}");
}

#[test]
fn decode_rejects_a_patterns_field_that_is_not_an_array() {
    let payload = serde_json::json!({"episodes": [], "patterns": {"broken": true}});
    let message = format!(
        "{:#}",
        super::archive::decode(payload.to_string().as_bytes())
            .expect_err("a non-array `patterns` is malformed")
    );
    assert!(message.contains("`patterns` is not an array"), "{message}");
}

#[test]
fn decode_rejects_a_header_that_promises_records_it_does_not_hold() {
    let header = serde_json::json!({
        "version": ARCHIVE_VERSION,
        "backup_id": Uuid::new_v4(),
        "created_at": "2026-12-06T00:00:00Z",
        "format": "jsonl",
        "compressed": false,
        "episode_count": 2,
        "pattern_count": 0,
    });
    let message = format!(
        "{:#}",
        super::archive::decode(header.to_string().as_bytes())
            .expect_err("a truncated archive is refused")
    );
    assert!(message.contains("advertises 2 episode(s)"), "{message}");
}

#[test]
fn decode_keeps_accepting_a_legacy_envelope_without_patterns() {
    let payload = serde_json::json!({"episodes": []});
    let decoded =
        super::archive::decode(payload.to_string().as_bytes()).expect("legacy envelope decodes");
    assert!(
        decoded.header.is_none(),
        "a legacy file carries no envelope"
    );
    assert_eq!(decoded.episodes.len(), 0, "an empty store has no episodes");
}

#[tokio::test]
async fn a_create_without_a_backend_is_an_error() {
    let error = plan_create(
        &blank(),
        &Config::default(),
        scratch(),
        BackupFormat::Json,
        false,
        false,
    )
    .await
    .expect_err("nothing to export");
    assert!(
        error.to_string().contains("no storage backend"),
        "unexpected error: {error}"
    );
}

#[tokio::test]
async fn list_skips_subdirectories() {
    let dir = scratch();
    std::fs::create_dir_all(dir.join("nested")).expect("nested directory");
    let archive = Archive::new(
        Uuid::new_v4(),
        BackupFormat::Json,
        false,
        Vec::new(),
        Vec::new(),
    );
    let name = super::resolve::file_name(
        &archive.header.as_ref().expect("envelope").backup_id,
        BackupFormat::Json,
        false,
    );
    std::fs::write(
        dir.join(name),
        archive.encode(BackupFormat::Json, false).expect("encode"),
    )
    .expect("write archive");

    let (backups, _) = collect_backups(&dir).await.expect("list");
    assert_eq!(backups.len(), 1, "only the archive is listed");
}

#[tokio::test]
async fn restore_rejects_an_envelope_whose_counts_disagree() {
    let dir = scratch();
    let archive = dir.join("lying.json");
    let id = Uuid::new_v4();
    let envelope = serde_json::json!({
        "version": ARCHIVE_VERSION,
        "backup_id": id,
        "created_at": "2026-12-06T00:00:00Z",
        "format": "json",
        "compressed": false,
        "episode_count": 3,
        "pattern_count": 0,
        "episodes": [],
        "patterns": [],
    });
    std::fs::write(&archive, envelope.to_string()).expect("write archive");

    let error = plan_restore(
        &blank(),
        &Config::default(),
        archive,
        id.to_string(),
        false,
        false,
    )
    .await
    .expect_err("counts that disagree are refused");
    assert!(
        error.to_string().contains("failed validation"),
        "unexpected error: {error}"
    );
}

#[tokio::test]
async fn verify_reports_a_mismatched_id_and_accepts_legacy_files() {
    let dir = scratch();
    let memory = blank();
    let record = episode(&memory, "verify me").await;

    let archive = Archive::new(
        Uuid::new_v4(),
        BackupFormat::Json,
        false,
        vec![record.clone()],
        Vec::new(),
    );
    let own_id = archive.header.as_ref().expect("envelope").backup_id;
    let path = dir.join(super::resolve::file_name(
        &own_id,
        BackupFormat::Json,
        false,
    ));
    std::fs::write(
        &path,
        archive.encode(BackupFormat::Json, false).expect("encode"),
    )
    .expect("write archive");

    let mismatch = verify_backup(
        &memory,
        &Config::default(),
        OutputFormat::Json,
        path,
        Uuid::new_v4().to_string(),
    )
    .await
    .expect_err("a mismatched ID is not valid");
    assert!(
        mismatch.to_string().contains("is not valid"),
        "unexpected error: {mismatch}"
    );

    let legacy = dir.join("backup_legacy.json");
    std::fs::write(
        &legacy,
        serde_json::json!({ "episodes": [record] }).to_string(),
    )
    .expect("write legacy archive");
    verify_backup(
        &memory,
        &Config::default(),
        OutputFormat::Json,
        legacy,
        "legacy".to_string(),
    )
    .await
    .expect("a legacy archive is valid, with a warning");
}

#[cfg(unix)]
#[tokio::test]
async fn resolve_reports_a_path_that_is_neither_file_nor_directory() {
    let dir = scratch();
    let dangling = dir.join("dangling");
    // A symlink to nothing exists as a path but is neither a file nor a dir.
    std::os::unix::fs::symlink(dir.join("missing"), &dangling).expect("create symlink");
    let error = super::resolve::resolve(&dangling, &Uuid::new_v4().to_string())
        .await
        .expect_err("a dangling link names no archive");
    assert!(
        error
            .to_string()
            .contains("expected a directory of archives"),
        "unexpected error: {error}"
    );
}

#[tokio::test]
async fn resolve_reports_legacy_files_and_empty_directories() {
    let dir = scratch();
    std::fs::create_dir_all(dir.join("nested")).expect("nested directory");
    let empty = super::resolve::resolve(&dir, &Uuid::new_v4().to_string())
        .await
        .expect_err("an empty directory has no archive");
    assert!(
        empty.to_string().contains("no backup with ID"),
        "unexpected error: {empty}"
    );

    std::fs::write(dir.join("backup_legacy.json"), "{\"episodes\": []}")
        .expect("write legacy archive");
    let listed = super::resolve::resolve(&dir, &Uuid::new_v4().to_string())
        .await
        .expect_err("the legacy file is not the requested ID");
    assert!(
        listed.to_string().contains("no envelope"),
        "the error says why the file cannot match: {listed}"
    );
}

#[test]
fn the_human_verify_report_prints_warnings() {
    let result = VerifyResult {
        backup_id: "legacy".to_string(),
        is_valid: true,
        issues: Vec::new(),
        warnings: vec!["no envelope".to_string()],
        episodes_count: 1,
        patterns_count: 0,
    };
    let mut buffer = Vec::new();
    result.write_human(&mut buffer).expect("report");
    let output = String::from_utf8(buffer).expect("utf8");
    assert!(output.contains("Warnings (1)"), "{output}");
    assert!(output.contains("no envelope"), "{output}");
}

#[test]
fn a_legacy_archive_can_be_re_encoded() {
    let legacy = super::archive::decode(br#"{"episodes": []}"#).expect("legacy decode");
    assert!(legacy.header.is_none());
    let encoded = legacy
        .encode(BackupFormat::Json, false)
        .expect("re-encode a header-less archive");
    let decoded = super::archive::decode(&encoded).expect("decode the re-encoded archive");
    assert!(decoded.header.is_none());
    assert_eq!(decoded.episodes.len(), 0);
}

#[test]
fn an_envelope_keeps_its_identity() {
    let id = Uuid::new_v4();
    let archive = Archive::new(id, BackupFormat::Jsonl, true, Vec::new(), Vec::new());
    assert_eq!(archive.backup_id(), Some(id));
    let ArchiveHeader {
        version,
        compressed,
        ..
    } = archive.header.expect("envelope");
    assert_eq!(version, ARCHIVE_VERSION);
    assert!(compressed);
}
