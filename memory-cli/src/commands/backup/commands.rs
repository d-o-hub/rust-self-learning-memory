//! Backup command implementations.
//!
//! One archive contract for every command: `create` writes an envelope plus
//! the store's episodes and patterns, and `list`, `verify` and `restore` read
//! that same shape through [`resolve`], so counts, identity and format agree
//! across processes and a malformed archive is refused before the first write.
//! `restore` then resolves every record against the destination through
//! [`restore`], so the preview and the run report one plan and a failed lookup
//! aborts before anything is written.

use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use tokio::fs;
use uuid::Uuid;

use crate::config::Config;
use crate::output::OutputFormat;

use super::archive::{ARCHIVE_VERSION, Archive};
use super::types::*;
use super::{export, resolve, restore};

/// Whether `path` names a directory that should receive a generated filename.
fn is_directory_target(path: &Path) -> bool {
    path.is_dir() || path.extension().is_none()
}

/// A staging sibling no other invocation of this command can claim.
///
/// The archive is written here first and then renamed onto its final name, so a
/// reader never observes a partly written archive. Deriving the name from this
/// invocation's backup id keeps two concurrent exports of the same explicit path
/// from overwriting each other's bytes: each one publishes only what it staged,
/// and the last rename wins with a complete archive rather than a mixture.
pub(super) fn staging_sibling(path: &Path, backup_id: Uuid) -> PathBuf {
    let name = path.file_name().map_or_else(
        || "archive".to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    path.with_file_name(format!(".{name}.{backup_id}.tmp"))
}

pub(super) async fn plan_create(
    memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    path: PathBuf,
    backup_format: BackupFormat,
    compress: bool,
    dry_run: bool,
) -> anyhow::Result<BackupResult> {
    let start_time = std::time::Instant::now();

    let backend = export::authoritative(memory).ok_or_else(|| {
        anyhow::anyhow!("no storage backend is attached, so a complete archive cannot be written")
    })?;
    let episodes = export::episodes(&backend).await?;
    let patterns = export::patterns(&backend).await?;

    let backup_id = Uuid::new_v4();
    let archive = Archive::new(backup_id, backup_format, compress, episodes, patterns);
    let created_at = archive
        .header
        .as_ref()
        .map(|header| header.created_at)
        .unwrap_or_else(chrono::Utc::now);
    let episodes_count = archive.episodes.len();
    let patterns_count = archive.patterns.len();

    // Encoding (and gzip) is CPU work over the whole store.
    let content = tokio::task::spawn_blocking(move || archive.encode(backup_format, compress))
        .await
        .context("archive encoder panicked")??;
    // Shared with the writer below, which runs on a blocking thread.
    let content = std::sync::Arc::new(content);

    let backup_path = if is_directory_target(&path) {
        path.join(resolve::file_name(&backup_id, backup_format, compress))
    } else {
        path
    };

    // A preview must not touch the filesystem: no archive, no parent directory.
    if !dry_run {
        if let Some(parent) = backup_path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                fs::create_dir_all(parent).await?;
            }
        }
        // Publish atomically: stage the bytes in a sibling this invocation owns,
        // close the writer, then rename. A failed export removes its own staging
        // file and leaves an existing archive intact.
        let staged = staging_sibling(&backup_path, backup_id);
        let bytes = std::sync::Arc::clone(&content);
        let destination = staged.clone();
        let written = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            use std::io::Write as _;

            let mut file = std::fs::File::options()
                .write(true)
                .create_new(true)
                .open(&destination)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            Ok(())
        })
        .await
        .context("archive writer panicked")?;
        if let Err(error) = written {
            let _ = fs::remove_file(&staged).await;
            return Err(error).with_context(|| format!("stage {}", staged.display()));
        }
        if let Err(error) = fs::rename(&staged, &backup_path).await {
            let _ = fs::remove_file(&staged).await;
            return Err(error).with_context(|| format!("publish {}", backup_path.display()));
        }
    }

    let result = BackupResult {
        backup_id: backup_id.to_string(),
        path: backup_path.to_string_lossy().to_string(),
        format: backup_format.label().to_string(),
        compressed: compress,
        dry_run,
        episodes_count,
        patterns_count,
        size_bytes: content.len() as u64,
        #[expect(clippy::cast_possible_truncation)]
        duration_ms: start_time.elapsed().as_millis() as u64,
        timestamp: created_at.to_rfc3339(),
    };

    Ok(result)
}

/// Create (or preview, with `dry_run`) a backup archive.
pub async fn create_backup(
    memory: &do_memory_core::SelfLearningMemory,
    config: &Config,
    format: OutputFormat,
    path: PathBuf,
    backup_format: BackupFormat,
    compress: bool,
    dry_run: bool,
) -> anyhow::Result<()> {
    let result = plan_create(memory, config, path, backup_format, compress, dry_run).await?;
    format.print_output(&result)?;
    Ok(())
}

/// Every archive in `path`, with the metadata its envelope advertises.
///
/// A file that is not a readable archive is skipped: an unrelated file in the
/// backup directory is not a backup, and reporting it as one hides the real
/// list behind noise.
pub(super) async fn collect_backups(path: &Path) -> anyhow::Result<(Vec<BackupInfo>, u64)> {
    let mut backups = Vec::new();
    let mut total_size = 0u64;

    if path.is_dir() {
        let mut entries = fs::read_dir(&path).await?;
        while let Some(entry) = entries.next_entry().await? {
            if !entry.file_type().await?.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            // An archive this command staged but never renamed into place is
            // not a backup the reader may list.
            if resolve::is_staging_name(&name) {
                continue;
            }
            let file = entry.path();
            // A file that is not an archive is not reported as a backup.
            let Some((header, episodes, patterns, size, compressed)) =
                resolve::describe(&file).await
            else {
                continue;
            };
            total_size += size;
            let id = header
                .as_ref()
                .map(|header| header.backup_id.to_string())
                .unwrap_or_else(|| {
                    name.trim_start_matches("backup_")
                        .split('.')
                        .next()
                        .unwrap_or(&name)
                        .to_string()
                });
            let timestamp = header
                .as_ref()
                .map(|header| header.created_at.format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_else(|| "unknown".to_string());
            let archive_format = header
                .as_ref()
                .map(|header| header.format.clone())
                .unwrap_or_else(|| "json".to_string());
            backups.push(BackupInfo {
                id,
                timestamp,
                format: archive_format,
                compressed,
                episodes_count: episodes,
                patterns_count: patterns,
                size_bytes: size,
                path: file.to_string_lossy().to_string(),
            });
        }
    }

    backups.sort_by(|left, right| left.id.cmp(&right.id));
    Ok((backups, total_size))
}

pub async fn list_backups(
    _memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    path: PathBuf,
) -> anyhow::Result<()> {
    let (backups, total_size_bytes) = collect_backups(&path).await?;
    let list = BackupList {
        backups,
        total_size_bytes,
    };

    format.print_output(&list)?;
    Ok(())
}

pub(super) async fn plan_restore(
    memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    path: PathBuf,
    backup_id: String,
    force: bool,
    dry_run: bool,
) -> anyhow::Result<RestoreResult> {
    let start_time = std::time::Instant::now();

    let archive_path = resolve::resolve(&path, &backup_id).await?;
    let archive = resolve::read(&archive_path).await?;

    if let Some(found) = archive.backup_id() {
        if found.to_string() != backup_id {
            bail!(
                "{} holds backup {found} (requested {backup_id})",
                archive_path.display()
            );
        }
    }

    // Validate the whole archive before the first write: a malformed record
    // fails the restore instead of importing a prefix of it.
    let issues = archive.validate();
    if !issues.is_empty() {
        bail!(
            "{} failed validation before any write: {}",
            archive_path.display(),
            issues.join("; ")
        );
    }

    // Resolve every record against the destination before mutating it: a
    // conflict is skipped unless `--force`, and a lookup that fails aborts here,
    // with nothing written. The plan is computed once and then either executed
    // or reported, so a preview describes the restore it would run (#1379).
    let destinations = export::destinations(memory);
    let plan = restore::preflight(&destinations, archive.episodes, archive.patterns, force).await?;

    let outcome = if dry_run {
        // A preview reports the plan; nothing here touches storage.
        export::ImportOutcome::default()
    } else {
        export::import(&destinations, &plan.episodes, &plan.patterns).await
    };

    let result = RestoreResult {
        backup_id,
        dry_run,
        episodes_planned: plan.episodes_planned(),
        episodes_skipped: plan.episodes_skipped,
        episodes_restored: outcome.episodes_stored,
        patterns_planned: plan.patterns_planned(),
        patterns_skipped: plan.patterns_skipped,
        patterns_restored: outcome.patterns_stored,
        #[expect(clippy::cast_possible_truncation)]
        duration_ms: start_time.elapsed().as_millis() as u64,
        errors: outcome.errors,
    };

    Ok(result)
}

/// Restore (or preview, with `dry_run`) an archive into the destination.
pub async fn restore_backup(
    memory: &do_memory_core::SelfLearningMemory,
    config: &Config,
    format: OutputFormat,
    path: PathBuf,
    backup_id: String,
    force: bool,
    dry_run: bool,
) -> anyhow::Result<()> {
    let result = plan_restore(memory, config, path, backup_id, force, dry_run).await?;
    format.print_output(&result)?;
    if !result.errors.is_empty() {
        bail!(
            "restore completed with {} error(s); the affected records are listed above",
            result.errors.len()
        );
    }
    Ok(())
}

pub async fn verify_backup(
    _memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    path: PathBuf,
    backup_id: String,
) -> anyhow::Result<()> {
    let archive_path = resolve::resolve(&path, &backup_id).await;
    let mut issues = Vec::new();
    let mut warnings = Vec::new();
    let mut episodes_count = 0usize;
    let mut patterns_count = 0usize;

    match archive_path {
        Ok(archive_path) => match resolve::read(&archive_path).await {
            Ok(archive) => {
                episodes_count = archive.episodes.len();
                patterns_count = archive.patterns.len();
                issues.extend(archive.validate());
                match &archive.header {
                    Some(header) if header.backup_id.to_string() != backup_id => {
                        issues.push(format!(
                            "{} holds backup {} (requested {backup_id})",
                            archive_path.display(),
                            header.backup_id
                        ));
                    }
                    None => warnings.push(format!(
                        "{} has no envelope, so its identity and counts cannot be verified",
                        archive_path.display()
                    )),
                    Some(_) => {}
                }
            }
            Err(error) => issues.push(format!("{error:#}")),
        },
        Err(error) => issues.push(format!("{error:#}")),
    }

    let result = VerifyResult {
        backup_id: backup_id.clone(),
        is_valid: issues.is_empty(),
        issues,
        warnings,
        episodes_count,
        patterns_count,
    };
    format.print_output(&result)?;

    if result.is_valid {
        Ok(())
    } else {
        bail!(
            "backup {backup_id} is not valid (archive version {ARCHIVE_VERSION}); \
             the issues are listed above"
        )
    }
}
