//! Episode row serialization and upsert shared by the write paths.
//!
//! Split out of `episodes/crud.rs` to stay inside the per-file size ceiling and
//! so the single-row and batch writes cannot disagree about which columns they
//! persist (issues #1418, #1420).

use do_memory_core::{Episode, Error, Result};

/// Column list and conflict clause for the single-row episode upsert.
///
/// `applied_patterns` and `salient_features` are part of the same statement, so
/// an episode and its learning evidence commit together (issue #1420).
pub(super) const EPISODE_UPSERT_SQL: &str = r#"
            INSERT INTO episodes (
                episode_id, task_type, task_description, context,
                start_time, end_time, steps, outcome, reward,
                reflection, patterns, heuristics, checkpoints, metadata,
                domain, language, applied_patterns, salient_features
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(episode_id) DO UPDATE SET
                task_type = excluded.task_type,
                task_description = excluded.task_description,
                context = excluded.context,
                start_time = excluded.start_time,
                end_time = excluded.end_time,
                steps = excluded.steps,
                outcome = excluded.outcome,
                reward = excluded.reward,
                reflection = excluded.reflection,
                patterns = excluded.patterns,
                heuristics = excluded.heuristics,
                checkpoints = excluded.checkpoints,
                metadata = excluded.metadata,
                domain = excluded.domain,
                language = excluded.language,
                applied_patterns = excluded.applied_patterns,
                salient_features = excluded.salient_features
        "#;

/// The JSON payloads one episode row holds.
pub(super) struct EpisodeRowValues {
    pub(super) context: String,
    pub(super) steps: String,
    pub(super) outcome: String,
    pub(super) reward: String,
    pub(super) reflection: String,
    pub(super) patterns: String,
    pub(super) heuristics: String,
    pub(super) checkpoints: String,
    pub(super) metadata: String,
    pub(super) applied_patterns: String,
    /// `None` persists SQL `NULL`, which legacy rows also decode to.
    pub(super) salient_features: Option<String>,
}

impl EpisodeRowValues {
    /// Serialize an episode's JSON columns.
    pub(super) fn serialize(episode: &Episode) -> Result<Self> {
        Ok(Self {
            context: serde_json::to_string(&episode.context).map_err(Error::Serialization)?,
            steps: serde_json::to_string(&episode.steps).map_err(Error::Serialization)?,
            outcome: serde_json::to_string(&episode.outcome).map_err(Error::Serialization)?,
            reward: serde_json::to_string(&episode.reward).map_err(Error::Serialization)?,
            reflection: serde_json::to_string(&episode.reflection).map_err(Error::Serialization)?,
            patterns: serde_json::to_string(&episode.patterns).map_err(Error::Serialization)?,
            heuristics: serde_json::to_string(&episode.heuristics).map_err(Error::Serialization)?,
            checkpoints: serde_json::to_string(&episode.checkpoints)
                .map_err(Error::Serialization)?,
            metadata: serde_json::to_string(&episode.metadata).map_err(Error::Serialization)?,
            applied_patterns: serde_json::to_string(&episode.applied_patterns)
                .map_err(Error::Serialization)?,
            salient_features: episode
                .salient_features
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .map_err(Error::Serialization)?,
        })
    }
}
