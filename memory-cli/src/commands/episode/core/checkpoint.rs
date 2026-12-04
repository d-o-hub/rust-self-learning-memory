//! Episode checkpoint CLI commands (ADR-044 Feature 3)

use super::compact_handoff::CompactHandoffResult;
use crate::config::Config;
use crate::output::OutputFormat;
use anyhow::{Result, anyhow};
use do_memory_core::SelfLearningMemory;
use do_memory_core::memory::checkpoint::{
    HandoffBudget, checkpoint_episode, checkpoint_episode_with_note, get_compact_handoff_pack,
    get_handoff_pack, resume_from_compact, resume_from_handoff,
};
use serde::Serialize;
use uuid::Uuid;

/// Create a checkpoint for an episode
pub async fn checkpoint(
    episode_id: String,
    reason: String,
    note: Option<String>,
    memory: &SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    dry_run: bool,
) -> Result<()> {
    // Parse episode ID
    let episode_uuid =
        Uuid::parse_str(&episode_id).map_err(|e| anyhow!("Invalid episode ID: {}", e))?;

    if dry_run {
        let episode = memory
            .get_episode(episode_uuid)
            .await
            .map_err(|e| anyhow!("Failed to load episode: {}", e))?;
        if episode.is_complete() {
            return Err(anyhow!("Cannot create checkpoint for completed episode"));
        }
        let preview = CheckpointPreview {
            action: "checkpoint",
            episode_id,
            label: reason,
            step_number: episode.steps.len(),
            note,
            dry_run: true,
        };
        preview.write(format)?;
        return Ok(());
    }

    // Create checkpoint
    let checkpoint = if let Some(n) = note {
        checkpoint_episode_with_note(memory, episode_uuid, reason.clone(), Some(n)).await
    } else {
        checkpoint_episode(memory, episode_uuid, reason.clone()).await
    }
    .map_err(|e| anyhow!("Failed to create checkpoint: {}", e))?;

    let result = CheckpointResult {
        checkpoint_id: checkpoint.checkpoint_id.to_string(),
        episode_id: episode_id.clone(),
        label: checkpoint.label,
        step_number: checkpoint.step_number,
        timestamp: checkpoint.timestamp.to_rfc3339(),
        is_abstention: checkpoint.is_abstention_checkpoint,
    };

    result.write(format)?;
    Ok(())
}

/// List checkpoints for an episode
pub async fn list_checkpoints(
    episode_id: String,
    memory: &SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
) -> Result<()> {
    // Parse episode ID
    let episode_uuid =
        Uuid::parse_str(&episode_id).map_err(|e| anyhow!("Invalid episode ID: {}", e))?;

    // Get the checkpoint list via the projection query (HY-03): the full
    // episode payload is never loaded.
    let checkpoints = memory
        .get_checkpoints(episode_uuid)
        .await
        .map_err(|e| anyhow!("Failed to get checkpoints: {}", e))?;

    let mut results = Vec::new();
    for checkpoint in &checkpoints {
        results.push(CheckpointResult {
            checkpoint_id: checkpoint.checkpoint_id.to_string(),
            episode_id: episode_id.clone(),
            label: checkpoint.label.clone(),
            step_number: checkpoint.step_number,
            timestamp: checkpoint.timestamp.to_rfc3339(),
            is_abstention: checkpoint.is_abstention_checkpoint,
        });
    }

    match format {
        OutputFormat::Json => {
            println!("{}", serde_json::to_string_pretty(&results)?);
        }
        OutputFormat::Yaml => {
            println!("{}", serde_yaml::to_string(&results)?);
        }
        OutputFormat::Human => {
            println!("Checkpoints for Episode: {}", episode_id);
            if results.is_empty() {
                println!("  No checkpoints found.");
            } else {
                for checkpoint in results {
                    if checkpoint.is_abstention {
                        println!(
                            "  [ABSTAIN] step={} label={}",
                            checkpoint.step_number, checkpoint.label
                        );
                    } else {
                        println!(
                            "  [CHECKPOINT] step={} label={}",
                            checkpoint.step_number, checkpoint.label
                        );
                    }
                }
            }
        }
    }

    Ok(())
}

/// Get a handoff pack from a checkpoint.
///
/// Compact byte-budgeted profile by default; `--full` returns the unbounded
/// pack for audit/debug use.
pub async fn handoff(
    checkpoint_id: String,
    full: bool,
    max_bytes: Option<usize>,
    memory: &SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    _dry_run: bool,
) -> Result<()> {
    // Parse checkpoint ID
    let checkpoint_uuid =
        Uuid::parse_str(&checkpoint_id).map_err(|e| anyhow!("Invalid checkpoint ID: {}", e))?;

    if full {
        return handoff_full(checkpoint_uuid, memory, format).await;
    }

    let mut budget = HandoffBudget::default();
    if let Some(max_bytes) = max_bytes {
        if max_bytes < 1024 {
            return Err(anyhow!("max_bytes {max_bytes} below minimum 1024"));
        }
        budget.max_bytes = max_bytes;
    }

    // Get compact handoff pack
    let pack = get_compact_handoff_pack(memory, checkpoint_uuid, budget)
        .await
        .map_err(|e| anyhow!("Failed to get handoff pack: {}", e))?;

    let result = CompactHandoffResult::from(pack);
    result.write(format)?;
    Ok(())
}

/// Get the full unbounded handoff pack (audit/debug).
async fn handoff_full(
    checkpoint_uuid: Uuid,
    memory: &SelfLearningMemory,
    format: OutputFormat,
) -> Result<()> {
    // Get handoff pack
    let handoff = get_handoff_pack(memory, checkpoint_uuid)
        .await
        .map_err(|e| anyhow!("Failed to get handoff pack: {}", e))?;

    let result = HandoffResult {
        checkpoint_id: handoff.checkpoint_id.to_string(),
        episode_id: handoff.episode_id.to_string(),
        current_goal: handoff.current_goal,
        timestamp: handoff.timestamp.to_rfc3339(),
        steps_completed_count: handoff.steps_completed.len(),
        what_worked: handoff.what_worked,
        what_failed: handoff.what_failed,
        salient_facts: handoff.salient_facts,
        suggested_next_steps: handoff.suggested_next_steps,
        pattern_count: handoff.relevant_patterns.len(),
        heuristic_count: handoff.relevant_heuristics.len(),
    };

    result.write(format)?;
    Ok(())
}

/// Resume work from a handoff pack.
///
/// Resumes from the default compact profile; `--full` resumes from the
/// unbounded pack instead.
pub async fn resume(
    checkpoint_id: String,
    full: bool,
    memory: &SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    dry_run: bool,
) -> Result<()> {
    // Parse checkpoint ID
    let checkpoint_uuid =
        Uuid::parse_str(&checkpoint_id).map_err(|e| anyhow!("Invalid checkpoint ID: {}", e))?;

    if dry_run {
        let (source_episode_id, profile) = if full {
            let handoff = get_handoff_pack(memory, checkpoint_uuid)
                .await
                .map_err(|e| anyhow!("Failed to get handoff pack: {}", e))?;
            (handoff.episode_id, "full")
        } else {
            let pack = get_compact_handoff_pack(memory, checkpoint_uuid, HandoffBudget::default())
                .await
                .map_err(|e| anyhow!("Failed to get handoff pack: {}", e))?;
            (pack.episode_id, "compact")
        };

        let preview = ResumePreview {
            action: "resume",
            checkpoint_id,
            source_episode_id: source_episode_id.to_string(),
            profile,
            dry_run: true,
        };
        preview.write(format)?;
        return Ok(());
    }

    // Get handoff pack first
    let new_episode_id = if full {
        let handoff = get_handoff_pack(memory, checkpoint_uuid)
            .await
            .map_err(|e| anyhow!("Failed to get handoff pack: {}", e))?;

        // Resume from handoff
        resume_from_handoff(memory, handoff)
            .await
            .map_err(|e| anyhow!("Failed to resume from handoff: {}", e))?
    } else {
        let pack = get_compact_handoff_pack(memory, checkpoint_uuid, HandoffBudget::default())
            .await
            .map_err(|e| anyhow!("Failed to get handoff pack: {}", e))?;

        // Resume from compact handoff
        resume_from_compact(memory, pack)
            .await
            .map_err(|e| anyhow!("Failed to resume from handoff: {}", e))?
    };

    let result = ResumeResult {
        new_episode_id: new_episode_id.to_string(),
        checkpoint_id: checkpoint_id.clone(),
    };

    result.write(format)?;
    Ok(())
}

/// Preview of a checkpoint that would be created.
#[derive(Debug, Serialize)]
struct CheckpointPreview {
    action: &'static str,
    episode_id: String,
    label: String,
    step_number: usize,
    note: Option<String>,
    dry_run: bool,
}

impl Output for CheckpointPreview {
    fn write(&self, format: OutputFormat) -> Result<()> {
        match format {
            OutputFormat::Json => println!("{}", serde_json::to_string_pretty(self)?),
            OutputFormat::Yaml => println!("{}", serde_yaml::to_string(self)?),
            OutputFormat::Human => {
                println!("Would create checkpoint (dry run)");
                println!("  Episode: {}", self.episode_id);
                println!("  Reason: {}", self.label);
                println!("  Step: {}", self.step_number);
            }
        }
        Ok(())
    }
}

/// Preview of a resume that would create a new episode.
#[derive(Debug, Serialize)]
struct ResumePreview {
    action: &'static str,
    checkpoint_id: String,
    source_episode_id: String,
    profile: &'static str,
    dry_run: bool,
}

impl Output for ResumePreview {
    fn write(&self, format: OutputFormat) -> Result<()> {
        match format {
            OutputFormat::Json => println!("{}", serde_json::to_string_pretty(self)?),
            OutputFormat::Yaml => println!("{}", serde_yaml::to_string(self)?),
            OutputFormat::Human => {
                println!("Would resume from checkpoint (dry run)");
                println!("  Checkpoint: {}", self.checkpoint_id);
                println!("  Source episode: {}", self.source_episode_id);
                println!("  Profile: {}", self.profile);
            }
        }
        Ok(())
    }
}

/// Result of checkpoint creation
#[derive(Debug, Serialize)]
pub struct CheckpointResult {
    /// Checkpoint ID
    pub checkpoint_id: String,
    /// Episode ID
    pub episode_id: String,
    /// Reason for checkpoint
    pub label: String,
    /// Step number at checkpoint
    pub step_number: usize,
    /// When checkpoint was created
    pub timestamp: String,
    /// Whether it's an abstention checkpoint
    pub is_abstention: bool,
}

/// Result of handoff pack retrieval
#[derive(Debug, Serialize)]
pub struct HandoffResult {
    /// Checkpoint ID
    pub checkpoint_id: String,
    /// Episode ID
    pub episode_id: String,
    /// Current goal
    pub current_goal: String,
    /// Timestamp
    pub timestamp: String,
    /// Number of steps completed
    pub steps_completed_count: usize,
    /// What worked
    pub what_worked: Vec<String>,
    /// What failed
    pub what_failed: Vec<String>,
    /// Salient facts
    pub salient_facts: Vec<String>,
    /// Suggested next steps
    pub suggested_next_steps: Vec<String>,
    /// Pattern count
    pub pattern_count: usize,
    /// Heuristic count
    pub heuristic_count: usize,
}

/// Result of resume operation
#[derive(Debug, Serialize)]
pub struct ResumeResult {
    /// New episode ID created
    pub new_episode_id: String,
    /// Original checkpoint ID
    pub checkpoint_id: String,
}

pub(super) trait Output: Serialize {
    fn write(&self, format: OutputFormat) -> Result<()>;
}

impl Output for CheckpointResult {
    fn write(&self, format: OutputFormat) -> Result<()> {
        match format {
            OutputFormat::Json => {
                println!("{}", serde_json::to_string_pretty(self)?);
            }
            OutputFormat::Human => {
                if self.is_abstention {
                    println!("[ABSTAIN] Checkpoint created automatically");
                } else {
                    println!("Checkpoint created successfully!");
                }
                println!("  Checkpoint ID: {}", self.checkpoint_id);
                println!("  Episode ID:    {}", self.episode_id);
                println!("  Label:         {}", self.label);
                println!("  Step Number:   {}", self.step_number);
                println!("  Timestamp:     {}", self.timestamp);
            }
            OutputFormat::Yaml => {
                println!("{}", serde_yaml::to_string(self)?);
            }
        }
        Ok(())
    }
}

impl Output for HandoffResult {
    fn write(&self, format: OutputFormat) -> Result<()> {
        match format {
            OutputFormat::Json => {
                println!("{}", serde_json::to_string_pretty(self)?);
            }
            OutputFormat::Human => {
                println!("Handoff Pack for Checkpoint: {}", self.checkpoint_id);
                println!("  Episode ID:      {}", self.episode_id);
                println!("  Goal:            {}", self.current_goal);
                println!("  Steps Completed: {}", self.steps_completed_count);
                println!("  Patterns:        {}", self.pattern_count);
                println!("  Heuristics:      {}", self.heuristic_count);
                println!();

                if !self.what_worked.is_empty() {
                    println!("What Worked:");
                    for item in &self.what_worked {
                        println!("  + {}", item);
                    }
                    println!();
                }

                if !self.what_failed.is_empty() {
                    println!("What Failed:");
                    for item in &self.what_failed {
                        println!("  - {}", item);
                    }
                    println!();
                }

                if !self.suggested_next_steps.is_empty() {
                    println!("Suggested Next Steps:");
                    for (i, step) in self.suggested_next_steps.iter().enumerate() {
                        println!("  {}. {}", i + 1, step);
                    }
                    println!();
                }

                if !self.salient_facts.is_empty() {
                    println!("Salient Facts:");
                    for fact in &self.salient_facts {
                        println!("  * {}", fact);
                    }
                }
            }
            OutputFormat::Yaml => {
                println!("{}", serde_yaml::to_string(self)?);
            }
        }
        Ok(())
    }
}

impl Output for ResumeResult {
    fn write(&self, format: OutputFormat) -> Result<()> {
        match format {
            OutputFormat::Json => {
                println!("{}", serde_json::to_string_pretty(self)?);
            }
            OutputFormat::Human => {
                println!("Resumed work successfully!");
                println!("  New Episode ID:    {}", self.new_episode_id);
                println!("  From Checkpoint:   {}", self.checkpoint_id);
            }
            OutputFormat::Yaml => {
                println!("{}", serde_yaml::to_string(self)?);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
