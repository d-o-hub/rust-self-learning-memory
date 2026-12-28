//! Turso → redb reconciliation engine for `storage sync` (issues #1330, #1444).
//!
//! The engine pages the durable source in **modification order** through
//! [`StorageBackend::query_episode_changes_since_paged`], so:
//!
//! * an edit made now to an episode whose `start_time` is older than any fixed
//!   lookback still reaches the cache (the legacy
//!   `query_episodes_since(1h|24h, MAX_QUERY_LIMIT)` filtered on `start_time`
//!   and returned one capped page);
//! * more than [`MAX_QUERY_LIMIT`] modifications arrive, including modifications
//!   that share a timestamp across a page boundary (the cursor is the full
//!   `(modified_at, episode_id)` key, so ties are neither skipped nor repeated);
//! * a full (`--force`) run is a complete change scan from the epoch, which can
//!   fill an empty destination with old episodes and replay durable tombstones;
//! * confirmed deletions replay in stream order, while `--dry-run` previews them
//!   without writing or advancing the checkpoint.
//!
//! Resume is the source backend's durable watermark (inclusive): it advances
//! only after a whole page was written, so a failed page or a restart after
//! downtime re-scans that page instead of re-basing a time window forward past
//! the missed modifications. Without durable watermark support the run scans
//! from the epoch and says so in its report rather than pretending to be
//! incremental.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use do_memory_core::{EpisodeSyncChange, Error, MAX_QUERY_LIMIT, StorageBackend, SyncDestination};
use uuid::Uuid;

use super::sync_result::{SyncMode, SyncStatus};

mod write;

/// Episodes read per keyset page; the storage layer's own upper bound.
pub(super) const SYNC_PAGE_SIZE: usize = MAX_QUERY_LIMIT;

/// How the source is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SyncPaging {
    /// Modification-ordered keyset pages
    /// ([`StorageBackend::query_episodes_modified_since_paged`]).
    ModificationKeyset,
    /// The source cannot answer modification pages, so a single bounded
    /// `query_episodes_since` window was used. Reported, never silent.
    LegacyWindow,
}

/// Where a run starts reading the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResumePoint {
    /// No durable progress recorded: read the whole selected source.
    Epoch,
    /// Resume from the last fully written modification watermark (inclusive).
    Watermark(DateTime<Utc>),
}

impl ResumePoint {
    /// Inclusive `since` handed to the source query.
    fn since(self) -> DateTime<Utc> {
        match self {
            Self::Epoch => DateTime::<Utc>::from_timestamp_millis(0).unwrap_or_else(Utc::now),
            Self::Watermark(watermark) => watermark,
        }
    }

    /// Stable single-token rendering for the machine-readable result.
    pub(super) fn label(self) -> String {
        match self {
            Self::Epoch => "epoch".to_string(),
            Self::Watermark(watermark) => watermark.to_rfc3339(),
        }
    }
}

/// What one run was asked to do.
#[derive(Debug, Clone)]
pub(super) struct SyncOptions {
    /// `--force`: scan every episode instead of resuming.
    pub full: bool,
    /// `--dry-run`: report the plan and write nothing.
    pub dry_run: bool,
    /// Episodes per keyset page, clamped to `1..=`[`MAX_QUERY_LIMIT`].
    pub page_size: usize,
    /// Cache whose checkpoint this run reads and advances (issue #1331).
    pub destination: SyncDestination,
}

impl SyncOptions {
    pub(super) fn new(full: bool, dry_run: bool) -> Self {
        Self {
            full,
            dry_run,
            page_size: SYNC_PAGE_SIZE,
            destination: SyncDestination::legacy(),
        }
    }

    /// Scope the checkpoint to `destination` (issue #1331).
    pub(super) fn with_destination(mut self, destination: SyncDestination) -> Self {
        self.destination = destination;
        self
    }

    /// Use a smaller page bound. Test-only helper: it exists so a page boundary
    /// can be reached with a handful of fixtures.
    #[cfg(test)]
    pub(super) fn with_page_size(mut self, page_size: usize) -> Self {
        self.page_size = page_size;
        self
    }
}

/// Counts and outcome of one run, before the CLI renders them.
#[derive(Debug)]
pub(super) struct SyncReport {
    pub status: SyncStatus,
    pub mode: SyncMode,
    pub paging: SyncPaging,
    /// Where this run started reading.
    pub resume_from: ResumePoint,
    /// Highest modification watermark that is fully written to the cache.
    pub watermark: Option<DateTime<Utc>>,
    /// Whether the source can persist the watermark across processes.
    pub durable_watermark: bool,
    pub episodes_synced: usize,
    pub episodes_deleted: usize,
    pub patterns_synced: usize,
    pub heuristics_synced: usize,
    pub summaries_synced: usize,
    pub errors: usize,
    pub warnings: usize,
    pub pages_scanned: usize,
    pub duration_ms: u64,
    /// Actionable description of the required write that failed, if any.
    pub failure: Option<String>,
}

impl SyncReport {
    fn new(mode: SyncMode, durable_watermark: bool) -> Self {
        Self {
            status: SyncStatus::Completed,
            mode,
            paging: SyncPaging::ModificationKeyset,
            resume_from: ResumePoint::Epoch,
            watermark: None,
            durable_watermark,
            episodes_synced: 0,
            episodes_deleted: 0,
            patterns_synced: 0,
            heuristics_synced: 0,
            summaries_synced: 0,
            errors: 0,
            warnings: 0,
            pages_scanned: 0,
            duration_ms: 0,
            failure: None,
        }
    }

    /// Record a required failure: the cache is now incomplete.
    fn fail(&mut self, message: String) {
        self.status = SyncStatus::Incomplete;
        self.errors += 1;
        if self.failure.is_none() {
            self.failure = Some(message);
        }
    }
}

/// Linked records mirrored next to one episode.
#[derive(Debug, Default)]
struct LinkedCounts {
    patterns: usize,
    heuristics: usize,
    summaries: usize,
    warnings: usize,
}

/// Run one `storage sync` pass. Every outcome is a [`SyncReport`]; a required
/// failure is reported rather than returned, so the caller can print one
/// machine-readable result before exiting non-zero.
pub(super) async fn run_sync(
    source: &Arc<dyn StorageBackend>,
    destination: &Arc<dyn StorageBackend>,
    options: SyncOptions,
    progress: &dyn Fn(&str),
) -> SyncReport {
    let started = std::time::Instant::now();
    let mode = if options.full {
        SyncMode::Full
    } else {
        SyncMode::Incremental
    };
    let mut report = SyncReport::new(mode, source.supports_sync_watermarks());

    // Resume point: a forced run rescans the whole source; an incremental run
    // continues from the durable watermark so downtime cannot skip changes.
    let resume = if options.full {
        ResumePoint::Epoch
    } else {
        match source.load_sync_watermark(&options.destination).await {
            Ok(Some(watermark)) => ResumePoint::Watermark(watermark),
            Ok(None) => ResumePoint::Epoch,
            Err(e) => {
                report.resume_from = ResumePoint::Epoch;
                report.duration_ms = started.elapsed().as_millis() as u64;
                report.fail(format!(
                    "could not read the durable sync watermark from the source backend: {e}"
                ));
                return report;
            }
        }
    };
    report.resume_from = resume;

    if options.dry_run {
        report.status = SyncStatus::DryRun;
    }

    let since = resume.since();
    let page_size = options.page_size.clamp(1, MAX_QUERY_LIMIT);
    let mut cursor: Option<(DateTime<Utc>, Uuid)> = None;

    progress(&format!(
        "Reading episodes modified since {} (page size {page_size})",
        since.to_rfc3339()
    ));

    loop {
        let page = match source
            .query_episode_changes_since_paged(since, cursor, Some(page_size))
            .await
        {
            Ok(page) => page,
            Err(Error::CapabilityUnavailable { .. }) => {
                scan_legacy_window(
                    source,
                    destination,
                    since,
                    options.dry_run,
                    &mut report,
                    progress,
                )
                .await;
                break;
            }
            Err(e) => {
                report.fail(format!(
                    "stopped before the page after {cursor:?}: the source could not page \
                     episodes modified since {since}: {e}"
                ));
                break;
            }
        };

        let mut page = page;
        if let Some((cursor_at, cursor_id)) = cursor {
            page.retain(|change| change.cursor() > (cursor_at, cursor_id));
        }
        page.sort_by_key(EpisodeSyncChange::cursor);

        let Some(next) = page.last().map(EpisodeSyncChange::cursor) else {
            break;
        };
        let page_len = page.len();
        if options.dry_run {
            let Some(next_cursor) = preview_page(&page, next, page_size, &mut report, progress)
            else {
                break;
            };
            cursor = Some(next_cursor);
            continue;
        }

        if !write::replay_page(source, destination, &page, &mut report, progress).await {
            report.duration_ms = started.elapsed().as_millis() as u64;
            return report;
        }

        // The whole page is written: advance the watermark, then persist it so a
        // restart resumes here instead of re-basing a time window.
        report.watermark = Some(next.0);
        report.pages_scanned += 1;
        if let Err(e) = source
            .save_sync_watermark(&options.destination, next.0)
            .await
        {
            report.fail(format!(
                "the page up to {} was written to the cache but the durable sync watermark \
                 could not be saved to the source: {e}",
                next.0.to_rfc3339()
            ));
            report.duration_ms = started.elapsed().as_millis() as u64;
            return report;
        }

        if page_len < page_size {
            break;
        }
        cursor = Some(next);
    }

    report.duration_ms = started.elapsed().as_millis() as u64;
    report
}

fn preview_page(
    page: &[EpisodeSyncChange],
    next: (DateTime<Utc>, Uuid),
    page_size: usize,
    report: &mut SyncReport,
    progress: &dyn Fn(&str),
) -> Option<(DateTime<Utc>, Uuid)> {
    let mut episode_count = 0;
    let mut deletions = Vec::new();
    for change in page {
        match change {
            EpisodeSyncChange::Upsert { .. } => episode_count += 1,
            EpisodeSyncChange::Delete { episode_id, .. } => deletions.push(*episode_id),
        }
    }
    progress(&format!(
        "Page {}: previewing {} episodes and {} deletions",
        report.pages_scanned + 1,
        episode_count,
        deletions.len()
    ));
    for episode_id in deletions {
        progress(&format!("Would delete episode {episode_id} from the cache"));
        report.episodes_deleted += 1;
    }
    report.pages_scanned += 1;
    (page.len() >= page_size).then_some(next)
}

/// Degraded single-page path for a source without modification pagination.
///
/// The window is still `query_episodes_since`'s start-time filter and capped at
/// [`MAX_QUERY_LIMIT`], so the report marks the run as a legacy window and no
/// watermark is advanced: nothing about that scan proves the cache is caught up.
async fn scan_legacy_window(
    source: &Arc<dyn StorageBackend>,
    destination: &Arc<dyn StorageBackend>,
    since: DateTime<Utc>,
    dry_run: bool,
    report: &mut SyncReport,
    progress: &dyn Fn(&str),
) {
    report.paging = SyncPaging::LegacyWindow;
    progress(
        "Source does not support modification-ordered pages; using one bounded \
         start-time window instead",
    );
    let episodes = match source
        .query_episodes_since(since, Some(MAX_QUERY_LIMIT))
        .await
    {
        Ok(episodes) => episodes,
        Err(e) => {
            report.fail(format!(
                "the source could not list episodes since {}: {e}",
                since.to_rfc3339()
            ));
            return;
        }
    };

    if dry_run {
        report.pages_scanned = 1;
        return;
    }

    match write::write_episodes(destination, &episodes, progress).await {
        Ok(written) => report.episodes_synced += written,
        Err((written, failure)) => {
            report.episodes_synced += written;
            report.fail(failure);
            return;
        }
    }

    let mut linked = LinkedCounts::default();
    for episode in &episodes {
        write::mirror_linked_records(source, destination, episode, &mut linked, progress).await;
    }
    report.patterns_synced += linked.patterns;
    report.heuristics_synced += linked.heuristics;
    report.summaries_synced += linked.summaries;
    report.warnings += linked.warnings;
    report.pages_scanned = 1;
}

#[cfg(test)]
#[path = "sync_deletion_tests.rs"]
mod deletion_tests;
#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;
