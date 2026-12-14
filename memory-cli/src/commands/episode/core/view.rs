//! View episode command implementation

use super::errors::lookup_error;
use crate::config::Config;
#[cfg(feature = "turso")]
use crate::output::Output;
use crate::output::OutputFormat;
use do_memory_core::SelfLearningMemory;

pub async fn view_episode(
    episode_id: String,
    memory: &SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
) -> anyhow::Result<()> {
    let episode_id_str = episode_id.clone();
    use uuid::Uuid;

    // Parse episode ID
    let episode_uuid = Uuid::parse_str(&episode_id)
        .map_err(|_| anyhow::anyhow!("Invalid episode ID format: {}", episode_id))?;

    // Get the episode
    let episode = memory
        .get_episode(episode_uuid)
        .await
        .map_err(|e| lookup_error(&episode_id_str, e))?;

    let summary = memory
        .get_episode_summary(episode_uuid)
        .await
        .ok()
        .flatten();

    let outcome = episode.outcome.as_ref().map(|outcome| {
        serde_json::json!({
            "type": match outcome {
                do_memory_core::TaskOutcome::Success { .. } => "success",
                do_memory_core::TaskOutcome::PartialSuccess { .. } => "partial_success",
                do_memory_core::TaskOutcome::Failure { .. } => "failure",
                do_memory_core::TaskOutcome::Abstained { .. } => "abstained",
            },
        })
    });

    let episode_detail = serde_json::json!({
        "episode_id": episode.episode_id.to_string(),
        "task_description": episode.task_description,
        "task_type": format!("{:?}", episode.task_type),
        "context": serde_json::to_value(&episode.context).unwrap_or_default(),
        "status": if episode.is_complete() { "completed" } else { "in_progress" },
        "created_at": episode.start_time.to_rfc3339(),
        "completed_at": episode.end_time.map(|t| t.to_rfc3339()),
        "duration_ms": episode.end_time.map(|end| (end - episode.start_time).num_milliseconds()),
        "steps_count": episode.steps.len(),
        "steps": episode.steps.iter().enumerate().map(|(i, step)| {
            let (success, observation) = match &step.result {
                Some(do_memory_core::ExecutionResult::Success { output }) => (true, Some(output.clone())),
                Some(do_memory_core::ExecutionResult::Error { message }) => (false, Some(message.clone())),
                Some(do_memory_core::ExecutionResult::Timeout) => (false, Some("Timeout".to_string())),
                None => (false, None),
            };
            serde_json::json!({
                "step": i + 1,
                "tool": step.tool,
                "action": step.action,
                "success": success,
                "latency_ms": step.latency_ms,
                "tokens": step.tokens_used,
                "observation": observation,
            })
        }).collect::<Vec<_>>(),
        "outcome": outcome,
        "reward": episode.reward.as_ref().map(|r| serde_json::json!({
            "total": r.total,
            "base": r.base,
            "efficiency": r.efficiency,
            "complexity_bonus": r.complexity_bonus,
            "quality_multiplier": r.quality_multiplier,
            "learning_bonus": r.learning_bonus,
        })),
        "reflection": episode.reflection.as_ref().map(|r| serde_json::json!({
            "successes": r.successes,
            "improvements": r.improvements,
            "insights": r.insights,
            "generated_at": r.generated_at,
        })),
        "summary": summary.as_ref().map(|s| serde_json::json!({
            "summary_text": s.summary_text,
            "key_concepts": s.key_concepts,
            "key_steps": s.key_steps,
            "created_at": s.created_at.to_rfc3339(),
        })),
        "patterns_count": episode.patterns.len(),
        "heuristics_count": episode.heuristics.len(),
    });

    #[cfg(feature = "turso")]
    {
        // Create a detailed view structure for nice output
        #[derive(Debug, serde::Serialize, serde::Deserialize)]
        struct EpisodeDetail {
            episode_id: String,
            task_description: String,
            task_type: String,
            context: serde_json::Value,
            status: String,
            created_at: String,
            completed_at: Option<String>,
            duration_ms: Option<i64>,
            steps_count: usize,
            steps: Vec<serde_json::Value>,
            outcome: Option<serde_json::Value>,
            reward: Option<serde_json::Value>,
            reflection: Option<serde_json::Value>,
            summary: Option<serde_json::Value>,
            patterns_count: usize,
            heuristics_count: usize,
        }

        impl Output for EpisodeDetail {
            fn write_human<W: std::io::Write>(&self, mut writer: W) -> anyhow::Result<()> {
                use colored::*;

                writeln!(writer, "{}", "Episode Details".bold().underline())?;
                writeln!(writer, "ID: {}", self.episode_id.dimmed())?;
                writeln!(writer, "Task: {}", self.task_description)?;
                writeln!(writer, "Type: {}", self.task_type)?;
                writeln!(
                    writer,
                    "Status: {}",
                    if self.completed_at.is_some() {
                        "Completed".green()
                    } else {
                        "In Progress".yellow()
                    }
                )?;
                writeln!(writer, "Created: {}", self.created_at)?;

                if let Some(completed) = &self.completed_at {
                    writeln!(writer, "Completed: {}", completed)?;
                }

                if let Some(duration) = self.duration_ms {
                    writeln!(writer, "Duration: {}ms", duration)?;
                }
                writeln!(writer, "Steps: {}", self.steps_count)?;

                // Only show context if it's not default/empty
                if self.context != serde_json::json!({}) {
                    writeln!(writer, "\nContext:")?;
                    writeln!(writer, "{:#?}", self.context)?;
                }

                // Show outcome if available
                if let Some(ref outcome) = self.outcome {
                    writeln!(writer, "\nOutcome:")?;
                    writeln!(writer, "{:#?}", outcome)?;
                }

                // Show reflection if available
                if let Some(ref reflection) = self.reflection {
                    writeln!(writer, "\nReflection:")?;
                    writeln!(writer, "{}", reflection)?;
                }

                // Show reward if available
                if let Some(ref reward) = self.reward {
                    writeln!(writer, "\nReward:")?;
                    writeln!(writer, "{:#?}", reward)?;
                }

                // Show semantic summary if available
                if let Some(ref summary) = self.summary {
                    if let Some(text) = summary.get("summary_text").and_then(|v| v.as_str()) {
                        writeln!(writer, "\nSummary:")?;
                        writeln!(writer, "{}", text)?;
                    }
                    if let Some(concepts) = summary.get("key_concepts").and_then(|v| v.as_array()) {
                        if !concepts.is_empty() {
                            let joined: Vec<&str> =
                                concepts.iter().filter_map(|c| c.as_str()).collect();
                            writeln!(writer, "Key Concepts: {}", joined.join(", "))?;
                        }
                    }
                }

                Ok(())
            }
        }

        let detail: EpisodeDetail = serde_json::from_value(episode_detail)?;
        format.print_output(&detail)
    }

    #[cfg(not(feature = "turso"))]
    {
        match format {
            OutputFormat::Json => {
                println!("{}", serde_json::to_string_pretty(&episode_detail)?);
            }
            OutputFormat::Yaml => {
                println!("{}", serde_yaml::to_string(&episode_detail)?);
            }
            OutputFormat::Human => {
                println!("Episode Details");
                println!("ID: {}", episode.episode_id);
                println!("Task: {}", episode.task_description);
                println!("Type: {:?}", episode.task_type);
                println!(
                    "Status: {}",
                    if episode.is_complete() {
                        "completed"
                    } else {
                        "in_progress"
                    }
                );
                println!("Created: {}", episode.start_time.to_rfc3339());
                if let Some(end) = episode.end_time {
                    println!("Completed: {}", end.to_rfc3339());
                }
                if let Some(duration) = episode
                    .end_time
                    .map(|end| (end - episode.start_time).num_milliseconds())
                {
                    println!("Duration: {}ms", duration);
                }
                println!("Steps: {}", episode.steps.len());
                if !episode.patterns.is_empty() {
                    println!("Patterns: {}", episode.patterns.len());
                }
                if !episode.heuristics.is_empty() {
                    println!("Heuristics: {}", episode.heuristics.len());
                }
                if let Some(ref s) = summary {
                    println!("Summary: {}", s.summary_text);
                    if !s.key_concepts.is_empty() {
                        println!("Key Concepts: {}", s.key_concepts.join(", "));
                    }
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use do_memory_core::{MemoryConfig, TaskContext, TaskOutcome, TaskType};

    #[tokio::test]
    async fn view_renders_completed_episode_summary_as_json_and_human() {
        let memory = SelfLearningMemory::with_config(MemoryConfig {
            quality_threshold: 0.0,
            ..Default::default()
        });
        let episode_id = memory
            .start_episode(
                "Summarize a completed episode".to_string(),
                TaskContext::default(),
                TaskType::CodeGeneration,
            )
            .await;
        memory
            .complete_episode(
                episode_id,
                TaskOutcome::Success {
                    verdict: "completed".to_string(),
                    artifacts: vec![],
                },
            )
            .await
            .unwrap();
        assert!(
            memory
                .get_episode_summary(episode_id)
                .await
                .unwrap()
                .is_some()
        );

        view_episode(
            episode_id.to_string(),
            &memory,
            &Config::default(),
            OutputFormat::Json,
        )
        .await
        .unwrap();
        view_episode(
            episode_id.to_string(),
            &memory,
            &Config::default(),
            OutputFormat::Human,
        )
        .await
        .unwrap();
    }
}
