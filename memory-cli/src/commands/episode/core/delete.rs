//! Episode deletion command

use super::errors::deletion_error;
use crate::config::Config;
use crate::output::OutputFormat;
use do_memory_core::SelfLearningMemory;
use serde::Serialize;
use std::io::Write;
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct DeletionResult {
    pub success: bool,
    pub episode_id: String,
    pub message: String,
}

impl crate::output::Output for DeletionResult {
    fn write_human<W: Write>(&self, mut writer: W) -> anyhow::Result<()> {
        if self.success {
            writeln!(writer, "✓ {}", self.message)?;
        } else {
            writeln!(writer, "✗ {}", self.message)?;
        }
        Ok(())
    }
}

pub async fn delete_episode(
    episode_id: String,
    memory: &SelfLearningMemory,
    config: &Config,
    format: OutputFormat,
    dry_run: bool,
) -> anyhow::Result<()> {
    let uuid = Uuid::parse_str(&episode_id)
        .map_err(|_| anyhow::anyhow!("Invalid episode ID format: {}", episode_id))?;

    if dry_run {
        println!("[DRY RUN] Would delete episode: {}", episode_id);
        return Ok(());
    }

    let result = delete_episode_by_id(memory, uuid).await?;
    format.print_output(&result)
}

async fn delete_episode_by_id(
    memory: &SelfLearningMemory,
    episode_id: Uuid,
) -> anyhow::Result<DeletionResult> {
    // The core deletion probe owns the "unknown id vs failed backend" decision: it
    // refuses a missing episode before any tier delete and returns the backend's
    // own error when a probe fails (issues #1328, #1380), so a storage fault is
    // never reported as a deleted or missing episode here.
    memory
        .delete_episode(episode_id)
        .await
        .map_err(|e| deletion_error(&episode_id.to_string(), e))?;

    Ok(DeletionResult {
        success: true,
        episode_id: episode_id.to_string(),
        message: format!("Successfully deleted episode: {}", episode_id),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use do_memory_core::{MemoryConfig, TaskContext, TaskType};

    fn memory() -> SelfLearningMemory {
        SelfLearningMemory::with_config(MemoryConfig {
            quality_threshold: 0.0,
            ..MemoryConfig::default()
        })
    }

    async fn started(memory: &SelfLearningMemory) -> Uuid {
        memory
            .start_episode(
                "delete me".to_string(),
                TaskContext::default(),
                TaskType::Testing,
            )
            .await
    }

    #[tokio::test]
    async fn deleting_an_existing_episode_reports_success() {
        let memory = memory();
        let id = started(&memory).await;

        delete_episode(
            id.to_string(),
            &memory,
            &Config::default(),
            OutputFormat::Json,
            false,
        )
        .await
        .expect("an existing episode is deleted");

        assert!(
            memory.get_episode(id).await.is_err(),
            "the episode is gone after a successful delete"
        );
    }

    #[tokio::test]
    async fn deleting_an_unknown_episode_says_not_found() {
        // Only a confirmed miss may reach that wording; the mapping itself is
        // pinned in `super::errors`.
        let message = delete_episode(
            "00000000-0000-0000-0000-000000000042".to_string(),
            &memory(),
            &Config::default(),
            OutputFormat::Json,
            false,
        )
        .await
        .expect_err("an unknown episode is refused")
        .to_string();

        assert!(message.contains("Episode not found"), "{message}");
    }

    #[tokio::test]
    async fn a_dry_run_previews_without_deleting() {
        let memory = memory();
        let id = started(&memory).await;

        delete_episode(
            id.to_string(),
            &memory,
            &Config::default(),
            OutputFormat::Human,
            true,
        )
        .await
        .expect("a preview succeeds");

        assert!(
            memory.get_episode(id).await.is_ok(),
            "a preview must not delete anything"
        );
    }
}
