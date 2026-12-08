//! Accepted-revision bookkeeping for replacement feedback (issue #1336).
//!
//! The memory layer is the only writer of [`RecommendationFeedback::revision`]:
//! it stamps the accepted revision **once**, before the record reaches the
//! in-process tracker or any backend, so every store either holds that exact
//! record or an older one. That single revision is what lets the two readers —
//! the direct feedback lookup and the cold ranking rebuild — agree after a
//! partially persisted replacement, in both failure directions.
//!
//! Three entry points live here:
//!
//! - [`SelfLearningMemory::assign_feedback_revision`] — the write-side rule:
//!   a replay of the accepted contribution keeps its revision (idempotent
//!   repair), anything else gets `max(observed) + 1`.
//! - [`SelfLearningMemory::collect_feedback_candidates`] /
//!   [`SelfLearningMemory::resolve_accepted_feedback`] — the read-side rule:
//!   resolve the tracker and both backends through the shared conflict rule.
//! - [`SelfLearningMemory::repair_recommendation_feedback`] — re-persist the
//!   accepted contribution to every capable backend, repairing a partial write
//!   without minting a new revision or reverting to the replaced value.

use tracing::warn;
use uuid::Uuid;

use super::SelfLearningMemory;
use crate::Result;
use crate::memory::attribution::{
    FeedbackCandidate, FeedbackSource, PersistenceReceipt, RecommendationFeedback, resolve_accepted,
};

impl SelfLearningMemory {
    /// Stamp the accepted revision on incoming feedback (write-side rule).
    ///
    /// The revision is `max(revision observed for this session) + 1`, where the
    /// observation covers the in-process tracker and every configured backend,
    /// so it outranks a stale row left behind by a partial write in either
    /// direction. Submitting the already-accepted contribution again (a repair
    /// or an idempotent replay) keeps the accepted revision instead of minting a
    /// new one, which is what makes repair safe to repeat: no revert, no extra
    /// contribution.
    ///
    /// A caller-supplied [`RecommendationFeedback::revision`] is ignored; the
    /// field is ordering metadata owned by the memory layer.
    pub(crate) async fn assign_feedback_revision(
        &self,
        feedback: RecommendationFeedback,
    ) -> RecommendationFeedback {
        let candidates = self.collect_feedback_candidates(feedback.session_id).await;
        let max_seen = candidates
            .iter()
            .map(|candidate| candidate.feedback.revision)
            .max()
            .unwrap_or(RecommendationFeedback::UNORDERED_REVISION);
        let accepted = resolve_accepted(candidates);

        let revision = match accepted {
            // Replay of the accepted contribution: keep its ordering, so a
            // repair rewrites the same record instead of bumping past it.
            Some(current) if current.same_contribution(&feedback) => current.revision,
            // New content must outrank every row already on disk, including a
            // stale row from the store that failed last time.
            _ => max_seen.saturating_add(1).max(1),
        };

        RecommendationFeedback {
            revision,
            ..feedback
        }
    }

    /// Read every source's feedback row for `session_id`, tagged by authority.
    ///
    /// Backend read failures are logged and contribute nothing, matching the
    /// existing best-effort loading contract: a failed read must never make the
    /// lookup claim there is no feedback.
    pub(crate) async fn collect_feedback_candidates(
        &self,
        session_id: Uuid,
    ) -> Vec<FeedbackCandidate> {
        let mut candidates = Vec::new();

        if let Some(feedback) = self
            .recommendation_tracker
            .get_feedback(session_id)
            .await
            .map(|feedback| FeedbackCandidate::new(FeedbackSource::Tracker, feedback))
        {
            candidates.push(feedback);
        }

        if let Some(storage) = &self.turso_storage {
            match storage.get_recommendation_feedback(session_id).await {
                Ok(Some(feedback)) => {
                    candidates.push(FeedbackCandidate::new(FeedbackSource::Durable, feedback));
                }
                Ok(None) => {}
                Err(err) => warn!(
                    session_id = %session_id,
                    error = %err,
                    "Failed to read recommendation feedback from durable storage"
                ),
            }
        }

        if let Some(cache) = &self.cache_storage {
            match cache.get_recommendation_feedback(session_id).await {
                Ok(Some(feedback)) => {
                    candidates.push(FeedbackCandidate::new(FeedbackSource::Cache, feedback));
                }
                Ok(None) => {}
                Err(err) => warn!(
                    session_id = %session_id,
                    error = %err,
                    "Failed to read recommendation feedback from cache storage"
                ),
            }
        }

        candidates
    }

    /// The one accepted feedback contribution for `session_id`, if any.
    pub(crate) async fn resolve_accepted_feedback(
        &self,
        session_id: Uuid,
    ) -> Option<RecommendationFeedback> {
        resolve_accepted(self.collect_feedback_candidates(session_id).await)
    }

    /// Re-persist the accepted contribution to every capable backend.
    ///
    /// This is the repair surface for a [`PersistenceReceipt::PartiallyPersisted`]
    /// replacement: the accepted record (highest revision, shared rule) is
    /// written again unchanged to the backends that missed it. Repeating it is
    /// safe — the revision is not bumped, the tracker keeps one contribution,
    /// and the stale row cannot come back. The returned receipt has exactly the
    /// usual persistence semantics (`Persisted` once every capable backend
    /// holds the record).
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::InvalidInput`] when no source holds feedback for
    /// the session, so a caller cannot mistake "nothing to repair" for success.
    pub async fn repair_recommendation_feedback(
        &self,
        session_id: Uuid,
    ) -> Result<PersistenceReceipt> {
        let Some(accepted) = self.resolve_accepted_feedback(session_id).await else {
            return Err(crate::Error::InvalidInput(format!(
                "no recommendation feedback to repair for session {session_id}"
            )));
        };

        // Resolve the episode through memory → storage, exactly like the
        // recording path, so a repair issued by a cold process still returns a
        // receipt that names the session's episode.
        let episode_id = match self.recommendation_tracker.get_session(session_id).await {
            Some(session) => session.episode_id,
            None => self
                .fetch_session_by_id_from_storage(session_id)
                .await
                .map_or_else(Uuid::nil, |session| session.episode_id),
        };

        self.recommendation_tracker
            .hydrate_feedback(accepted.clone())
            .await;

        Ok(self.persist_feedback_checked(&accepted, episode_id).await)
    }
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

    #[tokio::test]
    async fn first_feedback_gets_the_first_revision() {
        // Arrange: no backend and an empty tracker.
        let memory = SelfLearningMemory::new();
        let incoming = feedback(Uuid::new_v4(), "pattern-a", 0);

        // Act
        let accepted = memory.assign_feedback_revision(incoming).await;

        // Assert
        assert_eq!(accepted.revision, 1);
        assert_eq!(accepted.applied_pattern_ids, vec!["pattern-a".to_string()]);
    }

    #[tokio::test]
    async fn replay_of_the_accepted_contribution_keeps_its_revision() {
        // Arrange: the tracker already holds the accepted replacement.
        let memory = SelfLearningMemory::new();
        let session_id = Uuid::new_v4();
        memory
            .recommendation_tracker
            .hydrate_feedback(feedback(session_id, "pattern-b", 7))
            .await;

        // Act
        let accepted = memory
            .assign_feedback_revision(feedback(session_id, "pattern-b", 0))
            .await;

        // Assert
        assert_eq!(accepted.revision, 7);
    }

    #[tokio::test]
    async fn new_content_outranks_the_stale_row() {
        // Arrange: the tracker holds the old contribution at revision 2.
        let memory = SelfLearningMemory::new();
        let session_id = Uuid::new_v4();
        memory
            .recommendation_tracker
            .hydrate_feedback(feedback(session_id, "pattern-a", 2))
            .await;

        // Act
        let accepted = memory
            .assign_feedback_revision(feedback(session_id, "pattern-b", 0))
            .await;

        // Assert
        assert_eq!(accepted.revision, 3);
    }

    #[tokio::test]
    async fn repair_without_feedback_is_not_success() {
        // Arrange
        let memory = SelfLearningMemory::new();

        // Act
        let result = memory.repair_recommendation_feedback(Uuid::new_v4()).await;

        // Assert
        assert!(result.is_err(), "repairing absent feedback must fail");
    }
}
