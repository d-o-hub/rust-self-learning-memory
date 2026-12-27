//! Result types for `storage sync` (issue #1330).
//!
//! One [`SyncResult`] is the entire stdout payload of the command: scripts parse
//! it, so statuses are machine-readable and every diagnostic goes to stderr.

use serde::Serialize;

use super::sync::{SyncPaging, SyncReport};
use crate::output::Output;

/// Machine-readable outcome of one `storage sync` run (issue #1330).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncStatus {
    /// Every selected record reached the cache.
    Completed,
    /// A required write failed, so the cache is missing records. The command
    /// exits non-zero after printing this result.
    Incomplete,
    /// The durable and cache slots hold the same backend handle: there is
    /// nothing to reconcile and zero writes were performed.
    SingleBackend,
    /// `--dry-run`: the plan was reported and nothing was written.
    DryRun,
}

/// Which slice of the durable source a run selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncMode {
    /// `--force`: every episode in the source.
    Full,
    /// Default: from the durable watermark onwards.
    Incremental,
}

/// Result of `storage sync`. One of these is the entire stdout payload, so a
/// script can parse it without filtering progress lines.
#[derive(Debug, Serialize)]
pub struct SyncResult {
    /// Completed, incomplete (non-zero exit), single backend, or dry run.
    pub status: SyncStatus,
    /// Full or incremental selection.
    pub mode: SyncMode,
    /// Inclusive point this run started reading from (`"epoch"` or RFC 3339).
    pub resume_from: String,
    /// Highest modification watermark fully written to the cache.
    pub watermark: Option<String>,
    /// Whether the source can persist that watermark across processes.
    pub durable_watermark: bool,
    /// `modification_keyset` (paged) or `legacy_window` (degraded fallback).
    pub paging: String,
    pub episodes_synced: usize,
    /// Confirmed deletions replayed, or previewed during a dry run.
    pub episodes_deleted: usize,
    pub patterns_synced: usize,
    pub heuristics_synced: usize,
    pub summaries_synced: usize,
    pub conflicts_resolved: usize,
    pub errors: usize,
    pub warnings: usize,
    pub pages_scanned: usize,
    pub duration_ms: u64,
    /// Kept for scripts written against the pre-#1330 schema.
    pub force: bool,
    /// Actionable outcome text: why the run is incomplete, or what a no-op means.
    pub message: Option<String>,
    /// What to do next (a hint, not an error).
    pub hint: Option<String>,
}

impl SyncResult {
    /// Build the result for a run whose two slots alias one backend handle.
    pub(super) fn single_backend(force: bool) -> Self {
        Self {
            status: SyncStatus::SingleBackend,
            mode: if force {
                SyncMode::Full
            } else {
                SyncMode::Incremental
            },
            resume_from: "epoch".to_string(),
            watermark: None,
            durable_watermark: false,
            paging: "none".to_string(),
            episodes_synced: 0,
            episodes_deleted: 0,
            patterns_synced: 0,
            heuristics_synced: 0,
            summaries_synced: 0,
            conflicts_resolved: 0,
            errors: 0,
            warnings: 0,
            pages_scanned: 0,
            duration_ms: 0,
            force,
            message: Some(
                "The durable and cache slots resolve to the same storage handle, so there is \
                 nothing to reconcile. No writes were performed."
                    .to_string(),
            ),
            hint: Some(
                "Configure a distinct durable backend (database.turso_url or \
                 --storage-mode local) next to the redb cache path, then re-run; \
                 `storage health` lists which backends are live."
                    .to_string(),
            ),
        }
    }

    /// Turn the printed result into the command's exit status.
    ///
    /// Only an incomplete run fails: it printed a machine-readable result and the
    /// actionable reason, and the caller must not exit 0 on a cache it could not
    /// fill.
    pub(super) fn into_command_result(self) -> anyhow::Result<()> {
        if self.status != SyncStatus::Incomplete {
            return Ok(());
        }
        let reason = self
            .message
            .clone()
            .unwrap_or_else(|| "a required cache write failed".to_string());
        Err(anyhow::anyhow!(
            crate::errors::helpers::format_error_message(
                &reason,
                "storage sync finished incomplete",
                &[
                    "Re-run `do-memory-cli storage sync`; it resumes from the last fully written page",
                    "Inspect the cache backend with `do-memory-cli storage health`",
                    "Check disk space and file permissions for the redb cache path",
                ],
            )
        ))
    }
}

impl Output for SyncResult {
    fn write_human<W: std::io::Write>(&self, mut writer: W) -> anyhow::Result<()> {
        use colored::*;

        let status = match self.status {
            SyncStatus::Completed => "Completed".green(),
            SyncStatus::Incomplete => "Incomplete".red().bold(),
            SyncStatus::SingleBackend => "Single backend — nothing to sync".yellow(),
            SyncStatus::DryRun => "Dry run — nothing written".yellow(),
        };

        writeln!(writer, "{}", "Storage Synchronization".bold())?;
        writeln!(writer, "{}", "─".repeat(40))?;
        writeln!(writer, "Status: {}", status)?;
        writeln!(
            writer,
            "Mode: {}",
            match self.mode {
                SyncMode::Full => "Full scan".green(),
                SyncMode::Incremental => "Incremental".blue(),
            }
        )?;
        if self.status != SyncStatus::SingleBackend {
            writeln!(writer, "Resume from: {}", self.resume_from)?;
        }
        if let Some(watermark) = &self.watermark {
            writeln!(writer, "Durable watermark: {}", watermark)?;
        }

        writeln!(writer, "Episodes synced: {}", self.episodes_synced)?;
        writeln!(writer, "Episodes deleted: {}", self.episodes_deleted)?;
        writeln!(writer, "Patterns synced: {}", self.patterns_synced)?;
        writeln!(writer, "Heuristics synced: {}", self.heuristics_synced)?;
        writeln!(writer, "Summaries synced: {}", self.summaries_synced)?;
        if self.pages_scanned > 0 {
            writeln!(writer, "Pages scanned: {}", self.pages_scanned)?;
        }

        if self.errors > 0 {
            writeln!(writer, "Errors: {}", self.errors.to_string().red())?;
        }
        if self.warnings > 0 {
            writeln!(writer, "Warnings: {}", self.warnings.to_string().yellow())?;
        }
        if self.duration_ms > 0 {
            writeln!(writer, "Duration: {}ms", self.duration_ms)?;
        }

        if let Some(message) = &self.message {
            writeln!(writer, "\n{}", message)?;
        }
        if let Some(hint) = &self.hint {
            writeln!(writer, "\n{} {}", "Next:".bold(), hint)?;
        }

        Ok(())
    }
}

impl SyncReport {
    /// Render the report as the CLI's single machine-readable result.
    pub(super) fn into_result(self, force: bool) -> SyncResult {
        let paging = match self.paging {
            SyncPaging::ModificationKeyset => "modification_keyset",
            SyncPaging::LegacyWindow => "legacy_window",
        };
        let mut message = self.failure.clone();
        let mut hint = None;

        if self.status == SyncStatus::Incomplete {
            hint = Some(
                "Fix the reported error, then re-run `do-memory-cli storage sync`: it resumes \
                 from the last fully written page instead of re-basing a time window."
                    .to_string(),
            );
        } else if self.status == SyncStatus::DryRun {
            message = Some(format!(
                "Dry run: nothing was written. Previewed {} deletion(s). A live run would read {} from `{}`.",
                self.episodes_deleted,
                match self.mode {
                    SyncMode::Full => "every episode change".to_string(),
                    SyncMode::Incremental => "changes from the durable watermark".to_string(),
                },
                self.resume_from.label()
            ));
        } else if self.paging == SyncPaging::LegacyWindow {
            message = Some(
                "The source backend cannot answer modification-ordered pages, so this run used \
                 one bounded start-time window and advanced no watermark."
                    .to_string(),
            );
            hint = Some(
                "Use a source backend with modification-watermark support (Turso or redb) for \
                 incremental sync."
                    .to_string(),
            );
        } else if !self.durable_watermark && self.mode == SyncMode::Incremental {
            message = Some(
                "The source backend cannot persist a sync watermark, so this run scanned from \
                 the beginning; the next incremental run will do the same."
                    .to_string(),
            );
        }

        SyncResult {
            status: self.status,
            mode: self.mode,
            resume_from: self.resume_from.label(),
            watermark: self.watermark.map(|w| w.to_rfc3339()),
            durable_watermark: self.durable_watermark,
            paging: paging.to_string(),
            episodes_synced: self.episodes_synced,
            episodes_deleted: self.episodes_deleted,
            patterns_synced: self.patterns_synced,
            heuristics_synced: self.heuristics_synced,
            summaries_synced: self.summaries_synced,
            conflicts_resolved: 0,
            errors: self.errors,
            warnings: self.warnings,
            pages_scanned: self.pages_scanned,
            duration_ms: self.duration_ms,
            force,
            message,
            hint,
        }
    }
}
