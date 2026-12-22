//! Feedback command implementations

use super::types::FeedbackCommands;
use crate::config::Config;
use crate::output::{Output, OutputFormat};
use anyhow::{Result, anyhow};
use do_memory_core::PersistenceReceipt;
use do_memory_core::SelfLearningMemory;
use do_memory_core::memory::attribution::{RecommendationFeedback, RecommendationSession};
use do_memory_core::types::TaskOutcome;
use serde::Serialize;
use std::io::Write;
use uuid::Uuid;

/// Parse one comma-separated UUID option, naming the option and the offending
/// value on failure.
///
/// `filter_map(..ok())` used to drop malformed entries, so a mixed list recorded
/// a session that had silently lost an id while still reporting the input count
/// (issue #1433). Every supplied id is checked before anything is previewed or
/// persisted.
fn parse_uuid_list(option: &str, ids: &[String]) -> Result<Vec<Uuid>> {
    ids.iter()
        .enumerate()
        .map(|(index, raw)| {
            let trimmed = raw.trim();
            // The offending value is deliberately not echoed: it is operator
            // input, and echoing it is reported as cleartext logging. The
            // 1-based position plus the length identifies the entry uniquely.
            Uuid::parse_str(trimmed).map_err(|e| {
                anyhow!(
                    "Invalid {option} entry #{} ({} character(s)): {}",
                    index + 1,
                    trimmed.chars().count(),
                    e
                )
            })
        })
        .collect()
}

/// Result for session recording
#[derive(Debug, Serialize)]
pub struct RecordSessionResult {
    pub success: bool,
    pub session_id: String,
    pub episode_id: String,
    pub patterns_recommended: usize,
    pub playbooks_recommended: usize,
    pub receipt: PersistenceReceipt,
}

impl Output for RecordSessionResult {
    fn write_human<W: Write>(&self, mut writer: W) -> anyhow::Result<()> {
        writeln!(
            writer,
            "Recorded recommendation session: {}",
            self.session_id
        )?;
        writeln!(writer, "  Episode: {}", self.episode_id)?;
        writeln!(
            writer,
            "  Patterns recommended: {}",
            self.patterns_recommended
        )?;
        writeln!(
            writer,
            "  Playbooks recommended: {}",
            self.playbooks_recommended
        )?;
        crate::commands::attribution_output::write_durability_line(&mut writer, &self.receipt)?;
        Ok(())
    }
}

/// Result for feedback recording
#[derive(Debug, Serialize)]
pub struct RecordFeedbackResult {
    pub success: bool,
    pub session_id: String,
    pub patterns_applied: usize,
    pub episodes_consulted: usize,
    pub receipt: PersistenceReceipt,
}

impl Output for RecordFeedbackResult {
    fn write_human<W: Write>(&self, mut writer: W) -> anyhow::Result<()> {
        writeln!(writer, "Recorded feedback for session: {}", self.session_id)?;
        writeln!(writer, "  Patterns applied: {}", self.patterns_applied)?;
        writeln!(writer, "  Episodes consulted: {}", self.episodes_consulted)?;
        crate::commands::attribution_output::write_durability_line(&mut writer, &self.receipt)?;
        Ok(())
    }
}

/// Result for stats
#[derive(Debug, Serialize)]
pub struct StatsResult {
    pub total_sessions: usize,
    pub total_feedback: usize,
    pub patterns_applied: usize,
    pub patterns_ignored: usize,
    pub adoption_rate: f32,
    pub success_after_adoption_rate: f32,
    pub avg_agent_rating: Option<f32>,
}

impl Output for StatsResult {
    fn write_human<W: Write>(&self, mut writer: W) -> anyhow::Result<()> {
        writeln!(writer, "Recommendation Statistics")?;
        writeln!(writer, "=========================")?;
        writeln!(writer, "  Total sessions: {}", self.total_sessions)?;
        writeln!(writer, "  Total feedback records: {}", self.total_feedback)?;
        writeln!(writer, "  Patterns applied: {}", self.patterns_applied)?;
        writeln!(writer, "  Patterns ignored: {}", self.patterns_ignored)?;
        writeln!(
            writer,
            "  Adoption rate: {:.1}%",
            self.adoption_rate * 100.0
        )?;
        writeln!(
            writer,
            "  Success after adoption: {:.1}%",
            self.success_after_adoption_rate * 100.0
        )?;
        if let Some(rating) = self.avg_agent_rating {
            writeln!(writer, "  Average agent rating: {:.2}", rating)?;
        }
        Ok(())
    }
}

/// Handle feedback subcommands
pub async fn handle_feedback_command(
    command: FeedbackCommands,
    memory: &SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    dry_run: bool,
) -> Result<()> {
    match command {
        FeedbackCommands::RecordSession {
            episode_id,
            patterns,
            playbooks,
        } => record_session(episode_id, patterns, playbooks, memory, format, dry_run).await,
        FeedbackCommands::RecordFeedback {
            session,
            applied,
            consulted,
            outcome,
            message,
            rating,
        } => {
            record_feedback(
                session, applied, consulted, outcome, message, rating, memory, format, dry_run,
            )
            .await
        }
        FeedbackCommands::Stats => show_stats(memory, format, dry_run).await,
    }
}

/// Record a recommendation session
async fn record_session(
    episode_id: String,
    patterns: Vec<String>,
    playbooks: Vec<String>,
    memory: &SelfLearningMemory,
    format: OutputFormat,
    dry_run: bool,
) -> Result<()> {
    // Validate every id before the preview or any persistence attempt.
    let episode_uuid =
        Uuid::parse_str(&episode_id).map_err(|e| anyhow!("Invalid episode ID: {}", e))?;
    let playbook_uuids = parse_uuid_list("--playbooks", &playbooks)?;
    // Parsing is all-or-nothing, so the accepted count equals the input count.
    let accepted_playbooks = playbook_uuids.len();

    if dry_run {
        println!(
            "Would record recommendation session with {} patterns and {} playbooks",
            patterns.len(),
            playbooks.len()
        );
        return Ok(());
    }

    // Create session
    let session_id = Uuid::new_v4();
    let session = RecommendationSession {
        session_id,
        episode_id: episode_uuid,
        timestamp: chrono::Utc::now(),
        recommended_pattern_ids: patterns.clone(),
        recommended_playbook_ids: playbook_uuids.clone(),
    };

    // Record session (checked: returns a truthful persistence receipt)
    let receipt = memory.record_recommendation_session_checked(session).await;

    let result = RecordSessionResult {
        success: receipt.is_durable(),
        session_id: session_id.to_string(),
        episode_id,
        patterns_recommended: patterns.len(),
        playbooks_recommended: accepted_playbooks,
        receipt,
    };

    format.print_output(&result)
}

/// Record feedback about a recommendation session
#[expect(clippy::too_many_arguments)]
async fn record_feedback(
    session_id: String,
    applied_patterns: Vec<String>,
    consulted_episodes: Vec<String>,
    outcome_str: String,
    message: String,
    rating: Option<f32>,
    memory: &SelfLearningMemory,
    format: OutputFormat,
    dry_run: bool,
) -> Result<()> {
    // Validate every id before the preview or any persistence attempt.
    let session_uuid =
        Uuid::parse_str(&session_id).map_err(|e| anyhow!("Invalid session ID: {}", e))?;
    let consulted_uuids = parse_uuid_list("--consulted", &consulted_episodes)?;
    // Parsing is all-or-nothing, so the accepted count equals the input count.
    let accepted_consulted = consulted_uuids.len();

    if dry_run {
        println!(
            "Would record feedback with {} applied patterns and {} consulted episodes",
            applied_patterns.len(),
            consulted_episodes.len()
        );
        return Ok(());
    }

    // Parse outcome
    let outcome = match outcome_str.to_lowercase().as_str() {
        "success" => TaskOutcome::Success {
            verdict: message,
            artifacts: vec![],
        },
        "partial" => TaskOutcome::PartialSuccess {
            verdict: message,
            completed: vec![],
            failed: vec![],
        },
        "failure" => TaskOutcome::Failure {
            reason: message,
            error_details: None,
        },
        _ => {
            return Err(anyhow!(
                "Invalid outcome '{}'. Must be: success, partial, or failure",
                outcome_str
            ));
        }
    };

    // Create feedback
    let feedback = RecommendationFeedback {
        revision: 0,
        session_id: session_uuid,
        applied_pattern_ids: applied_patterns.clone(),
        consulted_episode_ids: consulted_uuids.clone(),
        outcome,
        agent_rating: rating,
    };

    // Record feedback (checked: preserves all rejection errors and returns a
    // truthful persistence receipt)
    let receipt = memory
        .record_recommendation_feedback_checked(feedback)
        .await?;

    let result = RecordFeedbackResult {
        success: receipt.is_durable(),
        session_id,
        patterns_applied: applied_patterns.len(),
        episodes_consulted: accepted_consulted,
        receipt,
    };

    format.print_output(&result)
}

/// Show recommendation statistics
async fn show_stats(
    memory: &SelfLearningMemory,
    format: OutputFormat,
    dry_run: bool,
) -> Result<()> {
    if dry_run {
        println!("Would show recommendation statistics");
        return Ok(());
    }

    let stats = memory.get_recommendation_stats().await;

    let result = StatsResult {
        total_sessions: stats.total_sessions,
        total_feedback: stats.total_feedback,
        patterns_applied: stats.patterns_applied,
        patterns_ignored: stats.patterns_ignored,
        adoption_rate: stats.adoption_rate,
        success_after_adoption_rate: stats.success_after_adoption_rate,
        avg_agent_rating: stats.avg_agent_rating,
    };

    format.print_output(&result)
}

#[cfg(test)]
#[path = "core_tests.rs"]
mod tests;
