//! Staging siblings are unpublished archives (issue #1485).
//!
//! `create` writes `.<final name>.<backup id>.tmp` and renames it into place, so
//! a process that stops before the rename leaves complete, decodable bytes under
//! a name no reader may publish. These tests pin that boundary: the staged file
//! is invisible to the directory listing and to directory + ID lookup, it never
//! reaches the available-ID diagnostics, and the rename alone makes the same
//! bytes listable, verifiable and restorable.

use std::path::{Path, PathBuf};

use do_memory_core::MemoryConfig;
use do_memory_core::SelfLearningMemory;
use uuid::Uuid;

use super::archive::Archive;
use super::commands::{collect_backups, plan_restore, staging_sibling, verify_backup};
use super::resolve;
use super::types::BackupFormat;
use crate::config::Config;
use crate::output::OutputFormat;

fn scratch() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("target")
        .join("backup-staging-unit")
        .join(Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

fn memory() -> SelfLearningMemory {
    SelfLearningMemory::with_config(MemoryConfig {
        quality_threshold: 0.0,
        batch_config: None,
        ..MemoryConfig::default()
    })
}

fn archive(format: BackupFormat, compressed: bool) -> Archive {
    Archive::new(Uuid::new_v4(), format, compressed, Vec::new(), Vec::new())
}

fn backed_id(archive: &Archive) -> Uuid {
    archive
        .header
        .as_ref()
        .expect("an encoded archive carries an envelope")
        .backup_id
}

fn write(path: &Path, bytes: Vec<u8>) {
    std::fs::write(path, bytes).expect("write archive");
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .expect("file name")
        .to_string_lossy()
        .into_owned()
}

#[test]
fn staging_names_are_recognised_precisely() {
    let id = Uuid::new_v4();
    let staged = staging_sibling(Path::new("backup_x.json"), id);

    assert!(resolve::is_staging_name(&name_of(&staged)));
    assert!(!resolve::is_staging_name("backup_x.json"));
    assert!(!resolve::is_staging_name(".hidden.json"));
    assert!(!resolve::is_staging_name(".backup_x.not-a-uuid.tmp"));
    assert!(!resolve::is_staging_name("..tmp"));
    assert!(!resolve::is_staging_name(".tmp"));
}

#[tokio::test]
async fn listing_and_directory_lookup_ignore_an_unpublished_staging_archive() {
    let dir = scratch();
    let archive = archive(BackupFormat::Json, false);
    let id = backed_id(&archive);
    let final_path = dir.join(resolve::file_name(&id, BackupFormat::Json, false));
    let staged = staging_sibling(&final_path, id);
    write(
        &staged,
        archive
            .encode(BackupFormat::Json, false)
            .expect("encode archive"),
    );

    let (backups, total_size) = collect_backups(&dir).await.expect("list");
    assert!(
        backups.is_empty(),
        "an unpublished staging archive is not listed: {backups:?}"
    );
    assert_eq!(total_size, 0);

    let error = resolve::resolve(&dir, &id.to_string())
        .await
        .expect_err("an unpublished staging archive cannot be selected");
    let message = error.to_string();
    assert!(
        message.contains("no backup with ID"),
        "unexpected error: {message}"
    );
    assert!(
        !message.contains(&name_of(&staged)),
        "the staging name stays out of the diagnostics: {message}"
    );
}

#[tokio::test]
async fn publishing_a_staged_archive_makes_it_listable_verifiable_and_restorable() {
    for (format, compressed) in [
        (BackupFormat::Json, false),
        (BackupFormat::Json, true),
        (BackupFormat::Jsonl, false),
    ] {
        let dir = scratch();
        let archive = archive(format, compressed);
        let id = backed_id(&archive);
        let final_path = dir.join(resolve::file_name(&id, format, compressed));
        let staged = staging_sibling(&final_path, id);
        write(
            &staged,
            archive.encode(format, compressed).expect("encode archive"),
        );

        std::fs::rename(&staged, &final_path).expect("publish the staged archive");

        let (backups, _) = collect_backups(&dir).await.expect("list");
        assert_eq!(backups.len(), 1, "only the published archive is listed");
        assert_eq!(backups[0].id, id.to_string());
        assert_eq!(
            resolve::resolve(&dir, &id.to_string())
                .await
                .expect("directory lookup"),
            final_path
        );

        verify_backup(
            &memory(),
            &Config::default(),
            OutputFormat::Json,
            dir.clone(),
            id.to_string(),
        )
        .await
        .expect("a published archive verifies");

        let plan = plan_restore(
            &memory(),
            &Config::default(),
            dir.clone(),
            id.to_string(),
            false,
            true,
        )
        .await
        .expect("a published archive previews");
        assert!(plan.dry_run);
        assert_eq!(plan.backup_id, id.to_string());
    }
}

#[tokio::test]
async fn an_unrelated_dotfile_archive_is_still_discovered() {
    let dir = scratch();
    let archive = archive(BackupFormat::Json, false);
    let id = backed_id(&archive);
    let custom = dir.join(".custom-archive.json");
    write(
        &custom,
        archive
            .encode(BackupFormat::Json, false)
            .expect("encode archive"),
    );

    let (backups, _) = collect_backups(&dir).await.expect("list");
    assert_eq!(backups.len(), 1, "a dotfile is not a staging sibling");
    assert_eq!(
        resolve::resolve(&dir, &id.to_string())
            .await
            .expect("a custom name is still discovered by envelope"),
        custom
    );
}
