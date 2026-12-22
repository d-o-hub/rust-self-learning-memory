//! End-to-end coverage for the saved-filter dry-run contract (issue #1414).
//!
//! Each test runs the real binary with an isolated `MEMORY_DATA_DIR`, the
//! portable override the CLI resolves its data directory from (`XDG_DATA_HOME` is
//! Linux-only and ignored on macOS by `dirs::data_dir`).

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

fn filters_dir(data_home: &TempDir) -> PathBuf {
    data_home.path().join("do-memory-cli").join("filters")
}

fn filter_file(data_home: &TempDir, name: &str) -> PathBuf {
    filters_dir(data_home).join(format!("{name}.json"))
}

fn real_save(data_home: &TempDir, name: &str) {
    cli(data_home)
        .args(["episode", "filter", "save", "--name", name])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("Filter '{name}' saved")));
    assert!(
        filter_file(data_home, name).exists(),
        "the real save must write the filter file"
    );
}

#[test]
fn dry_run_save_creates_no_filters_directory() {
    let data_home = TempDir::new().expect("tempdir");

    cli(&data_home)
        .args(["--dry-run", "episode", "filter", "save", "--name", "review"])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("DRY RUN: would create filter 'review'")
                .and(predicate::str::contains("review.json"))
                .and(predicate::str::contains("saved successfully").not()),
        );

    assert!(
        !filters_dir(&data_home).exists(),
        "a dry run must not create the filters directory"
    );
}

#[test]
fn dry_run_save_leaves_an_existing_filter_byte_identical() {
    let data_home = TempDir::new().expect("tempdir");
    real_save(&data_home, "review");
    let path = filter_file(&data_home, "review");
    let before = std::fs::read(&path).expect("read saved filter");

    cli(&data_home)
        .args(["--dry-run", "episode", "filter", "save", "--name", "review"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "DRY RUN: would overwrite filter 'review'",
        ));

    assert_eq!(
        std::fs::read(&path).expect("read filter after preview"),
        before,
        "a dry run must not rewrite an existing filter"
    );
}

#[test]
fn dry_run_delete_keeps_the_file_and_a_real_delete_removes_it() {
    let data_home = TempDir::new().expect("tempdir");
    real_save(&data_home, "review");
    let path = filter_file(&data_home, "review");

    cli(&data_home)
        .args(["--dry-run", "episode", "filter", "delete", "review"])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("DRY RUN: would delete filter 'review'")
                .and(predicate::str::contains("deleted").not()),
        );
    assert!(path.exists(), "a dry run must leave the filter in place");

    cli(&data_home)
        .args(["episode", "filter", "delete", "review"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Filter 'review' deleted"));
    assert!(
        !path.exists(),
        "the real delete must remove the filter file"
    );
}

#[test]
fn dry_run_delete_of_an_absent_filter_names_the_target() {
    let data_home = TempDir::new().expect("tempdir");

    cli(&data_home)
        .args(["--dry-run", "episode", "filter", "delete", "review"])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("is not present at")
                .and(predicate::str::contains("review.json")),
        );

    assert!(
        !filters_dir(&data_home).exists(),
        "previewing an absent filter must not create anything"
    );
}
