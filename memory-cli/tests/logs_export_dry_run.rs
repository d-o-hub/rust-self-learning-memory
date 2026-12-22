//! End-to-end coverage for the logs-export dry-run contract (issue #1415).
//!
//! The real binary runs with an isolated `MEMORY_DATA_DIR`, so the export plan is
//! the only thing the default configuration touches.

use assert_cmd::Command;
use predicates::prelude::*;
use std::path::PathBuf;
use tempfile::TempDir;

fn cli(data_home: &TempDir) -> Command {
    let mut command = Command::new(assert_cmd::cargo::cargo_bin!("do-memory-cli"));
    command
        .env("RUST_LOG", "error")
        .env("MEMORY_DATA_DIR", data_home.path().join("do-memory-cli"))
        .current_dir(data_home.path());
    command
}

#[test]
fn dry_run_export_creates_no_directories() {
    let data_home = TempDir::new().expect("tempdir");
    let nested = data_home.path().join("nested");
    let target: PathBuf = nested.join("logs.json");

    cli(&data_home)
        .args([
            "--dry-run",
            "logs",
            "export",
            "--path",
            target.to_str().expect("utf-8 path"),
        ])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("DRY RUN: would create")
                .and(predicate::str::contains("logs.json"))
                .and(predicate::str::contains("records")),
        );

    assert!(
        !nested.exists(),
        "a dry run must not create the destination directory"
    );
}

#[test]
fn dry_run_export_leaves_an_existing_destination_byte_identical() {
    let data_home = TempDir::new().expect("tempdir");
    let target = data_home.path().join("logs.csv");
    std::fs::write(&target, b"original").expect("seed destination");

    cli(&data_home)
        .args([
            "--dry-run",
            "logs",
            "export",
            "--path",
            target.to_str().expect("utf-8 path"),
            "--format",
            "csv",
        ])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("DRY RUN: would overwrite")
                .and(predicate::str::contains("csv")),
        );

    assert_eq!(
        std::fs::read(&target).expect("read destination"),
        b"original",
        "a preview must not rewrite an existing export"
    );
}

#[test]
fn real_export_still_writes_the_file_and_reports_its_size() {
    let data_home = TempDir::new().expect("tempdir");
    let nested = data_home.path().join("nested");
    let target: PathBuf = nested.join("logs.json");

    cli(&data_home)
        .args([
            "logs",
            "export",
            "--path",
            target.to_str().expect("utf-8 path"),
        ])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("Path:")
                .and(predicate::str::contains("Records Exported:"))
                .and(predicate::str::contains("File Size:")),
        );

    assert!(target.exists(), "a real export must write the destination");
    let written = std::fs::read_to_string(&target).expect("read export");
    let parsed: serde_json::Value = serde_json::from_str(&written).expect("json export");
    assert!(parsed.is_array(), "the default export format is json");
}
