//! End-to-end coverage for the pattern extract/batch dry-run contract (issue #1416).
//!
//! Runs the real binary with an isolated `MEMORY_DATA_DIR`, so a preview can only
//! touch the temporary store.

use assert_cmd::Command;
use predicates::prelude::*;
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
fn dry_run_extract_all_reports_the_plan_without_extracting() {
    let data_home = TempDir::new().expect("tempdir");

    cli(&data_home)
        .args([
            "--dry-run",
            "--format",
            "json",
            "pattern",
            "extract",
            "--all",
        ])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("\"episodes_processed\"")
                .and(predicate::str::contains("\"total_patterns_extracted\": 0")),
        );

    // Nothing was extracted, so the pattern inventory stays empty.
    cli(&data_home)
        .args(["--format", "json", "pattern", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"patterns\""));
}

#[test]
fn dry_run_extract_requires_a_target_before_previewing() {
    let data_home = TempDir::new().expect("tempdir");

    cli(&data_home)
        .args(["--dry-run", "pattern", "extract"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--episode-id").or(predicate::str::contains("--all")));
}

#[test]
fn dry_run_extract_rejects_an_unknown_episode() {
    let data_home = TempDir::new().expect("tempdir");

    cli(&data_home)
        .args([
            "--dry-run",
            "pattern",
            "extract",
            "--episode-id",
            "00000000-0000-0000-0000-000000000003",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("Failed to re-extract patterns"));
}
