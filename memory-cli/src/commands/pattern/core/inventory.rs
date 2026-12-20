//! Deterministic pattern inventory for inspection commands (issue #1430).
//!
//! `pattern list` and `pattern effectiveness` are inventories, not
//! recommendations: they must see every stored pattern *before* filtering.
//! `SelfLearningMemory::retrieve_relevant_patterns` is not an inventory — it
//! ranks against a [`do_memory_core::types::TaskContext`], deduplicates,
//! truncates to the caller's limit and records a retrieval for every pattern
//! it returns (`memory-core/src/memory/retrieval/patterns.rs`), so a pattern
//! that only matches the requested type or threshold can sit below the cutoff
//! and inspecting the store mutates the effectiveness data being reported.
//!
//! [`do_memory_core::SelfLearningMemory::get_all_patterns`] is the inventory
//! API: it hydrates from memory → redb → Turso, keys by pattern id and never
//! touches the effectiveness counters.

use do_memory_core::patterns::Pattern;
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// Enumerate a pattern set for inspection in a deterministic order.
///
/// Backends hand back the contents of a hash map, so the incoming order is not
/// stable. Deduplicate by pattern id (a backend may surface a row the in-memory
/// cache already holds) and order by id so equal report scores always resolve
/// the same way across runs.
#[must_use]
pub fn enumerate_patterns<I>(patterns: I) -> Vec<Pattern>
where
    I: IntoIterator<Item = Pattern>,
{
    let mut by_id: BTreeMap<_, _> = BTreeMap::new();
    for pattern in patterns {
        by_id.entry(pattern.id()).or_insert(pattern);
    }
    by_id.into_values().collect()
}

/// Report ordering: `score` descending, then pattern id ascending.
///
/// The id tie-break is what makes equal scores deterministic. A `NaN` score
/// (not produced today, but cheap to keep total) falls back to id order.
#[must_use]
pub fn cmp_score_desc_id_asc(a_score: f32, a_id: &str, b_score: f32, b_id: &str) -> Ordering {
    b_score
        .partial_cmp(&a_score)
        .unwrap_or(Ordering::Equal)
        .then_with(|| a_id.cmp(b_id))
}
