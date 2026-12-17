//! Report-surface tests for the backup command types.
//!
//! `types.rs` owns the structures and their `Output` implementations; the
//! reports they render are pinned here, next to the shapes they print (a
//! preview reports a plan, a run reports what it restored).

use clap::ValueEnum;

use super::types::{
    BackupFormat, BackupInfo, BackupList, BackupResult, RestoreResult, VerifyResult,
};
use crate::output::Output;

#[test]
fn test_backup_result_output() {
    let result = BackupResult {
        backup_id: "test-backup-123".to_string(),
        path: "/tmp/backup.json".to_string(),
        format: "Json".to_string(),
        compressed: false,
        dry_run: false,
        episodes_count: 10,
        patterns_count: 5,
        size_bytes: 1024,
        duration_ms: 500,
        timestamp: "2024-01-01T00:00:00Z".to_string(),
    };

    let mut buffer = Vec::new();
    result.write_human(&mut buffer).unwrap();
    let output = String::from_utf8(buffer).unwrap();

    assert!(output.contains("Backup Created"));
    assert!(output.contains("test-backup-123"));
    assert!(output.contains("/tmp/backup.json"));
    assert!(output.contains("Episodes: 10"));
}

#[test]
fn test_backup_result_compressed() {
    let result = BackupResult {
        backup_id: "test-backup-456".to_string(),
        path: "/tmp/backup.json.gz".to_string(),
        format: "Json".to_string(),
        compressed: true,
        dry_run: false,
        episodes_count: 0,
        patterns_count: 0,
        size_bytes: 512,
        duration_ms: 100,
        timestamp: "2024-01-01T00:00:00Z".to_string(),
    };

    let mut buffer = Vec::new();
    result.write_human(&mut buffer).unwrap();
    let output = String::from_utf8(buffer).unwrap();

    assert!(output.contains("Compressed: Yes"));
}

#[test]
fn test_backup_list_empty() {
    let list = BackupList {
        backups: vec![],
        total_size_bytes: 0,
    };

    let mut buffer = Vec::new();
    list.write_human(&mut buffer).unwrap();
    let output = String::from_utf8(buffer).unwrap();

    assert!(output.contains("No backups found"));
}

#[test]
fn test_backup_list_with_backups() {
    let list = BackupList {
        backups: vec![BackupInfo {
            id: "backup-1".to_string(),
            timestamp: "2024-01-01".to_string(),
            format: "json".to_string(),
            compressed: false,
            episodes_count: 10,
            patterns_count: 2,
            size_bytes: 1024,
            path: "/tmp/backup-1.json".to_string(),
        }],
        total_size_bytes: 1024,
    };

    let mut buffer = Vec::new();
    list.write_human(&mut buffer).unwrap();
    let output = String::from_utf8(buffer).unwrap();

    assert!(output.contains("backup-1"));
    assert!(output.contains("Total Size"));
}

#[test]
fn test_restore_result_success() {
    let result = RestoreResult {
        backup_id: "backup-restore-123".to_string(),
        dry_run: false,
        episodes_planned: 10,
        episodes_skipped: 0,
        episodes_restored: 10,
        patterns_planned: 5,
        patterns_skipped: 1,
        patterns_restored: 4,
        duration_ms: 200,
        errors: vec![],
    };

    let mut buffer = Vec::new();
    result.write_human(&mut buffer).unwrap();
    let output = String::from_utf8(buffer).unwrap();

    assert!(output.contains("Restore Complete"));
    assert!(output.contains("backup-restore-123"));
    assert!(output.contains("Episodes Restored: 10"));
    assert!(output.contains("Patterns Restored: 4"));
    assert!(output.contains("Patterns Skipped: 1"));
}

#[test]
fn test_restore_result_preview() {
    let result = RestoreResult {
        backup_id: "backup-preview-123".to_string(),
        dry_run: true,
        episodes_planned: 3,
        episodes_skipped: 1,
        episodes_restored: 0,
        patterns_planned: 2,
        patterns_skipped: 2,
        patterns_restored: 0,
        duration_ms: 5,
        errors: vec![],
    };

    let mut buffer = Vec::new();
    result.write_human(&mut buffer).unwrap();
    let output = String::from_utf8(buffer).unwrap();

    assert!(output.contains("Restore Preview"));
    assert!(output.contains("Episodes Planned: 3"));
    assert!(output.contains("Episodes Skipped: 1"));
    assert!(output.contains("Patterns Planned: 2"));
    assert!(output.contains("Patterns Skipped: 2"));
    assert!(
        !output.contains("Episodes Restored") && !output.contains("Patterns Restored"),
        "a preview reports the plan, not a restore"
    );
}

#[test]
fn test_restore_result_with_errors() {
    let result = RestoreResult {
        backup_id: "backup-restore-456".to_string(),
        dry_run: false,
        episodes_planned: 5,
        episodes_skipped: 0,
        episodes_restored: 5,
        patterns_planned: 0,
        patterns_skipped: 0,
        patterns_restored: 0,
        duration_ms: 100,
        errors: vec![
            "Failed to restore episode ep-1 to Turso".to_string(),
            "Failed to parse episode: invalid JSON".to_string(),
        ],
    };

    let mut buffer = Vec::new();
    result.write_human(&mut buffer).unwrap();
    let output = String::from_utf8(buffer).unwrap();

    assert!(output.contains("Errors (2)"));
    assert!(output.contains("Failed to restore episode"));
    assert!(output.contains("Failed to parse episode"));
}

#[test]
fn test_verify_result_valid() {
    let result = VerifyResult {
        backup_id: "verify-123".to_string(),
        is_valid: true,
        issues: vec![],
        warnings: vec![],
        episodes_count: 10,
        patterns_count: 5,
    };

    let mut buffer = Vec::new();
    result.write_human(&mut buffer).unwrap();
    let output = String::from_utf8(buffer).unwrap();

    assert!(output.contains("VALID"));
    assert!(output.contains("verify-123"));
}

#[test]
fn test_verify_result_invalid() {
    let result = VerifyResult {
        backup_id: "verify-456".to_string(),
        is_valid: false,
        issues: vec![
            "Backup file is empty".to_string(),
            "Invalid JSON format".to_string(),
        ],
        warnings: vec![],
        episodes_count: 0,
        patterns_count: 0,
    };

    let mut buffer = Vec::new();
    result.write_human(&mut buffer).unwrap();
    let output = String::from_utf8(buffer).unwrap();

    assert!(output.contains("INVALID"));
    assert!(output.contains("Issues Found (2)"));
    assert!(output.contains("Backup file is empty"));
}

#[test]
fn test_backup_format_value_enum() {
    // Test that BackupFormat implements ValueEnum
    let variants = BackupFormat::value_variants();
    // `sql` is gone: only formats this build can restore are offered.
    assert_eq!(variants.len(), 2);
}
