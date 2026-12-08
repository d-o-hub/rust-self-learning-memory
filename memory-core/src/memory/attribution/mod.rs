//! Recommendation Attribution & Online Effectiveness
//!
//! This module provides types and tracking for recommendation sessions and feedback,
//! enabling the system to learn which recommendations actually help agents succeed.
//!
//! # Overview
//!
//! When the system recommends patterns or playbooks to an agent, it creates a
//! `RecommendationSession` to record what was recommended. After the agent completes
//! or abandons the task, it provides `RecommendationFeedback` indicating which
//! recommendations were used and the outcome.
//!
//! This closes the feedback loop and enables:
//! - Pattern adoption rate tracking (recommended vs. applied)
//! - Success-after-adoption rate tracking
//! - Recommendation precision metrics
//! - Attribution statistics capture (recording which recommendations were used
//!   and their outcomes)
//! - Feedback-to-ranking adaptation (ADR-082; lifecycle Proposed): attribution
//!   feedback now derives a per-pattern learned weight (Wilson lower bound on
//!   success-after-application) and the recommendation path re-ranks its
//!   candidate pool by base relevance plus that weight. The weight is a
//!   deterministic reduction of the in-process tracker plus capability-gated
//!   durable history (the tracker is authoritative for latest-feedback-wins;
//!   after a cold restart the index is a pure function of durable history), so
//!   it is idempotent, replacement-safe, and rollback-safe by rebuild.
//!
//! # Example
//!
//! ```no_run
//! use do_memory_core::memory::attribution::{
//!     RecommendationTracker, RecommendationSession, RecommendationFeedback,
//! };
//! use do_memory_core::TaskOutcome;
//! use uuid::Uuid;
//! use chrono::Utc;
//!
//! # #[tokio::main]
//! # async fn main() {
//! let tracker = RecommendationTracker::new();
//!
//! // 1. Record a recommendation session when suggesting patterns
//! let session = RecommendationSession {
//!     session_id: Uuid::new_v4(),
//!     episode_id: Uuid::new_v4(),
//!     timestamp: Utc::now(),
//!     recommended_pattern_ids: vec!["pattern-123".to_string()],
//!     recommended_playbook_ids: vec![],
//! };
//! let session_id = session.session_id;
//! tracker.record_session(session).await;
//!
//! // 2. Later, record feedback when the agent completes the task
//! let feedback = RecommendationFeedback {
//!     revision: 0,
//!     session_id,
//!     applied_pattern_ids: vec!["pattern-123".to_string()],
//!     consulted_episode_ids: vec![],
//!     outcome: TaskOutcome::Success {
//!         verdict: "Task completed".to_string(),
//!         artifacts: vec![],
//!     },
//!     agent_rating: Some(0.9),
//! };
//! tracker.record_feedback(feedback).await.unwrap();
//!
//! // 3. Get statistics on recommendation effectiveness
//! let stats = tracker.get_stats().await;
//! println!("Adoption rate: {:.1}%", stats.adoption_rate * 100.0);
//! # }
//! ```

mod ranking;
mod receipt;
mod revision;
mod tracker;
mod types;

pub use ranking::{
    LEARNED_BOOST_SCALE, PatternRankingState, RANKING_WILSON_Z, RECOMMEND_OVERFETCH_FACTOR,
    RankingIndex,
};
pub use receipt::{AttributedPatternResult, AttributedPlaybookResult, PersistenceReceipt};
pub(crate) use revision::{FeedbackCandidate, FeedbackResolver, FeedbackSource, resolve_accepted};
pub use tracker::RecommendationTracker;
pub use types::{
    LegacyRecommendationFeedback, RecommendationFeedback, RecommendationSession,
    RecommendationStats, SessionWithFeedback,
};
