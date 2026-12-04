//! Create episode command implementation

use crate::config::Config;
use crate::errors::{EnhancedError, helpers};
use crate::output::Output;
use crate::output::OutputFormat;
use do_memory_core::SelfLearningMemory;
use do_memory_core::{TaskContext, TaskType};
use std::path::{Path, PathBuf};

/// Load and validate an episode context file, applying the explicit domain
/// override last. Available in every build, not only Turso builds.
fn load_context(context_path: Option<&Path>, domain: Option<&str>) -> anyhow::Result<TaskContext> {
    let mut ctx = if let Some(context_path) = context_path {
        let content = std::fs::read_to_string(context_path).context_with_help(
            &format!("Failed to read context file: {}", context_path.display()),
            helpers::INVALID_INPUT_HELP,
        )?;

        // Try to parse as JSON first, then YAML.
        if let Ok(ctx) = serde_json::from_str::<TaskContext>(&content) {
            ctx
        } else {
            serde_yaml::from_str(&content).context_with_help(
                &format!("Failed to parse context file: {}", context_path.display()),
                helpers::INVALID_INPUT_HELP,
            )?
        }
    } else {
        TaskContext::default()
    };

    if let Some(domain) = domain {
        ctx.domain = domain.to_string();
    }

    Ok(ctx)
}

pub async fn create_episode(
    task: String,
    context: Option<PathBuf>,
    domain: Option<String>,
    memory: &SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
    dry_run: bool,
) -> anyhow::Result<()> {
    // Validate the context before a dry-run or a durable write, so an absent or
    // invalid file never produces a successful-looking preview or episode.
    let context_data = load_context(context.as_deref(), domain.as_deref())?;

    if dry_run {
        println!("Would create episode with task: {}", task);
        if let Some(context_path) = context {
            println!("Would load context from: {}", context_path.display());
        }
        if let Some(d) = &domain {
            println!("Would set domain to: {}", d);
        }
        return Ok(());
    }

    // Use the pre-initialized memory system
    // Start the episode
    let episode_id = memory
        .start_episode(task.clone(), context_data, TaskType::CodeGeneration)
        .await;

    // Output the result. One struct for every build: a compile-time feature must
    // not rename a JSON field, and `episode_id` matches `episode view/complete/
    // log-step`, tags and feedback.
    #[derive(Debug, serde::Serialize)]
    struct CreateResult {
        episode_id: String,
        task: String,
        status: &'static str,
    }

    impl Output for CreateResult {
        fn write_human<W: std::io::Write>(&self, mut writer: W) -> anyhow::Result<()> {
            use colored::*;
            writeln!(writer, "{}", "Episode Created".green().bold())?;
            writeln!(writer, "ID: {}", self.episode_id.dimmed())?;
            writeln!(writer, "Task: {}", self.task)?;
            writeln!(writer, "Status: {}", self.status.green())?;
            Ok(())
        }
    }

    let result = CreateResult {
        episode_id: episode_id.to_string(),
        task,
        status: "created",
    };

    format.print_output(&result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn context_json_round_trips_and_domain_override_wins() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("context.json");
        std::fs::write(
            &path,
            r#"{"domain":"observability","language":"rust","framework":"tokio","complexity":"Complex","tags":["cli"]}"#,
        )
        .expect("write context");

        let ctx = load_context(Some(&path), Some("override")).expect("load context");

        assert_eq!(ctx.domain, "override");
        assert_eq!(ctx.language.as_deref(), Some("rust"));
        assert_eq!(ctx.framework.as_deref(), Some("tokio"));
        assert_eq!(ctx.tags, vec!["cli".to_string()]);
        assert_eq!(
            ctx.complexity,
            do_memory_core::types::ComplexityLevel::Complex
        );
    }

    #[test]
    fn context_yaml_is_accepted() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("context.yaml");
        std::fs::write(
            &path,
            "domain: data\nlanguage: rust\ncomplexity: Complex\ntags:\n  - yaml\n",
        )
        .expect("write context");

        let ctx = load_context(Some(&path), None).expect("load context");

        assert_eq!(ctx.domain, "data");
        assert_eq!(ctx.language.as_deref(), Some("rust"));
        assert_eq!(ctx.tags, vec!["yaml".to_string()]);
    }

    #[test]
    fn missing_context_file_names_the_path() {
        let path = std::path::Path::new("/definitely/missing/context.json");
        let error = load_context(Some(path), None).expect_err("missing file must fail");

        assert!(
            format!("{error:#}").contains("/definitely/missing/context.json"),
            "error should name the path: {error:#}"
        );
    }

    #[test]
    fn invalid_context_is_rejected() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("context.json");
        std::fs::write(&path, "domain: [not valid").expect("write context");

        let error = load_context(Some(&path), None).expect_err("invalid input must fail");

        assert!(
            format!("{error:#}").contains("context.json"),
            "error should name the file: {error:#}"
        );
    }
}
