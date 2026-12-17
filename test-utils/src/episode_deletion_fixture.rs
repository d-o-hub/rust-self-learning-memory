//! Fixture for the episode-deletion cascade tests (issue #1382).
//!
//! One episode graph, seeded through the [`StorageBackend`] trait so the redb and
//! Turso deletion tests start from identical rows: `A → B`, `B → A`, `B → C`, a
//! shared pattern linked to A and B, and a summary for A. Deleting A must reclaim
//! its edges, its pattern link, its summary and its vectors while B → C and the
//! pattern survive.
//!
//! Embedding rows are **not** seeded here: the two layouts a store can hold
//! (`episode_<id>` in the cache, `item_type = 'episode'` in the database) are
//! backend-specific, so each test seeds the layouts its backend writes.

use do_memory_core::episode::{
    EpisodePatternRelationship, EpisodeRelationship, RelationshipMetadata, RelationshipType,
};
use do_memory_core::semantic::EpisodeSummary;
use do_memory_core::{
    Episode, Pattern, PatternEffectiveness, Result, StorageBackend, TaskContext, TaskType,
};
use uuid::Uuid;

/// Domain every fixture episode shares, so one index query is unambiguous.
pub const DOMAIN: &str = "deletion-cascade";

/// Identity-scoped embedding key the core's adapter writes for an episode.
///
/// Deliberately not `episode_<id>`: that is the legacy
/// `EmbeddingStorageBackend` key, and a deletion has to reclaim both.
#[must_use]
pub fn scoped_episode_embedding_key(episode_id: Uuid) -> String {
    format!("emb_v1:local:test#r1:episode:{episode_id}")
}

/// One episode in the fixture domain.
#[must_use]
pub fn episode(description: &str) -> Episode {
    Episode::new(
        description.to_string(),
        TaskContext {
            domain: DOMAIN.to_string(),
            ..TaskContext::default()
        },
        TaskType::Testing,
    )
}

/// A pattern both episodes reference, so its survival is observable.
#[must_use]
pub fn pattern() -> Pattern {
    Pattern::ToolSequence {
        id: Uuid::new_v4(),
        tools: vec!["cargo".to_string(), "nextest".to_string()],
        context: TaskContext::default(),
        success_rate: 1.0,
        avg_latency: chrono::Duration::milliseconds(10),
        occurrence_count: 1,
        effectiveness: PatternEffectiveness::new(),
    }
}

/// Ids the fixture seeded.
#[derive(Debug, Clone, Copy)]
pub struct DeletionFixture {
    /// Episode to delete.
    pub a: Uuid,
    /// Endpoint that must keep only its edge to [`Self::c`].
    pub b: Uuid,
    /// Endpoint whose edge must survive untouched.
    pub c: Uuid,
    /// Pattern shared by A and B.
    pub pattern_id: Uuid,
}

/// Seed the episode graph, the shared pattern link and A's summary.
///
/// # Errors
///
/// Returns the backend's own error when any row cannot be stored.
pub async fn seed_deletion_fixture(storage: &dyn StorageBackend) -> Result<DeletionFixture> {
    let (a, b, c) = (episode("A"), episode("B"), episode("C"));
    for episode in [&a, &b, &c] {
        storage.store_episode(episode).await?;
    }

    let shared = pattern();
    let pattern_id = shared.id();
    storage.store_pattern(&shared).await?;

    for relationship in [
        EpisodeRelationship::with_reason(
            a.episode_id,
            b.episode_id,
            RelationshipType::DependsOn,
            "A depends on B".to_string(),
        ),
        EpisodeRelationship::with_reason(
            b.episode_id,
            a.episode_id,
            RelationshipType::References,
            "B references A".to_string(),
        ),
        EpisodeRelationship::with_reason(
            b.episode_id,
            c.episode_id,
            RelationshipType::DependsOn,
            "B depends on C".to_string(),
        ),
    ] {
        storage.store_relationship(&relationship).await?;
    }

    for owner in [a.episode_id, b.episode_id] {
        storage
            .store_episode_pattern_relationship(&EpisodePatternRelationship::new(
                owner,
                pattern_id,
                RelationshipType::References,
                RelationshipMetadata::default(),
            ))
            .await?;
    }

    let mut summary = EpisodeSummary::new(a.episode_id);
    summary.summary_text = "A summary that must not outlive its episode".to_string();
    storage.store_episode_summary(&summary).await?;

    Ok(DeletionFixture {
        a: a.episode_id,
        b: b.episode_id,
        c: c.episode_id,
        pattern_id,
    })
}

/// Exercise the trait method directly, before a parent delete can cascade.
pub async fn check_pattern_link_removal(storage: &dyn StorageBackend) -> Result<()> {
    let seeded = seed_deletion_fixture(storage).await?;
    let links = storage.get_episode_pattern_relationships(seeded.a).await?;
    assert_eq!(links.len(), 1);
    for link in links {
        storage.remove_episode_pattern_relationship(link.id).await?;
        storage.remove_episode_pattern_relationship(link.id).await?;
    }

    let remaining = storage.get_episode_pattern_relationships(seeded.a).await?;
    let survivors = storage.get_episode_pattern_relationships(seeded.b).await?;
    assert_eq!(remaining.len(), 0, "the removed link must not come back");
    assert_eq!(survivors.len(), 1);
    assert!(storage.get_episode(seeded.a).await?.is_some());
    assert!(storage.get_pattern(seeded.pattern_id).await?.is_some());
    Ok(())
}
