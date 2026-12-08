//! Recommendation Attribution Types
//!
//! Types for tracking recommendation sessions and feedback, enabling
//! the system to learn which recommendations actually help agents.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::types::TaskOutcome;

/// Records a recommendation session when patterns/playbooks are suggested to an agent.
///
/// This struct captures what was recommended at a point in time, enabling
/// later correlation with what the agent actually used and whether it helped.
///
/// # Example
///
/// ```
/// use do_memory_core::memory::attribution::RecommendationSession;
/// use uuid::Uuid;
///
/// let session = RecommendationSession {
///     session_id: Uuid::new_v4(),
///     episode_id: Uuid::new_v4(),
///     timestamp: chrono::Utc::now(),
///     recommended_pattern_ids: vec!["pattern-1".to_string(), "pattern-2".to_string()],
///     recommended_playbook_ids: vec![Uuid::new_v4()],
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecommendationSession {
    /// Unique identifier for this recommendation session
    pub session_id: Uuid,
    /// The episode for which recommendations were made
    pub episode_id: Uuid,
    /// When the recommendations were made
    pub timestamp: DateTime<Utc>,
    /// Pattern IDs that were recommended (string format for flexibility)
    pub recommended_pattern_ids: Vec<String>,
    /// Playbook IDs that were recommended
    pub recommended_playbook_ids: Vec<Uuid>,
}

/// Records agent feedback about which recommendations were used and outcomes.
///
/// This closes the feedback loop, enabling the system to learn which
/// recommendations are actually helpful. Agents should record feedback
/// after completing or abandoning a task.
///
/// # Example
///
/// ```
/// use do_memory_core::memory::attribution::RecommendationFeedback;
/// use do_memory_core::TaskOutcome;
/// use uuid::Uuid;
///
/// let feedback = RecommendationFeedback {
///     session_id: Uuid::new_v4(),
///     applied_pattern_ids: vec!["pattern-1".to_string()],
///     consulted_episode_ids: vec![Uuid::new_v4()],
///     outcome: TaskOutcome::Success {
///         verdict: "Task completed successfully".to_string(),
///         artifacts: vec!["output.txt".to_string()],
///     },
///     agent_rating: Some(0.9),
///     revision: 0,
/// };
/// ```
///
/// # Replacement ordering (issue #1336)
///
/// [`revision`](Self::revision) orders replacements of one session's feedback
/// across restarts. `0` ([`Self::UNORDERED_REVISION`]) means "no ordering
/// metadata" — a record written before the field existed. The memory layer
/// stamps a strictly newer per-session revision on every accepted replacement
/// before it persists the record to any backend, so byte-identical records
/// carry byte-identical revisions in every store.
///
/// The field is a plain scalar, so it stays postcard-decodable (no tagged
/// enum reaches the redb wire format — postcard cannot read internally-tagged
/// enums back, ADR-081 §7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecommendationFeedback {
    /// The session this feedback relates to
    pub session_id: Uuid,
    /// Pattern IDs that were actually applied by the agent
    pub applied_pattern_ids: Vec<String>,
    /// Episode IDs that were consulted (from retrieval results)
    pub consulted_episode_ids: Vec<Uuid>,
    /// The final outcome of the task
    pub outcome: TaskOutcome,
    /// Optional agent rating of recommendation quality (0.0-1.0)
    pub agent_rating: Option<f32>,
    /// Per-session replacement revision; higher supersedes lower, `0` = legacy.
    ///
    /// Written by the memory layer (callers submit `0`); readers use it to pick
    /// one accepted contribution per session. Defaulted on deserialization so
    /// legacy JSON payloads (Turso) stay readable.
    #[serde(default)]
    pub revision: u64,
}

impl RecommendationFeedback {
    /// Revision of a record serialized before ordering metadata existed.
    pub const UNORDERED_REVISION: u64 = 0;

    /// Whether this record supersedes `other` for the same session.
    ///
    /// The rule is deliberately simple and total: strictly newer revision wins,
    /// and an equal revision means the two records are the same accepted
    /// contribution (either the same write, or an unrepairable legacy conflict
    /// that the memory layer's source-authority tie-break settles the same way
    /// for every reader: tracker, then Turso, then redb).
    #[must_use]
    pub fn supersedes(&self, other: &Self) -> bool {
        self.revision > other.revision
    }

    /// Compare everything except the ordering metadata.
    ///
    /// Used to recognize a replay of the already-accepted contribution (a
    /// repair after a partial write), which must keep its revision instead of
    /// minting a new one.
    #[must_use]
    pub fn same_contribution(&self, other: &Self) -> bool {
        self.session_id == other.session_id
            && self.applied_pattern_ids == other.applied_pattern_ids
            && self.consulted_episode_ids == other.consulted_episode_ids
            && self.outcome == other.outcome
            && self.agent_rating == other.agent_rating
    }
}

/// Pre-issue-#1336 wire shape of [`RecommendationFeedback`] (no `revision`).
///
/// redb postcard-encodes feedback rows, and postcard is not self-describing:
/// a row written before the `revision` field simply ends after `agent_rating`.
/// Decoding such a row needs this exact five-field mirror, which the redb
/// codec retries with before reporting a corrupt row. The field order is the
/// historical order and must not change.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegacyRecommendationFeedback {
    /// The session this feedback relates to
    pub session_id: Uuid,
    /// Pattern IDs that were actually applied by the agent
    pub applied_pattern_ids: Vec<String>,
    /// Episode IDs that were consulted
    pub consulted_episode_ids: Vec<Uuid>,
    /// The final outcome of the task
    pub outcome: TaskOutcome,
    /// Optional agent rating
    pub agent_rating: Option<f32>,
}

impl From<LegacyRecommendationFeedback> for RecommendationFeedback {
    fn from(legacy: LegacyRecommendationFeedback) -> Self {
        Self {
            session_id: legacy.session_id,
            applied_pattern_ids: legacy.applied_pattern_ids,
            consulted_episode_ids: legacy.consulted_episode_ids,
            outcome: legacy.outcome,
            agent_rating: legacy.agent_rating,
            revision: Self::UNORDERED_REVISION,
        }
    }
}

impl From<RecommendationFeedback> for LegacyRecommendationFeedback {
    fn from(feedback: RecommendationFeedback) -> Self {
        Self {
            session_id: feedback.session_id,
            applied_pattern_ids: feedback.applied_pattern_ids,
            consulted_episode_ids: feedback.consulted_episode_ids,
            outcome: feedback.outcome,
            agent_rating: feedback.agent_rating,
        }
    }
}

/// Statistics about recommendation effectiveness.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecommendationStats {
    /// Total recommendation sessions recorded
    pub total_sessions: usize,
    /// Total feedback records received
    pub total_feedback: usize,
    /// Patterns recommended and applied
    pub patterns_applied: usize,
    /// Patterns recommended but not applied
    pub patterns_ignored: usize,
    /// Sessions with successful outcomes where patterns were applied
    pub successful_applications: usize,
    /// Overall adoption rate (applied / recommended)
    pub adoption_rate: f32,
    /// Success rate after adoption (successful / applied)
    pub success_after_adoption_rate: f32,
    /// Average agent rating for recommendations
    pub avg_agent_rating: Option<f32>,
}

impl Default for RecommendationStats {
    fn default() -> Self {
        Self {
            total_sessions: 0,
            total_feedback: 0,
            patterns_applied: 0,
            patterns_ignored: 0,
            successful_applications: 0,
            adoption_rate: 0.0,
            success_after_adoption_rate: 0.0,
            avg_agent_rating: None,
        }
    }
}

/// Combined session with its feedback (if any).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionWithFeedback {
    /// The recommendation session
    pub session: RecommendationSession,
    /// Associated feedback, if provided
    pub feedback: Option<RecommendationFeedback>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_recommendation_session_creation() {
        let session = RecommendationSession {
            session_id: Uuid::new_v4(),
            episode_id: Uuid::new_v4(),
            timestamp: Utc::now(),
            recommended_pattern_ids: vec!["p1".to_string()],
            recommended_playbook_ids: vec![Uuid::new_v4()],
        };

        assert_ne!(session.recommended_pattern_ids.len(), 0);
    }

    #[test]
    fn test_recommendation_feedback_creation() {
        let feedback = RecommendationFeedback {
            revision: 0,
            session_id: Uuid::new_v4(),
            applied_pattern_ids: vec!["p1".to_string()],
            consulted_episode_ids: vec![Uuid::new_v4()],
            outcome: TaskOutcome::Success {
                verdict: "Done".to_string(),
                artifacts: vec![],
            },
            agent_rating: Some(0.85),
        };

        assert_eq!(feedback.agent_rating, Some(0.85));
    }

    #[test]
    fn test_recommendation_stats_default() {
        let stats = RecommendationStats::default();
        assert_eq!(stats.total_sessions, 0);
        assert_eq!(stats.adoption_rate, 0.0);
    }
}
