//! # Query Cache Tests
//!
//! Test suite for the query cache.

#[cfg(test)]
mod cache_tests {
    use crate::episode::Episode;
    use crate::retrieval::cache::lru::QueryCache;
    use crate::retrieval::cache::types::{CacheKey, DEFAULT_CACHE_TTL};
    use crate::types::{ComplexityLevel, TaskContext, TaskType};
    use chrono;
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::Duration;
    use uuid::Uuid;

    fn create_test_episode(id: &str) -> Arc<Episode> {
        Arc::new(Episode {
            episode_id: Uuid::parse_str(id).unwrap_or_else(|_| Uuid::new_v4()),
            task_type: TaskType::CodeGeneration,
            task_description: "test task".to_string(),
            context: TaskContext::default(),
            start_time: chrono::Utc::now(),
            end_time: None,
            steps: vec![],
            outcome: None,
            reward: None,
            reflection: None,
            patterns: vec![],
            heuristics: vec![],
            applied_patterns: vec![],
            salient_features: None,
            tags: vec![],
            checkpoints: vec![],
            metadata: HashMap::new(),
        })
    }

    #[test]
    fn test_cache_hit() {
        let cache = QueryCache::new();
        let key = CacheKey::new("test query".to_string());
        let episodes = vec![create_test_episode("ep1")];

        // Cache miss initially
        assert!(cache.get(&key).is_none());

        // Put in cache
        cache.put(key.clone(), episodes);

        // Cache hit
        let result = cache.get(&key);
        assert!(result.is_some());
        assert_eq!(result.unwrap().len(), 1);

        // Check metrics
        let metrics = cache.metrics();
        assert_eq!(metrics.hits, 1);
        assert_eq!(metrics.misses, 1);
        assert_eq!(metrics.hit_rate(), 0.5);
    }

    #[test]
    fn test_cache_expiration() {
        let cache = QueryCache::with_capacity_and_ttl(100, Duration::from_millis(10));
        let key = CacheKey::new("test query".to_string());
        let episodes = vec![create_test_episode("ep1")];

        cache.put(key.clone(), episodes);

        // Immediate hit
        assert!(cache.get(&key).is_some());

        // Wait for expiration
        std::thread::sleep(Duration::from_millis(15));

        // Should be expired
        assert!(cache.get(&key).is_none());
    }

    #[test]
    fn test_cache_invalidation() {
        let cache = QueryCache::new();
        let key1 = CacheKey::new("query1".to_string());
        let key2 = CacheKey::new("query2".to_string());

        cache.put(key1.clone(), vec![create_test_episode("ep1")]);
        cache.put(key2.clone(), vec![create_test_episode("ep2")]);

        assert_eq!(cache.size(), 2);

        // Invalidate all
        cache.invalidate_all();

        assert_eq!(cache.size(), 0);
        assert!(cache.get(&key1).is_none());
        assert!(cache.get(&key2).is_none());

        let metrics = cache.metrics();
        assert_eq!(metrics.invalidations, 2);
    }

    #[test]
    fn test_lru_eviction() {
        let cache = QueryCache::with_capacity_and_ttl(2, DEFAULT_CACHE_TTL);

        let key1 = CacheKey::new("query1".to_string());
        let key2 = CacheKey::new("query2".to_string());
        let key3 = CacheKey::new("query3".to_string());

        cache.put(key1.clone(), vec![create_test_episode("ep1")]);
        cache.put(key2.clone(), vec![create_test_episode("ep2")]);

        // Cache should have 2 entries
        assert_eq!(cache.size(), 2);

        // Add third entry, should evict oldest (key1)
        cache.put(key3.clone(), vec![create_test_episode("ep3")]);

        assert_eq!(cache.size(), 2);
        assert!(cache.get(&key1).is_none()); // Evicted
        assert!(cache.get(&key2).is_some()); // Still present
        assert!(cache.get(&key3).is_some()); // Newly added

        let metrics = cache.metrics();
        assert_eq!(metrics.evictions, 1);
    }

    #[test]
    fn unequal_keys_with_equal_hashes_do_not_share_a_result() {
        // Every identity lands in the same bucket, so only the full key can
        // separate these entries (issue #1424).
        let cache = QueryCache::with_colliding_hasher(8, DEFAULT_CACHE_TTL);
        let first = CacheKey::new("first query".to_string());
        let second = CacheKey::new("second query".to_string());
        let first_episode = create_test_episode("11111111-1111-1111-1111-111111111111");
        let second_episode = create_test_episode("22222222-2222-2222-2222-222222222222");

        cache.put(first.clone(), vec![Arc::clone(&first_episode)]);
        cache.put(second.clone(), vec![Arc::clone(&second_episode)]);

        assert_eq!(
            cache.size(),
            2,
            "distinct identities occupy distinct entries"
        );

        let hit = cache.get(&first).expect("first query hits");
        assert_eq!(hit[0].episode_id, first_episode.episode_id);

        let hit = cache.get(&second).expect("second query hits");
        assert_eq!(hit[0].episode_id, second_episode.episode_id);
    }

    #[test]
    fn bookkeeping_is_bounded_by_live_entries() {
        let cache = QueryCache::with_capacity_and_ttl(2, DEFAULT_CACHE_TTL);

        for index in 0..500 {
            let domain = format!("domain-{}", index % 10);
            let key = CacheKey::new(format!("query{index}"))
                .with_domain(Some(domain))
                .with_language(Some(format!("lang-{}", index % 7)));
            cache.put(
                key,
                vec![create_test_episode("33333333-3333-3333-3333-333333333333")],
            );
        }

        let (memberships, invalidated) = cache.bookkeeping_sizes();
        assert_eq!(cache.size(), 2);
        assert!(
            memberships <= 2,
            "domain index grew to {memberships} memberships for 2 live entries"
        );
        assert_eq!(
            invalidated, 0,
            "no marker for a key that was never invalidated"
        );
    }

    #[test]
    fn a_fresh_put_makes_an_invalidated_key_readable_again() {
        let cache = QueryCache::new();
        let key = CacheKey::new("query1".to_string()).with_domain(Some("web".to_string()));

        cache.put(key.clone(), vec![create_test_episode("ep1")]);
        cache.invalidate_domain("web");
        assert!(cache.get(&key).is_none(), "invalidated entry is a miss");

        cache.put(key.clone(), vec![create_test_episode("ep1")]);
        assert!(
            cache.get(&key).is_some(),
            "fresh data must clear the stale marker"
        );
    }

    #[test]
    fn invalidating_an_evicted_domain_touches_only_live_entries() {
        let cache = QueryCache::with_capacity_and_ttl(1, DEFAULT_CACHE_TTL);
        let evicted = CacheKey::new("gone".to_string()).with_domain(Some("web".to_string()));
        let survivor = CacheKey::new("live".to_string()).with_domain(Some("data".to_string()));

        cache.put(evicted.clone(), vec![create_test_episode("ep1")]);
        cache.put(survivor.clone(), vec![create_test_episode("ep2")]);
        assert_eq!(cache.size(), 1, "the first entry was evicted");

        cache.invalidate_domain("web");

        assert_eq!(
            cache.bookkeeping_sizes(),
            (1, 0),
            "the evicted domain membership and marker are retired"
        );
        assert!(
            cache.get(&survivor).is_some(),
            "an unrelated domain still hits"
        );
        assert_eq!(cache.effective_size(), 1);
    }

    #[test]
    fn test_cache_key_with_filters() {
        let key1 = CacheKey::new("test".to_string())
            .with_domain(Some("web".to_string()))
            .with_task_type(Some("api".to_string()))
            .with_limit(5);

        let key2 = CacheKey::new("test".to_string())
            .with_domain(Some("web".to_string()))
            .with_task_type(Some("api".to_string()))
            .with_limit(5);

        let key3 = CacheKey::new("test".to_string())
            .with_domain(Some("data".to_string())) // Different domain
            .with_task_type(Some("api".to_string()))
            .with_limit(5);

        // Same keys should have same hash
        assert_eq!(key1.compute_hash(), key2.compute_hash());

        // Different keys should have different hash
        assert_ne!(key1.compute_hash(), key3.compute_hash());
    }

    #[test]
    fn test_metrics_effectiveness() {
        let cache = QueryCache::new();
        let key = CacheKey::new("test".to_string());
        let episodes = vec![create_test_episode("ep1")];

        cache.put(key.clone(), episodes);

        // Generate hits
        for _ in 0..10 {
            let _ = cache.get(&key);
        }

        let metrics = cache.metrics();
        assert!(metrics.is_effective()); // Should be > 40% hit rate
        assert!(metrics.hit_rate() > 0.9); // Should be ~90% (10 hits, 1 miss)
    }

    #[test]
    fn test_domain_based_invalidation() {
        let cache = QueryCache::new();

        // Create keys with different domains
        let key_web = CacheKey::new("query1".to_string()).with_domain(Some("web-api".to_string()));
        let key_data =
            CacheKey::new("query2".to_string()).with_domain(Some("data-processing".to_string()));
        let key_no_domain = CacheKey::new("query3".to_string());

        // Populate cache
        cache.put(key_web.clone(), vec![create_test_episode("ep1")]);
        cache.put(key_data.clone(), vec![create_test_episode("ep2")]);
        cache.put(key_no_domain.clone(), vec![create_test_episode("ep3")]);

        assert_eq!(cache.size(), 3);

        // Invalidate only web-api domain (lazy invalidation)
        cache.invalidate_domain("web-api");

        // Verify web-api entry was marked invalid (returns None on get)
        assert!(cache.get(&key_web).is_none());

        // Verify other entries remain
        assert!(cache.get(&key_data).is_some());
        assert!(cache.get(&key_no_domain).is_some());

        // Physical size includes invalidated entries, effective size doesn't
        assert_eq!(cache.size(), 3); // Physical: still in cache
        assert_eq!(cache.effective_size(), 2); // Logical: excluding invalidated

        // Check metrics
        let metrics = cache.metrics();
        assert_eq!(metrics.invalidations, 1);
    }

    #[test]
    fn test_domain_invalidation_multiple_entries() {
        let cache = QueryCache::new();

        // Create multiple entries for same domain
        let key1 = CacheKey::new("query1".to_string()).with_domain(Some("web-api".to_string()));
        let key2 = CacheKey::new("query2".to_string()).with_domain(Some("web-api".to_string()));
        let key3 = CacheKey::new("query3".to_string()).with_domain(Some("data".to_string()));

        cache.put(key1.clone(), vec![create_test_episode("ep1")]);
        cache.put(key2.clone(), vec![create_test_episode("ep2")]);
        cache.put(key3.clone(), vec![create_test_episode("ep3")]);

        assert_eq!(cache.size(), 3);

        // Invalidate web-api domain (should mark 2 entries invalid)
        cache.invalidate_domain("web-api");

        assert!(cache.get(&key1).is_none());
        assert!(cache.get(&key2).is_none());
        assert!(cache.get(&key3).is_some());

        // With lazy invalidation, physical size stays 3, effective is 1
        assert_eq!(cache.size(), 3);
        assert_eq!(cache.effective_size(), 1);

        let metrics = cache.metrics();
        assert_eq!(metrics.invalidations, 2);
    }

    #[test]
    fn test_domain_invalidation_nonexistent() {
        let cache = QueryCache::new();

        let key = CacheKey::new("query".to_string()).with_domain(Some("web-api".to_string()));

        cache.put(key.clone(), vec![create_test_episode("ep1")]);

        // Invalidate non-existent domain (should be no-op)
        cache.invalidate_domain("nonexistent-domain");

        // Original entry should still exist
        assert!(cache.get(&key).is_some());
        assert_eq!(cache.size(), 1);

        let metrics = cache.metrics();
        assert_eq!(metrics.invalidations, 0);
    }

    #[test]
    fn test_domain_invalidation_empty_cache() {
        let cache = QueryCache::new();

        // Invalidate on empty cache (should not panic)
        cache.invalidate_domain("any-domain");

        assert_eq!(cache.size(), 0);
        let metrics = cache.metrics();
        assert_eq!(metrics.invalidations, 0);
    }

    #[test]
    fn test_invalidate_all_clears_domain_index() {
        let cache = QueryCache::new();

        let key_web = CacheKey::new("query1".to_string()).with_domain(Some("web-api".to_string()));
        let key_data = CacheKey::new("query2".to_string()).with_domain(Some("data".to_string()));

        cache.put(key_web.clone(), vec![create_test_episode("ep1")]);
        cache.put(key_data.clone(), vec![create_test_episode("ep2")]);

        assert_eq!(cache.size(), 2);

        // Clear all
        cache.invalidate_all();

        assert_eq!(cache.size(), 0);

        // Add new entry with same domain - should work fine
        cache.put(key_web.clone(), vec![create_test_episode("ep3")]);
        assert_eq!(cache.size(), 1);

        // Invalidate domain should work correctly after invalidate_all
        cache.invalidate_domain("web-api");

        // With lazy invalidation, physical size is still 1, but entry is marked invalid
        assert_eq!(cache.size(), 1); // Physical size
        assert_eq!(cache.effective_size(), 0); // Logical size
        assert!(cache.get(&key_web).is_none()); // Verify it's actually invalid
    }

    #[test]
    fn test_cache_update() {
        let cache = QueryCache::new();
        let key = CacheKey::new("test".to_string());
        let episodes1 = vec![create_test_episode("ep1")];
        let episodes2 = vec![create_test_episode("ep2")];

        cache.put(key.clone(), episodes1);
        assert_eq!(cache.get(&key).unwrap().len(), 1);

        // Update existing entry
        cache.put(key.clone(), episodes2);
        assert_eq!(cache.get(&key).unwrap().len(), 1);

        let metrics = cache.metrics();
        assert_eq!(metrics.evictions, 0); // Update should not count as eviction
    }

    #[test]
    fn test_cache_is_empty_and_clear_metrics() {
        let cache = QueryCache::new();
        assert!(cache.is_empty());
        assert_eq!(cache.size(), 0);

        let key = CacheKey::new("test".to_string());
        cache.put(key.clone(), vec![create_test_episode("ep1")]);
        assert!(!cache.is_empty());

        cache.clear_metrics();
        let metrics = cache.metrics();
        assert_eq!(metrics.hits, 0);
        assert_eq!(metrics.misses, 0);
    }

    #[test]
    fn test_cache_default() {
        let cache = QueryCache::default();
        assert!(cache.is_empty());
        assert_eq!(cache.size(), 0);
    }

    // -------------------------------------------------------------------------
    // ADR-074 / S1.2: complete TaskContext cache identity
    // -------------------------------------------------------------------------

    fn base_context_key() -> CacheKey {
        CacheKey::new("implement authentication".to_string())
            .with_domain(Some("web-api".to_string()))
            .with_limit(5)
    }

    #[test]
    fn test_cache_key_different_language_is_distinct() {
        let rust_key = base_context_key().with_language(Some("rust".to_string()));
        let python_key = base_context_key().with_language(Some("python".to_string()));

        assert_ne!(rust_key, python_key);
        assert_ne!(rust_key.compute_hash(), python_key.compute_hash());
    }

    #[test]
    fn test_cache_key_different_framework_is_distinct() {
        let axum_key = base_context_key().with_framework(Some("axum".to_string()));
        let django_key = base_context_key().with_framework(Some("django".to_string()));

        assert_ne!(axum_key, django_key);
        assert_ne!(axum_key.compute_hash(), django_key.compute_hash());
    }

    #[test]
    fn test_cache_key_different_complexity_is_distinct() {
        let simple = base_context_key().with_complexity_level(ComplexityLevel::Simple);
        let complex = base_context_key().with_complexity_level(ComplexityLevel::Complex);

        assert_ne!(simple, complex);
        assert_ne!(simple.compute_hash(), complex.compute_hash());
    }

    #[test]
    fn test_cache_key_tag_order_independent() {
        let key_ab = base_context_key().with_tags(vec!["b".to_string(), "a".to_string()]);
        let key_ba = base_context_key().with_tags(vec!["a".to_string(), "b".to_string()]);

        assert_eq!(key_ab, key_ba);
        assert_eq!(key_ab.compute_hash(), key_ba.compute_hash());
        assert_eq!(key_ab.tags, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn test_cache_key_duplicate_tags_collapse() {
        let key_dup = base_context_key().with_tags(vec![
            "auth".to_string(),
            "rest".to_string(),
            "auth".to_string(),
            "  rest  ".to_string(),
            String::new(),
            "   ".to_string(),
        ]);
        let key_clean = base_context_key().with_tags(vec!["auth".to_string(), "rest".to_string()]);

        assert_eq!(key_dup, key_clean);
        assert_eq!(key_dup.tags, vec!["auth".to_string(), "rest".to_string()]);
    }

    #[test]
    fn test_cache_key_with_task_context_includes_all_fields() {
        let context = TaskContext {
            language: Some("rust".to_string()),
            framework: Some("axum".to_string()),
            complexity: ComplexityLevel::Complex,
            domain: "web-api".to_string(),
            tags: vec!["b".to_string(), "a".to_string(), "a".to_string()],
        };

        let key = CacheKey::new("oauth2".to_string())
            .with_task_context(&context)
            .with_limit(3);

        assert_eq!(key.domain.as_deref(), Some("web-api"));
        assert_eq!(key.language.as_deref(), Some("rust"));
        assert_eq!(key.framework.as_deref(), Some("axum"));
        assert_eq!(key.complexity.as_deref(), Some("Complex"));
        assert_eq!(key.tags, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(key.limit, 3);

        // Different language via TaskContext produces a different key
        let mut other = context.clone();
        other.language = Some("python".to_string());
        let other_key = CacheKey::new("oauth2".to_string())
            .with_task_context(&other)
            .with_limit(3);
        assert_ne!(key, other_key);
    }

    #[test]
    fn test_query_cache_no_collision_on_language_only() {
        let cache = QueryCache::new();
        let rust_key = base_context_key().with_language(Some("rust".to_string()));
        let python_key = base_context_key().with_language(Some("python".to_string()));

        let rust_episodes = vec![create_test_episode("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa")];
        let python_episodes = vec![create_test_episode("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb")];

        cache.put(rust_key.clone(), rust_episodes);
        cache.put(python_key.clone(), python_episodes);

        let rust_hit = cache.get(&rust_key).expect("rust key should hit");
        let python_hit = cache.get(&python_key).expect("python key should hit");

        assert_eq!(rust_hit.len(), 1);
        assert_eq!(python_hit.len(), 1);
        assert_ne!(
            rust_hit[0].episode_id, python_hit[0].episode_id,
            "language-distinct keys must not share cache entries"
        );
        assert_eq!(cache.size(), 2);
    }

    #[test]
    fn test_normalize_tags_public_helper() {
        use crate::retrieval::cache::types::normalize_tags;

        let tags = normalize_tags(vec![
            "  zeta ".to_string(),
            "alpha".to_string(),
            "alpha".to_string(),
            String::new(),
            "beta".to_string(),
            "Auth".to_string(),
            "auth".to_string(),
        ]);
        assert_eq!(
            tags,
            vec![
                "alpha".to_string(),
                "auth".to_string(),
                "beta".to_string(),
                "zeta".to_string()
            ]
        );
    }

    #[test]
    fn test_cache_key_tag_case_insensitive() {
        let upper = base_context_key().with_tags(vec!["Auth".to_string(), "REST".to_string()]);
        let lower = base_context_key().with_tags(vec!["auth".to_string(), "rest".to_string()]);
        assert_eq!(upper, lower);
        assert_eq!(upper.tags, vec!["auth".to_string(), "rest".to_string()]);
    }

    #[test]
    fn test_cache_key_empty_domain_equals_none() {
        let empty = CacheKey::new("q".to_string()).with_domain(Some(String::new()));
        let whitespace = CacheKey::new("q".to_string()).with_domain(Some("   ".to_string()));
        let none = CacheKey::new("q".to_string()).with_domain(None);
        assert_eq!(empty, none);
        assert_eq!(whitespace, none);
    }

    #[test]
    fn test_cache_key_domain_language_trimmed() {
        let a = CacheKey::new("q".to_string())
            .with_domain(Some("  web-api  ".to_string()))
            .with_language(Some("  Rust  ".to_string()))
            .with_framework(Some("  Axum ".to_string()));
        let b = CacheKey::new("q".to_string())
            .with_domain(Some("web-api".to_string()))
            .with_language(Some("Rust".to_string()))
            .with_framework(Some("Axum".to_string()));
        assert_eq!(a, b);
    }

    #[test]
    fn test_cache_key_empty_complexity_and_task_type() {
        let empty_complexity = CacheKey::new("q".into()).with_complexity(Some("   ".into()));
        let none_complexity = CacheKey::new("q".into()).with_complexity(None);
        assert_eq!(empty_complexity, none_complexity);

        let empty_task = CacheKey::new("q".into()).with_task_type(Some(String::new()));
        let none_task = CacheKey::new("q".into()).with_task_type(None);
        assert_eq!(empty_task, none_task);

        let timed = CacheKey::new("q".into()).with_time_range(Some(1), Some(2));
        assert_eq!(timed.time_start, Some(1));
        assert_eq!(timed.time_end, Some(2));

        assert_eq!(
            CacheKey::new("q".into())
                .with_complexity_level(ComplexityLevel::Simple)
                .complexity
                .as_deref(),
            Some("Simple")
        );
    }

    // -------------------------------------------------------------------------
    // ADR-074 / S1.2 remainder: mode, provider, ranking version, generation
    // -------------------------------------------------------------------------

    #[test]
    fn test_cache_key_different_retrieval_mode_is_distinct() {
        let keyword = base_context_key().with_retrieval_mode("keyword");
        let hybrid = base_context_key().with_retrieval_mode("hybrid");
        assert_ne!(keyword, hybrid);
        assert_ne!(keyword.compute_hash(), hybrid.compute_hash());
    }

    #[test]
    fn test_cache_key_retrieval_mode_normalized() {
        let a = base_context_key().with_retrieval_mode("  Hybrid ");
        let b = base_context_key().with_retrieval_mode("hybrid");
        assert_eq!(a, b);
        assert_eq!(a.retrieval_mode, "hybrid");
    }

    #[test]
    fn test_cache_key_different_provider_is_distinct() {
        let local = base_context_key().with_provider_identity("local:mini:384");
        let openai =
            base_context_key().with_provider_identity("openai:text-embedding-3-small:1536");
        assert_ne!(local, openai);
    }

    #[test]
    fn test_cache_key_different_ranking_version_is_distinct() {
        let v1 = base_context_key().with_ranking_config_version(1);
        let v2 = base_context_key().with_ranking_config_version(2);
        assert_ne!(v1, v2);
    }

    #[test]
    fn test_cache_key_different_index_generation_is_distinct() {
        let g0 = base_context_key().with_index_generation(0);
        let g1 = base_context_key().with_index_generation(1);
        assert_ne!(g0, g1);
        assert_ne!(g0.compute_hash(), g1.compute_hash());
    }

    #[test]
    fn test_query_cache_generation_bumps_on_invalidate_all() {
        let cache = QueryCache::new();
        assert_eq!(cache.index_generation(), 0);
        let key = base_context_key().with_index_generation(cache.index_generation());
        cache.put(
            key.clone(),
            vec![create_test_episode("cccccccc-cccc-cccc-cccc-cccccccccccc")],
        );
        assert!(cache.get(&key).is_some());

        cache.invalidate_all();
        assert_eq!(cache.index_generation(), 1);

        // Old generation key must not hit even if hash collided in practice
        // (entry was cleared); new generation key is a distinct identity.
        let new_key = base_context_key().with_index_generation(cache.index_generation());
        assert_ne!(key, new_key);
        assert!(cache.get(&key).is_none());
        assert!(cache.get(&new_key).is_none());
    }

    #[test]
    fn test_retrieval_provenance_has_no_raw_query() {
        use crate::retrieval::cache::types::RetrievalProvenance;

        let key = CacheKey::new("secret user query about passwords".into())
            .with_retrieval_mode("hybrid")
            .with_provider_identity("local:mini:384")
            .with_index_generation(3)
            .with_limit(5);
        let prov = RetrievalProvenance::from_key(&key, true, Some(12), 5);

        assert!(prov.cache_hit);
        assert!(!prov.executed);
        assert_eq!(prov.tier, "cache");
        assert!(!prov.fallback);
        assert_eq!(prov.index_generation, 3);
        assert_eq!(prov.retrieval_mode, "hybrid");
        assert_eq!(prov.provider_identity, "local:mini:384");
        assert_eq!(prov.result_count, 5);
        assert_eq!(prov.candidate_count, Some(12));
        let debug = format!("{prov:?}");
        assert!(
            !debug.contains("secret user query"),
            "provenance must not embed raw query text: {debug}"
        );
        assert_ne!(prov.fingerprint.len(), 0);
    }

    #[test]
    fn test_provider_cache_identity_helper() {
        use crate::retrieval::cache::types::provider_cache_identity;
        assert_eq!(
            provider_cache_identity("Local", " mini ", 384),
            "local:mini:384"
        );
    }
}
