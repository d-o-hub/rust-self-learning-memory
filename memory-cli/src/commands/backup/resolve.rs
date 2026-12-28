//! One place that decides which file a backup command means.
//!
//! `create` writes `backup_<id>.<ext>[.gz]` into a directory; `list`, `verify`
//! and `restore` resolve the documented directory + ID form the same way, and
//! a direct file path keeps working. When the archive carries an envelope its
//! ID must match the requested one: a wrong ID is an error, not a silent read
//! of whichever file happened to be there.

use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use tokio::fs;

use super::archive::{self, Archive, ArchiveHeader};
use super::types::BackupFormat;

/// Extensions an archive may use, in the order `resolve` prefers them.
const EXTENSIONS: [&str; 4] = ["json", "jsonl", "json.gz", "jsonl.gz"];

/// Whether `name` is an archive `create` staged but never published.
///
/// `create` writes the archive as `.<final name>.<backup id>.tmp` and renames it
/// into place, so a staging sibling holds complete, decodable bytes while it is
/// still unpublished. Both directory scans skip it by name, before reading or
/// decoding anything, so it can neither be listed as a backup nor be selected
/// by directory + ID, and it stays out of the available-ID diagnostics.
#[must_use]
pub(super) fn is_staging_name(name: &str) -> bool {
    let Some(inner) = name
        .strip_prefix('.')
        .and_then(|rest| rest.strip_suffix(".tmp"))
    else {
        return false;
    };
    let Some((stem, id)) = inner.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty() && uuid::Uuid::parse_str(id).is_ok()
}

/// Name `create` writes for an archive in a directory.
#[must_use]
pub fn file_name(id: &uuid::Uuid, format: BackupFormat, compressed: bool) -> String {
    let suffix = if compressed { ".gz" } else { "" };
    format!("backup_{id}.{}{suffix}", format.label())
}

/// The archive a directory + ID pair names, without scanning.
fn expected(directory: &Path, id: &str) -> Option<PathBuf> {
    if uuid::Uuid::parse_str(id).is_err() {
        return None;
    }
    EXTENSIONS
        .iter()
        .map(|extension| directory.join(format!("backup_{id}.{extension}")))
        .find(|candidate| candidate.is_file())
}

/// Resolve `path` (a directory or a direct file) to the archive for `id`.
///
/// A direct file is returned as-is; the caller compares the envelope ID, so a
/// mismatched `--backup-id` is reported instead of reading the file anyway.
pub async fn resolve(path: &Path, id: &str) -> anyhow::Result<PathBuf> {
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    if !path.is_dir() {
        bail!(
            "no backup found at {}: expected a directory of archives or an archive file",
            path.display()
        );
    }
    if let Some(candidate) = expected(path, id) {
        return Ok(candidate);
    }

    let mut available = Vec::new();
    let mut entries = fs::read_dir(path)
        .await
        .with_context(|| format!("read backup directory {}", path.display()))?;
    while let Some(entry) = entries.next_entry().await? {
        if !entry.file_type().await?.is_file() {
            continue;
        }
        let candidate = entry.path();
        let name = candidate
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_string();
        if is_staging_name(&name) {
            continue;
        }
        if let Ok(archive) = decode_file(&candidate).await {
            match &archive.header {
                Some(header) if header.backup_id.to_string() == id => return Ok(candidate),
                Some(header) => available.push(format!("{} ({name})", header.backup_id)),
                None => available.push(format!("{name} (no envelope)")),
            }
        } else {
            available.push(format!("{name} (unreadable)"));
        }
    }

    available.sort();
    if available.is_empty() {
        bail!("no backup with ID {id} in {}", path.display());
    }
    bail!(
        "no backup with ID {id} in {}; available: {}",
        path.display(),
        available.join(", ")
    )
}

/// Read and decode an archive file, reporting the file it failed on.
pub async fn read(path: &Path) -> anyhow::Result<Archive> {
    decode_file(path).await.map_err(|error| {
        // One actionable line: the path plus the whole cause chain, so a
        // rejected archive names the record that failed.
        anyhow::anyhow!("read archive {}: {error:#}", path.display())
    })
}

async fn decode_file(path: &Path) -> anyhow::Result<Archive> {
    let bytes = fs::read(path).await?;
    // Decoding is pure CPU over a possibly gzipped payload.
    tokio::task::spawn_blocking(move || archive::decode(&bytes))
        .await
        .context("archive decoder panicked")?
}

/// Envelope, record counts, size and compression for `list`.
///
/// Returns `None` for a file that is not a readable archive, so an unrelated
/// file in the backup directory is skipped rather than reported as a backup.
pub async fn describe(path: &Path) -> Option<(Option<ArchiveHeader>, usize, usize, u64, bool)> {
    let bytes = fs::read(path).await.ok()?;
    let size = bytes.len() as u64;
    let compressed = bytes.starts_with(&[0x1f, 0x8b]);
    let archive = tokio::task::spawn_blocking(move || archive::decode(&bytes))
        .await
        .ok()?
        .ok()?;
    Some((
        archive.header,
        archive.episodes.len(),
        archive.patterns.len(),
        size,
        compressed,
    ))
}
