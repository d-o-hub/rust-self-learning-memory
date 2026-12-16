//! Reading the authoritative store into an archive and writing it back.
//!
//! Export pages through the authoritative backend with keyset pagination, so a
//! store larger than one query window, or older than a year, is exported
//! completely. A backend that cannot page is only accepted when its single
//! window returned everything the store holds; otherwise the export fails
//! rather than publish a truncated archive.

use std::sync::Arc;

use anyhow::{Context, bail};
use chrono::{DateTime, Utc};
use do_memory_core::{
    Episode, Error, MAX_QUERY_LIMIT, Pattern, SelfLearningMemory, StorageBackend,
};
use uuid::Uuid;

/// Upper bound on pages, so a misbehaving backend cannot loop forever.
///
/// Lowered under `cfg(test)` so the guard itself is reachable in a test.
const MAX_PAGES: usize = if cfg!(test) { 8 } else { 100_000 };

/// The backend a backup reads from: the durable slot, which is also the only
/// slot in a redb-only deployment.
#[must_use]
pub fn authoritative(memory: &SelfLearningMemory) -> Option<Arc<dyn StorageBackend>> {
    memory
        .turso_storage()
        .or_else(|| memory.cache_storage())
        .cloned()
}

/// Every episode stored in `backend`, oldest first.
pub async fn episodes(backend: &Arc<dyn StorageBackend>) -> anyhow::Result<Vec<Episode>> {
    let since = DateTime::<Utc>::from_timestamp(0, 0).context("epoch is a valid timestamp")?;
    let mut collected: Vec<Episode> = Vec::new();
    let mut cursor: Option<(DateTime<Utc>, Uuid)> = None;

    for _ in 0..MAX_PAGES {
        match backend
            .query_episodes_modified_since_paged(since, cursor, Some(MAX_QUERY_LIMIT))
            .await
        {
            Ok(page) => {
                if page.is_empty() {
                    return Ok(collected);
                }
                let next_cursor = page
                    .last()
                    .map(|(episode, modified_at)| (*modified_at, episode.episode_id));
                collected.extend(page.into_iter().map(|(episode, _)| episode));
                if next_cursor == cursor {
                    bail!("backend returned the same page twice; refusing a partial export");
                }
                cursor = next_cursor;
            }
            Err(Error::CapabilityUnavailable { .. }) => {
                // Legacy window: only trustworthy when it did not hit the cap.
                let window = backend
                    .query_episodes_since(since, Some(MAX_QUERY_LIMIT))
                    .await
                    .context("query episodes")?;
                if window.len() >= MAX_QUERY_LIMIT {
                    bail!(
                        "backend cannot page and its query window is full ({MAX_QUERY_LIMIT}); \
                         a complete archive cannot be written from it"
                    );
                }
                return Ok(window);
            }
            Err(error) => return Err(error).context("query episodes"),
        }
    }

    bail!("backend kept paging past {MAX_PAGES} pages; refusing a partial export")
}

/// Every pattern stored in `backend`.
///
/// The strict scan, not the tolerant list: a backend may hold a row it cannot
/// decode, and a copy that silently omits it would still pass `verify` because
/// the envelope only counts the rows that were read (#1385).
pub async fn patterns(backend: &Arc<dyn StorageBackend>) -> anyhow::Result<Vec<Pattern>> {
    let scan = backend
        .scan_all_patterns()
        .await
        .context("query patterns")?;
    if !scan.is_complete() {
        let refused: Vec<String> = scan
            .rejected
            .iter()
            .map(|row| format!("{} ({})", row.key, row.reason))
            .collect();
        bail!(
            "{} stored pattern row(s) could not be read, so a complete archive cannot be \
             written: {}",
            refused.len(),
            refused.join("; ")
        );
    }
    Ok(scan.patterns)
}

/// One backend a restore writes to, named for the report.
pub struct Destination {
    /// Label the restore's error messages name this backend by.
    pub name: &'static str,
    /// The handle itself; a restore only reads and writes through it.
    pub backend: Arc<dyn StorageBackend>,
}

/// The attached backends, once per distinct handle.
///
/// A redb-only deployment attaches the same `Arc` in the durable and cache
/// slots. Visiting it twice would double every write and count the same record
/// twice, so an aliased handle is restored through once (#1379).
pub fn destinations(memory: &SelfLearningMemory) -> Vec<Destination> {
    let mut found: Vec<Destination> = Vec::new();
    for (name, attached) in [
        ("Turso", memory.turso_storage()),
        ("cache", memory.cache_storage()),
    ] {
        let Some(backend) = attached.cloned() else {
            continue;
        };
        if found
            .iter()
            .any(|seen| Arc::ptr_eq(&seen.backend, &backend))
        {
            continue;
        }
        found.push(Destination { name, backend });
    }
    found
}

/// What a restore attempted and what failed.
#[derive(Debug, Default)]
pub struct ImportOutcome {
    pub episodes_stored: usize,
    pub patterns_stored: usize,
    pub errors: Vec<String>,
}

/// Write episodes and then patterns into every destination.
///
/// Episodes go first: a pattern's `evidence` names episodes, so importing the
/// pattern after its episodes keeps the link resolvable.
///
/// There is no `dry_run` here on purpose: a preview stops at the plan, so the
/// one path that reaches this writer is a restore that means to write (#1379).
pub async fn import(
    destinations: &[Destination],
    episodes: &[Episode],
    patterns: &[Pattern],
) -> ImportOutcome {
    let mut outcome = ImportOutcome::default();

    for episode in episodes {
        let mut stored = false;
        for destination in destinations {
            if let Err(error) = destination.backend.store_episode(episode).await {
                outcome.errors.push(format!(
                    "failed to restore episode {} to {}: {error}",
                    episode.episode_id, destination.name
                ));
            } else {
                stored = true;
            }
        }
        if stored {
            outcome.episodes_stored += 1;
        }
    }

    for pattern in patterns {
        let mut stored = false;
        for destination in destinations {
            if let Err(error) = destination.backend.store_pattern(pattern).await {
                outcome.errors.push(format!(
                    "failed to restore pattern {} to {}: {error}",
                    pattern.id(),
                    destination.name
                ));
            } else {
                stored = true;
            }
        }
        if stored {
            outcome.patterns_stored += 1;
        }
    }

    outcome
}
