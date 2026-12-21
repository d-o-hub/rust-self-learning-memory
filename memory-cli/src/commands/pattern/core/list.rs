//! List patterns command implementation
//!
//! `pattern list` is an inventory: it enumerates the whole stored pattern set
//! (`get_all_patterns`) and only then applies the confidence/type filters, the
//! ordering and the `--limit` cut. Ranking against a `TaskContext` first would
//! hide matches beyond the ranking cutoff and mutate retrieval counters
//! (issue #1430).

use super::inventory::{cmp_score_desc_id_asc, enumerate_patterns};
use super::types::{PatternList, PatternSummary, PatternType};
use crate::config::Config;
use crate::output::{Output, OutputFormat};
use chrono::{DateTime, Utc};
use do_memory_core::patterns::Pattern;

/// Maximum allowed limit for pattern list operations
const MAX_LIST_LIMIT: usize = 1000;

/// Minimum allowed limit for pattern list operations
const MIN_LIST_LIMIT: usize = 1;

pub async fn list_patterns(
    min_confidence: f32,
    pattern_type: Option<PatternType>,
    limit: usize,
    memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
) -> anyhow::Result<()> {
    let inventory = enumerate_patterns(memory.get_all_patterns().await?);
    let pattern_list = build_pattern_list(inventory, min_confidence, pattern_type, limit);

    pattern_list.write(&mut std::io::stdout(), &format)?;

    // ADR-076: human empty-result diagnostics (JSON/YAML stay machine-stable).
    if pattern_list.total_count == 0 && format == OutputFormat::Human {
        super::print_empty_pattern_diagnostics();
    }

    Ok(())
}

/// Filter, order and truncate an enumerated pattern set for display.
///
/// `total_count` counts the eligible patterns *before* truncation; `limit`
/// only decides how many rows are printed.
#[must_use]
pub fn build_pattern_list(
    patterns: Vec<Pattern>,
    min_confidence: f32,
    pattern_type: Option<PatternType>,
    limit: usize,
) -> PatternList {
    let mut summaries: Vec<PatternSummary> = patterns
        .iter()
        .filter(|pattern| pattern.confidence() >= min_confidence)
        .filter(|pattern| matches_type(pattern, pattern_type.as_ref()))
        .map(summarize)
        .collect();

    // Confidence desc, pattern id asc: equal confidences stay stable.
    summaries.sort_by(|a, b| {
        cmp_score_desc_id_asc(a.confidence, &a.pattern_id, b.confidence, &b.pattern_id)
    });

    // Clamp limit to prevent resource exhaustion
    let total_count = summaries.len();
    summaries.truncate(limit.clamp(MIN_LIST_LIMIT, MAX_LIST_LIMIT));

    PatternList {
        patterns: summaries,
        total_count,
    }
}

fn summarize(pattern: &Pattern) -> PatternSummary {
    let effectiveness_data = pattern.effectiveness();

    PatternSummary {
        pattern_id: pattern.id().to_string(),
        pattern_type: type_name(pattern).to_string(),
        confidence: pattern.confidence(),
        effectiveness: effectiveness_data.effectiveness_score(),
        use_count: effectiveness_data.times_applied,
        last_used: format_relative_time(effectiveness_data.last_used),
        description: describe(pattern),
    }
}

fn type_name(pattern: &Pattern) -> &'static str {
    match pattern {
        Pattern::ToolSequence { .. } => "ToolSequence",
        Pattern::DecisionPoint { .. } => "DecisionPoint",
        Pattern::ErrorRecovery { .. } => "ErrorRecovery",
        Pattern::ContextPattern { .. } => "ContextPattern",
    }
}

fn requested_type_name(pattern_type: &PatternType) -> &'static str {
    match pattern_type {
        PatternType::ToolSequence => "ToolSequence",
        PatternType::DecisionPoint => "DecisionPoint",
        PatternType::ErrorRecovery => "ErrorRecovery",
        PatternType::ContextPattern => "ContextPattern",
    }
}

fn matches_type(pattern: &Pattern, pattern_type: Option<&PatternType>) -> bool {
    match pattern_type {
        Some(requested) => type_name(pattern) == requested_type_name(requested),
        None => true,
    }
}

fn describe(pattern: &Pattern) -> String {
    match pattern {
        Pattern::ToolSequence { tools, context, .. } => {
            format!(
                "Tool sequence: {} in {} domain",
                tools.join(" → "),
                context.domain
            )
        }
        Pattern::DecisionPoint {
            condition, action, ..
        } => {
            format!("Decision: {} → {}", condition, action)
        }
        Pattern::ErrorRecovery {
            error_type,
            recovery_steps,
            ..
        } => {
            format!(
                "Error recovery: {} with {} steps",
                error_type,
                recovery_steps.len()
            )
        }
        Pattern::ContextPattern {
            recommended_approach,
            ..
        } => {
            format!("Context pattern: {}", recommended_approach)
        }
    }
}

fn format_relative_time(dt: DateTime<Utc>) -> String {
    let now = Utc::now();
    let duration = now.signed_duration_since(dt);

    if duration.num_days() > 0 {
        format!("{} days ago", duration.num_days())
    } else if duration.num_hours() > 0 {
        format!("{} hours ago", duration.num_hours())
    } else if duration.num_minutes() > 0 {
        format!("{} minutes ago", duration.num_minutes())
    } else {
        "just now".to_string()
    }
}
