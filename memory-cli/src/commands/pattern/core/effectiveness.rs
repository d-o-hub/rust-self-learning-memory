//! Pattern effectiveness command implementation
//!
//! `pattern effectiveness` is an inventory report: it enumerates the whole
//! stored pattern set (`get_all_patterns`), filters by `--min-uses`, orders
//! deterministically and only then applies `--top`. `total_patterns_analyzed`
//! counts the eligible patterns before that cut, and the report never records
//! retrievals, so inspecting effectiveness cannot change it (issue #1430).

use super::inventory::{cmp_score_desc_id_asc, enumerate_patterns};
use super::types::{EffectivenessRanking, EffectivenessRankings};
use crate::config::Config;
use crate::output::{Output, OutputFormat};
use do_memory_core::patterns::Pattern;

pub async fn pattern_effectiveness(
    top: usize,
    min_uses: usize,
    memory: &do_memory_core::SelfLearningMemory,
    _config: &Config,
    format: OutputFormat,
) -> anyhow::Result<()> {
    let inventory = enumerate_patterns(memory.get_all_patterns().await?);
    let store_is_empty = inventory.is_empty();
    let result = build_effectiveness_report(inventory, top, min_uses);

    // Custom human formatting
    if format == OutputFormat::Human {
        use colored::*;

        println!("Pattern Effectiveness Rankings");
        println!("==============================");
        println!("Showing top {} patterns (min {} uses)", top, min_uses);
        println!(
            "Eligible patterns analyzed: {}",
            result.total_patterns_analyzed
        );
        println!();

        if result.rankings.is_empty() {
            if store_is_empty {
                // ADR-076: a genuinely empty store keeps the human diagnostics.
                super::print_empty_pattern_diagnostics();
            } else {
                println!("No patterns found matching criteria.");
            }
            return Ok(());
        }

        for ranking in &result.rankings {
            let score_color = match ranking.effectiveness_score {
                s if s >= 0.8 => Color::Green,
                s if s >= 0.6 => Color::Yellow,
                _ => Color::Red,
            };

            println!(
                "{}. {} ({:.2}) - {} uses",
                ranking.rank.to_string().bold(),
                ranking.pattern_id[..8].to_string().dimmed(),
                ranking
                    .effectiveness_score
                    .to_string()
                    .color(score_color)
                    .bold(),
                ranking.use_count
            );
            println!("   {}", ranking.description);
            println!();
        }
    } else {
        result.write(&mut std::io::stdout(), &format)?;
    }

    Ok(())
}

/// Rank an enumerated pattern set by effectiveness.
///
/// `total_patterns_analyzed` counts every pattern that passes `min_uses`
/// *before* the `top` cut; the cut only decides how many rows are listed.
#[must_use]
pub fn build_effectiveness_report(
    patterns: Vec<Pattern>,
    top: usize,
    min_uses: usize,
) -> EffectivenessRankings {
    let mut rows: Vec<(String, f32, usize, String)> = patterns
        .iter()
        .filter(|pattern| pattern.effectiveness().times_applied >= min_uses)
        .map(|pattern| {
            (
                pattern.id().to_string(),
                pattern.effectiveness().effectiveness_score(),
                pattern.effectiveness().times_applied,
                describe(pattern),
            )
        })
        .collect();

    // Effectiveness desc, pattern id asc: equal scores stay stable.
    rows.sort_by(|a, b| cmp_score_desc_id_asc(a.1, &a.0, b.1, &b.0));

    let total_patterns_analyzed = rows.len();
    rows.truncate(top);

    let rankings: Vec<EffectivenessRanking> = rows
        .into_iter()
        .enumerate()
        .map(|(i, (id, score, uses, desc))| EffectivenessRanking {
            rank: i + 1,
            pattern_id: id,
            effectiveness_score: score,
            use_count: uses,
            description: desc,
        })
        .collect();

    EffectivenessRankings {
        rankings,
        total_patterns_analyzed,
    }
}

fn describe(pattern: &Pattern) -> String {
    match pattern {
        Pattern::ToolSequence { tools, .. } => {
            format!("Tool sequence: {}", tools.join(" → "))
        }
        Pattern::DecisionPoint {
            condition, action, ..
        } => {
            format!("Decision: {} → {}", condition, action)
        }
        Pattern::ErrorRecovery { error_type, .. } => {
            format!("Error recovery: {}", error_type)
        }
        Pattern::ContextPattern {
            recommended_approach,
            ..
        } => {
            format!("Context: {}", recommended_approach)
        }
    }
}
