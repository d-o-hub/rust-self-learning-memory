//! Shared conflict resolution for replacement feedback (issue #1336).
//!
//! A feedback replacement is written to every capable backend, but those writes
//! are independent: one can succeed while the other fails, leaving a
//! [`PersistenceReceipt::PartiallyPersisted`] state with two durable rows that
//! disagree. Before this module existed, the two readers disagreed about which
//! row wins — the direct lookup took the first backend that answered (Turso),
//! while the cold ranking rebuild merged into a map keyed by session ID, so the
//! later backend (redb) replaced the newer row. Direct read then showed the new
//! contribution while ranking still credited the old one.
//!
//! This module is the one rule both paths use:
//!
//! 1. The record with the **highest [`RecommendationFeedback::revision`] wins**.
//!    The memory layer stamps that revision once, before writing to any backend,
//!    so a successful replacement outranks the stale row in the other store no
//!    matter which store failed.
//! 2. **Equal revisions are the same accepted contribution** in the normal case.
//!    When they are not — legacy rows written before ordering metadata existed,
//!    where both stores hold revision `0` — the candidate from the higher
//!    authority source wins: in-process tracker, then durable Turso, then the
//!    redb cache. That is exactly the precedence the direct lookup already had,
//!    so legacy data stays readable and both readers keep agreeing.
//!
//! [`PersistenceReceipt::PartiallyPersisted`]: super::PersistenceReceipt::PartiallyPersisted

use std::collections::HashMap;

use uuid::Uuid;

use super::types::RecommendationFeedback;

/// Where a feedback candidate was read from, in increasing authority.
///
/// The order is the tie-break for equal revisions: the in-process tracker is
/// the process's latest accepted write, Turso is the durable source of truth,
/// and redb is its cache. Derived `Ord` therefore matches authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum FeedbackSource {
    /// The redb cache backend.
    Cache,
    /// The durable Turso backend.
    Durable,
    /// The in-process [`RecommendationTracker`] cache.
    ///
    /// [`RecommendationTracker`]: super::RecommendationTracker
    Tracker,
}

/// One feedback record read for a session, tagged with where it came from.
#[derive(Debug, Clone)]
pub(crate) struct FeedbackCandidate {
    /// Source authority of this record.
    pub source: FeedbackSource,
    /// The record as stored by that source.
    pub feedback: RecommendationFeedback,
}

impl FeedbackCandidate {
    /// Tag `feedback` with its source.
    pub(crate) fn new(source: FeedbackSource, feedback: RecommendationFeedback) -> Self {
        Self { source, feedback }
    }
}

/// Incremental resolver: keeps one accepted record per session.
///
/// Used by the cold ranking rebuild, which streams candidates from every
/// backend instead of collecting them into a `HashMap` whose last write wins.
#[derive(Debug, Default)]
pub(crate) struct FeedbackResolver {
    winners: HashMap<Uuid, FeedbackCandidate>,
}

impl FeedbackResolver {
    /// Create an empty resolver.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Offer one candidate; it replaces the current winner only if it supersedes
    /// it.
    ///
    /// Superseding means a strictly higher revision, or an equal revision from a
    /// source with higher authority (see the module docs). Equal revision from
    /// the same authority keeps the record already seen, so the rule is stable
    /// and the resolver's output never depends on iteration order within one
    /// source.
    pub(crate) fn offer(&mut self, candidate: FeedbackCandidate) {
        match self.winners.get(&candidate.feedback.session_id) {
            Some(current) if !supersedes(&candidate, current) => {}
            _ => {
                self.winners
                    .insert(candidate.feedback.session_id, candidate);
            }
        }
    }

    /// Offer every record from one source.
    pub(crate) fn offer_all(
        &mut self,
        source: FeedbackSource,
        records: impl IntoIterator<Item = RecommendationFeedback>,
    ) {
        for feedback in records {
            self.offer(FeedbackCandidate::new(source, feedback));
        }
    }

    /// Consume the resolver, yielding exactly one record per session.
    pub(crate) fn into_records(self) -> Vec<RecommendationFeedback> {
        self.winners
            .into_values()
            .map(|candidate| candidate.feedback)
            .collect()
    }
}

/// Resolve independent candidates for one session to a single accepted record.
///
/// Convenience wrapper over [`FeedbackResolver`] for the single-session readers
/// (direct lookup, revision assignment, repair).
pub(crate) fn resolve_accepted(
    candidates: impl IntoIterator<Item = FeedbackCandidate>,
) -> Option<RecommendationFeedback> {
    let mut resolver = FeedbackResolver::new();
    for candidate in candidates {
        resolver.offer(candidate);
    }
    resolver.into_records().into_iter().next()
}

/// Whether `candidate` supersedes the `current` winner.
fn supersedes(candidate: &FeedbackCandidate, current: &FeedbackCandidate) -> bool {
    if candidate.feedback.revision != current.feedback.revision {
        return candidate.feedback.revision > current.feedback.revision;
    }
    candidate.source > current.source
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TaskOutcome;

    fn feedback(session_id: Uuid, pattern: &str, revision: u64) -> RecommendationFeedback {
        RecommendationFeedback {
            session_id,
            applied_pattern_ids: vec![pattern.to_string()],
            consulted_episode_ids: vec![],
            outcome: TaskOutcome::Success {
                verdict: "done".to_string(),
                artifacts: vec![],
            },
            agent_rating: None,
            revision,
        }
    }

    #[test]
    fn higher_revision_wins_regardless_of_source_order() {
        // Arrange: the cache holds the newer revision, the durable store is stale.
        let session = Uuid::new_v4();
        let stale_durable =
            FeedbackCandidate::new(FeedbackSource::Durable, feedback(session, "pattern-a", 1));
        let fresh_cache =
            FeedbackCandidate::new(FeedbackSource::Cache, feedback(session, "pattern-b", 2));

        // Act
        let durable_first = resolve_accepted([stale_durable.clone(), fresh_cache.clone()]);
        let cache_first = resolve_accepted([fresh_cache, stale_durable]);

        // Assert: one accepted contribution, and source order does not matter.
        assert_eq!(
            durable_first
                .as_ref()
                .map(|f| f.applied_pattern_ids.clone()),
            Some(vec!["pattern-b".to_string()])
        );
        assert_eq!(
            durable_first.map(|f| f.revision),
            cache_first.map(|f| f.revision)
        );
    }

    #[test]
    fn equal_revisions_prefer_the_higher_authority_source() {
        // Arrange: legacy rows (revision 0) that disagree.
        let session = Uuid::new_v4();
        let durable =
            FeedbackCandidate::new(FeedbackSource::Durable, feedback(session, "pattern-a", 0));
        let cache =
            FeedbackCandidate::new(FeedbackSource::Cache, feedback(session, "pattern-b", 0));

        // Act
        let winner = resolve_accepted([cache, durable]).expect("a candidate must win");

        // Assert: the durable source wins the tie, matching the direct lookup.
        assert_eq!(winner.applied_pattern_ids, vec!["pattern-a".to_string()]);
        assert_eq!(winner.revision, RecommendationFeedback::UNORDERED_REVISION);
    }

    #[test]
    fn tracker_ties_with_storage_keep_one_record_per_session() {
        // Arrange: the tracker re-offers the same accepted record as storage.
        let session = Uuid::new_v4();
        let mut resolver = FeedbackResolver::new();
        resolver.offer(FeedbackCandidate::new(
            FeedbackSource::Durable,
            feedback(session, "pattern-a", 3),
        ));

        // Act
        resolver.offer(FeedbackCandidate::new(
            FeedbackSource::Tracker,
            feedback(session, "pattern-a", 3),
        ));
        resolver.offer(FeedbackCandidate::new(
            FeedbackSource::Cache,
            feedback(session, "pattern-a", 3),
        ));

        // Assert: exactly one contribution per session.
        assert_eq!(resolver.into_records().len(), 1);
    }

    #[test]
    fn distinct_sessions_are_never_collapsed() {
        // Arrange
        let mut resolver = FeedbackResolver::new();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();

        // Act
        resolver.offer_all(
            FeedbackSource::Durable,
            [
                feedback(first, "pattern-a", 1),
                feedback(second, "pattern-b", 1),
            ],
        );

        // Assert
        assert_eq!(resolver.into_records().len(), 2);
    }
}
