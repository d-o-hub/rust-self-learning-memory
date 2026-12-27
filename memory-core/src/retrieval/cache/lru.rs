//! # Query Cache Implementation
//!
//! LRU cache with TTL for query results to improve retrieval performance.
//! Target: 2-3x speedup for repeated queries with ≥40% cache hit rate.
//!
//! This module was split from retrieval/cache.rs to meet 500 LOC compliance.
//!
//! Entries are keyed by the complete [`CacheKey`] identity, and every auxiliary
//! structure is retired together with the LRU entry it describes, so the
//! bookkeeping is bounded by the configured capacity rather than by the number
//! of distinct queries ever seen (issues #1424, #1425).

// expect used with preceding invariant check - pattern is intentional
#![allow(clippy::expect_used)]

use crate::episode::Episode;
use crate::retrieval::cache::types::{
    CacheKey, CacheMetrics, CachedResult, DEFAULT_CACHE_TTL, DEFAULT_MAX_ENTRIES,
};
use lru::LruCache;
use parking_lot::RwLock;
use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Query cache with LRU eviction and TTL
///
/// Optimization: Uses `parking_lot::RwLock` instead of `std::sync::RwLock` to reduce
/// lock overhead (faster uncontended acquisition) and memory footprint (24 bytes vs 56 bytes).
/// `parking_lot` locks also provide better performance under high contention and do not
/// suffer from lock poisoning, simplifying the implementation by removing `.expect()` calls.
///
/// The hasher parameter exists so tests can force equal hashes for distinct
/// identities; production code always uses [`RandomState`].
pub struct QueryCache<S: BuildHasher + Clone = RandomState> {
    /// LRU cache storage, keyed by the full request identity
    cache: Arc<RwLock<LruCache<Arc<CacheKey>, CachedResult, S>>>,
    /// Domain index: maps domain -> the live keys of that domain (`Arc<str>` avoids cloning)
    domain_index: Arc<RwLock<HashMap<Arc<str>, HashSet<Arc<CacheKey>, S>, S>>>,
    /// Lazy invalidation: live keys marked for removal
    /// Entries are not removed immediately, but filtered on access
    invalidated: Arc<RwLock<HashSet<Arc<CacheKey>, S>>>,
    /// Cache metrics
    metrics: Arc<RwLock<CacheMetrics>>,
    /// Default TTL for new entries
    default_ttl: Duration,
    /// Maximum number of entries
    max_entries: usize,
    /// Monotonic index generation (ADR-074). Bumped on mutation/invalidation so
    /// keys from a prior generation cannot collide with post-mutation keys.
    index_generation: AtomicU64,
    /// Hasher shared by the LRU and both auxiliary sets, so a domain's key set
    /// can be created lazily with the same identity rules.
    hasher: S,
}

impl QueryCache<RandomState> {
    /// Create a new query cache with default settings
    #[must_use]
    pub fn new() -> Self {
        Self::with_capacity_and_ttl(DEFAULT_MAX_ENTRIES, DEFAULT_CACHE_TTL)
    }

    /// Create a new query cache with custom capacity and TTL
    #[must_use]
    pub fn with_capacity_and_ttl(capacity: usize, ttl: Duration) -> Self {
        Self::with_capacity_ttl_and_hasher(capacity, ttl, RandomState::new())
    }
}

impl<S: BuildHasher + Clone> QueryCache<S> {
    /// Create a cache with custom capacity, TTL and hasher.
    #[must_use]
    fn with_capacity_ttl_and_hasher(capacity: usize, ttl: Duration, hasher: S) -> Self {
        // Ensure capacity is at least 1 to create NonZeroUsize
        let safe_capacity = capacity.max(1);
        let hasher_for_sets = hasher.clone();
        let cache = LruCache::with_hasher(
            NonZeroUsize::new(safe_capacity)
                .expect("QueryCache: capacity is guaranteed to be non-zero after max(1)"),
            hasher.clone(),
        );
        let metrics = CacheMetrics {
            capacity: safe_capacity,
            ..Default::default()
        };

        Self {
            cache: Arc::new(RwLock::new(cache)),
            domain_index: Arc::new(RwLock::new(HashMap::with_hasher(hasher.clone()))),
            invalidated: Arc::new(RwLock::new(HashSet::with_hasher(hasher))),
            metrics: Arc::new(RwLock::new(metrics)),
            default_ttl: ttl,
            max_entries: safe_capacity,
            index_generation: AtomicU64::new(0),
            hasher: hasher_for_sets,
        }
    }

    /// Current index generation for cache identity (ADR-074 / S1.2).
    #[must_use]
    pub fn index_generation(&self) -> u64 {
        self.index_generation.load(Ordering::Acquire)
    }

    /// Bump index generation after mutations that change retrieval results.
    ///
    /// Returns the new generation value.
    pub fn bump_index_generation(&self) -> u64 {
        self.index_generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Get a cached query result
    #[must_use]
    pub fn get(&self, key: &CacheKey) -> Option<Vec<Arc<Episode>>> {
        use crate::monitoring::metrics::{CacheLayer, RetrievalOutcome, global_retrieval_metrics};

        // Fast path: a key marked for lazy invalidation is a miss (issue #1424:
        // the marker is compared by full identity, not by a digest).
        {
            let invalidated = self.invalidated.read();
            if invalidated.contains(key) {
                let mut metrics = self.metrics.write();
                metrics.misses += 1;
                global_retrieval_metrics().record_cache(CacheLayer::Query, RetrievalOutcome::Miss);
                return None;
            }
        }

        let mut cache = self.cache.write();
        let mut metrics = self.metrics.write();

        // Check if entry exists and is not expired
        if let Some(result) = cache.get(key) {
            // Check if expired
            if result.is_expired() {
                // Remove expired entry and retire its bookkeeping with it
                cache.pop(key);
                drop(cache);
                drop(metrics);
                self.retire(key);

                let mut metrics = self.metrics.write();
                metrics.misses += 1;
                metrics.evictions += 1;
                metrics.size = self.cache.read().len();
                global_retrieval_metrics().record_cache(CacheLayer::Query, RetrievalOutcome::Miss);
                return None;
            }

            // Cache hit - clone the Arc pointers from the slice
            metrics.hits += 1;
            global_retrieval_metrics().record_cache(CacheLayer::Query, RetrievalOutcome::Hit);
            let episodes: Vec<Arc<Episode>> = result.episodes.to_vec();
            Some(episodes)
        } else {
            // Cache miss
            metrics.misses += 1;
            metrics.size = cache.len();
            global_retrieval_metrics().record_cache(CacheLayer::Query, RetrievalOutcome::Miss);
            None
        }
    }

    /// Store a query result in the cache
    pub fn put(&self, key: CacheKey, episodes: Vec<Arc<Episode>>) {
        // Convert Vec<Arc<Episode>> to Arc<[Arc<Episode>]>
        // This is zero-copy for the episodes themselves
        let episodes_slice: Arc<[Arc<Episode>]> = episodes.into();
        let cached_result = CachedResult {
            episodes: episodes_slice,
            cached_at: Instant::now(),
            ttl: self.default_ttl,
        };
        let key = Arc::new(key);

        let (replaced, evicted) = {
            let mut cache = self.cache.write();
            let replaced = cache.contains(key.as_ref());
            // `push` reports the entry it evicted, so the bookkeeping can be
            // retired for exactly that key instead of growing without bound.
            let evicted = cache.push(Arc::clone(&key), cached_result);
            (replaced, evicted)
        };

        // A fresh value makes a previously invalidated key readable again.
        self.invalidated.write().remove(key.as_ref());

        let evicted_an_entry = evicted.is_some();
        if let Some((evicted_key, _)) = evicted {
            self.retire(evicted_key.as_ref());
        }

        // Update domain index: only live keys are indexed, and `Arc<str>` clone
        // is cheap (just a ref count increment).
        if let Some(ref domain) = key.domain {
            self.domain_index
                .write()
                .entry(Arc::clone(domain))
                .or_insert_with(|| HashSet::with_hasher(self.hasher.clone()))
                .insert(Arc::clone(&key));
        }

        // Update metrics
        let mut metrics = self.metrics.write();
        metrics.size = self.cache.read().len();

        // If this was an update (not a new entry), don't count as eviction
        if replaced {
            return;
        }

        // A newly added entry that pushed the cache past capacity evicted a row
        if evicted_an_entry {
            metrics.evictions += 1;
        }
    }

    /// Invalidate all cached entries (use for cross-domain changes)
    pub fn invalidate_all(&self) {
        let mut cache = self.cache.write();
        let count = cache.len();
        cache.clear();

        // Clear domain index
        self.domain_index.write().clear();

        // Clear invalidation set
        self.invalidated.write().clear();

        // Update metrics
        let mut metrics = self.metrics.write();
        metrics.size = 0;
        metrics.invalidations += count as u64;

        // ADR-074: bump generation so new keys cannot collide with pre-mutation entries
        drop(metrics);
        self.bump_index_generation();
    }

    /// Invalidate entries for a specific domain
    ///
    /// This is more efficient than `invalidate_all()` for multi-domain workloads
    /// because it only clears entries for the specified domain.
    ///
    /// # Arguments
    ///
    /// * `domain` - The domain to invalidate
    pub fn invalidate_domain(&self, domain: &str) {
        // First, read the live keys of this domain (read lock, released at once)
        let keys_to_invalidate = {
            let domain_index = self.domain_index.read();
            domain_index.get(domain).cloned()
        };

        let Some(keys) = keys_to_invalidate else {
            // Domain not found: no-op (already cleared or never existed)
            return;
        };

        // Mark only entries that are still physically present: an evicted or
        // expired key must not leave a marker behind (issue #1425).
        let live: Vec<Arc<CacheKey>> = {
            let cache = self.cache.read();
            keys.iter()
                .filter(|key| cache.peek(key.as_ref()).is_some())
                .cloned()
                .collect()
        };
        if live.is_empty() {
            self.domain_index.write().remove(domain);
            return;
        }

        {
            let mut invalidated = self.invalidated.write();
            for key in &live {
                invalidated.insert(Arc::clone(key));
            }
        }

        // Membership is retired now; the entries themselves stay lazily invalid
        // until they are read again or evicted.
        self.domain_index.write().remove(domain);

        // Update metrics
        {
            let mut metrics = self.metrics.write();
            metrics.invalidations += live.len() as u64;
        }

        // ADR-074: domain mutation still advances generation for identity
        self.bump_index_generation();
    }

    /// Retire the bookkeeping of one key: its domain membership and any marker.
    ///
    /// Called whenever the LRU drops a row (eviction or expiry), so the
    /// auxiliary structures stay bounded by the live entries.
    fn retire(&self, key: &CacheKey) {
        self.invalidated.write().remove(key);

        if let Some(domain) = key.domain.as_ref() {
            let mut domain_index = self.domain_index.write();
            if let Some(keys) = domain_index.get_mut(domain.as_ref()) {
                keys.remove(key);
                if keys.is_empty() {
                    domain_index.remove(domain.as_ref());
                }
            }
        }
    }

    /// Get current cache metrics
    #[must_use]
    pub fn metrics(&self) -> CacheMetrics {
        let metrics = self.metrics.read();
        metrics.clone()
    }

    /// Clear all metrics
    pub fn clear_metrics(&self) {
        let mut metrics = self.metrics.write();
        *metrics = CacheMetrics {
            capacity: self.max_entries,
            ..Default::default()
        };
    }

    /// Get cache size (number of entries)
    ///
    /// Note: This returns the physical size of the cache, which may include
    /// entries that are marked for lazy invalidation. These entries will be
    /// filtered out when accessed via `get()`.
    #[must_use]
    pub fn size(&self) -> usize {
        self.cache.read().len()
    }

    /// Get effective cache size (excluding invalidated entries)
    ///
    /// This returns the logical size of the cache, excluding entries that
    /// are marked for lazy invalidation.
    ///
    /// The subtraction must be *intersected* with what is still physically
    /// present: an invalidated hash can already have been evicted by the LRU,
    /// so counting the whole invalidated set under-reports the size (LESSON-009).
    /// `peek()` is deliberate — it must not disturb recency while measuring.
    #[must_use]
    pub fn effective_size(&self) -> usize {
        let cache = self.cache.read();
        let invalidated = self.invalidated.read();

        // Count how many invalidated keys are actually present in the cache
        // to accurately reflect the logical size after physical evictions.
        let actual_invalidated_count = invalidated
            .iter()
            .filter(|key| cache.peek(key.as_ref()).is_some())
            .count();

        cache.len().saturating_sub(actual_invalidated_count)
    }

    /// Check if cache is empty
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cache.read().is_empty()
    }

    /// Number of indexed `(domain, key)` memberships and lazy invalidation
    /// markers. Exposed for the bound assertions in `cache/tests.rs`.
    #[cfg(test)]
    pub(crate) fn bookkeeping_sizes(&self) -> (usize, usize) {
        let memberships = self
            .domain_index
            .read()
            .values()
            .map(std::collections::HashSet::len)
            .sum();
        (memberships, self.invalidated.read().len())
    }
}

#[cfg(test)]
impl QueryCache<ConstantHasher> {
    /// Build a cache whose hasher forces every key into one bucket.
    pub(crate) fn with_colliding_hasher(capacity: usize, ttl: Duration) -> Self {
        Self::with_capacity_ttl_and_hasher(capacity, ttl, ConstantHasher)
    }
}

impl Default for QueryCache<RandomState> {
    fn default() -> Self {
        Self::new()
    }
}

/// A hasher that maps every identity to bucket zero, so keys that are unequal
/// still collide. Test-only: it makes the "compare full identity, not a digest"
/// contract observable.
#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct ConstantHasher;

#[cfg(test)]
impl std::hash::Hasher for ConstantHasher {
    fn finish(&self) -> u64 {
        0
    }

    fn write(&mut self, _bytes: &[u8]) {}
}

#[cfg(test)]
impl BuildHasher for ConstantHasher {
    type Hasher = ConstantHasher;

    fn build_hasher(&self) -> Self::Hasher {
        ConstantHasher
    }
}
