//! Tests for inventory-based `pattern list` / `pattern effectiveness` (issue #1430).
//!
//! Both commands used to start from
//! `retrieve_relevant_patterns(&TaskContext::default(), 1000)`, which ranks,
//! deduplicates, truncates to 1_000 **and records a retrieval for every row it
//! returns** (`memory-core/src/memory/retrieval/patterns.rs`). The tests below
//! pin the replacement contract: enumerate the whole store first, filter, order
//! deterministically, and only then cut with `--limit` / `--top`.
//!
//! Declared from `core/mod.rs` as `#[cfg(test)] mod inspection_tests;` so the
//! command sources stay within the 500-LOC gate.

use super::effectiveness::{build_effectiveness_report, pattern_effectiveness};
use super::inventory::enumerate_patterns;
use super::list::{build_pattern_list, list_patterns};
use super::types::PatternType;
use crate::config::Config;
use crate::output::OutputFormat;
use do_memory_core::patterns::{Pattern, PatternEffectiveness};
use do_memory_core::types::TaskContext;
use do_memory_core::{MemoryConfig, SelfLearningMemory, TaskType};
use uuid::Uuid;

/// Filler count above the old 1_000-row retrieval cap.
const FILLERS: usize = 1_200;

fn test_memory() -> SelfLearningMemory {
    SelfLearningMemory::with_config(MemoryConfig {
        enable_summarization: false,
        enable_embeddings: false,
        ..Default::default()
    })
}

async fn memory_with(patterns: Vec<Pattern>) -> SelfLearningMemory {
    let memory = test_memory();
    let episode_id = memory
        .start_episode(
            "seed patterns for inspection".to_string(),
            TaskContext::default(),
            TaskType::Testing,
        )
        .await;
    memory
        .store_patterns(episode_id, patterns)
        .await
        .expect("store patterns");
    memory
}

fn effectiveness_for(
    times_applied: usize,
    successes: usize,
    reward_delta: f32,
) -> PatternEffectiveness {
    let mut effectiveness = PatternEffectiveness::new();
    effectiveness.times_applied = times_applied;
    effectiveness.success_when_applied = successes;
    effectiveness.failure_when_applied = times_applied - successes;
    effectiveness.avg_reward_delta = reward_delta;
    effectiveness
}

/// A `ContextPattern` carries no `TaskContext`, so it scores poorly in the
/// ranking used by the old path — exactly the shape that fell below the cutoff.
fn context_pattern(
    id: Uuid,
    label: &str,
    success_rate: f32,
    effectiveness: PatternEffectiveness,
) -> Pattern {
    Pattern::ContextPattern {
        id,
        context_features: vec!["domain:testing".to_string()],
        recommended_approach: label.to_string(),
        evidence: vec![],
        success_rate,
        effectiveness,
    }
}

fn tool_sequence(id: Uuid, tool: &str, effectiveness: PatternEffectiveness) -> Pattern {
    Pattern::ToolSequence {
        id,
        tools: vec![tool.to_string()],
        context: TaskContext::default(),
        success_rate: 1.0,
        avg_latency: chrono::Duration::milliseconds(1),
        occurrence_count: 10,
        effectiveness,
    }
}

fn ids(patterns: &[Pattern]) -> Vec<String> {
    patterns.iter().map(|p| p.id().to_string()).collect()
}

/// (id, times_retrieved, times_applied, success_when_applied) per pattern.
async fn counter_snapshot(memory: &SelfLearningMemory) -> Vec<(String, usize, usize, usize)> {
    let mut snapshot: Vec<_> = memory
        .get_all_patterns()
        .await
        .expect("inventory")
        .iter()
        .map(|pattern| {
            let data = pattern.effectiveness();
            (
                pattern.id().to_string(),
                data.times_retrieved,
                data.times_applied,
                data.success_when_applied,
            )
        })
        .collect();
    snapshot.sort();
    snapshot
}

/// Acceptance #1: the only type match and the only pattern above `--min-uses`
/// is found even though it ranks below the old 1_000-row cutoff.
#[tokio::test]
async fn inspection_finds_the_pattern_beyond_the_old_retrieval_cutoff() {
    let target_id = Uuid::from_u128(0xdead_beef);

    let mut seeded: Vec<Pattern> = (0..FILLERS)
        .map(|i| {
            tool_sequence(
                Uuid::from_u128(i as u128 + 1),
                &format!("tool-{i}"),
                effectiveness_for(4, 4, 0.5),
            )
        })
        .collect();
    seeded.push(context_pattern(
        target_id,
        "the only context pattern",
        0.0,
        effectiveness_for(5, 0, 0.0),
    ));

    let memory = memory_with(seeded).await;
    let inventory = enumerate_patterns(memory.get_all_patterns().await.expect("inventory"));
    assert_eq!(
        inventory.len(),
        FILLERS + 1,
        "the inventory API must enumerate every stored pattern"
    );

    // `pattern list --pattern-type context_pattern`: the single match survives.
    let by_type = build_pattern_list(
        inventory.clone(),
        0.0,
        Some(PatternType::ContextPattern),
        20,
    );
    assert_eq!(by_type.total_count, 1);
    assert_eq!(by_type.patterns[0].pattern_id, target_id.to_string());

    // `pattern effectiveness --min-uses 5`: the single eligible pattern survives.
    let ranked = build_effectiveness_report(inventory.clone(), 10, 5);
    assert_eq!(
        ranked.total_patterns_analyzed, 1,
        "only the target has at least 5 uses"
    );
    assert_eq!(ranked.rankings[0].pattern_id, target_id.to_string());

    // Reproduce the pre-fix source: rank against a default context and cut to
    // 1_000 *before* filtering. The target ranks last and is therefore lost.
    let legacy = memory
        .retrieve_relevant_patterns(&TaskContext::default(), 1000)
        .await;
    assert_eq!(legacy.len(), 1000, "the old source truncated to 1_000");
    assert!(
        !legacy.iter().any(|pattern| pattern.id() == target_id),
        "the target must sit below the old cutoff for this test to be meaningful"
    );
}

/// Acceptance #3: totals count eligible patterns before `--limit` / `--top`,
/// which only truncate the printed rows.
#[tokio::test]
async fn totals_count_eligible_patterns_before_the_cut() {
    let seeded: Vec<Pattern> = (0..5)
        .map(|i| {
            tool_sequence(
                Uuid::from_u128(i + 1),
                &format!("tool-{i}"),
                effectiveness_for(3, 3, 0.0),
            )
        })
        .collect();
    let memory = memory_with(seeded).await;
    let inventory = enumerate_patterns(memory.get_all_patterns().await.expect("inventory"));

    let listed = build_pattern_list(inventory.clone(), 0.0, None, 2);
    assert_eq!(listed.total_count, 5, "total_count precedes --limit");
    assert_eq!(listed.patterns.len(), 2, "--limit only truncates");

    let ranked = build_effectiveness_report(inventory, 2, 1);
    assert_eq!(
        ranked.total_patterns_analyzed, 5,
        "total_patterns_analyzed precedes --top"
    );
    assert_eq!(ranked.rankings.len(), 2, "--top only truncates");
    assert_eq!(
        ranked.rankings.iter().map(|r| r.rank).collect::<Vec<_>>(),
        vec![1, 2]
    );
}

/// Acceptance #2: equal scores are ordered by id, so order and totals are
/// stable across runs and independent of the backend's map order.
#[tokio::test]
async fn equal_scores_order_by_id_across_runs() {
    let ids_in_creation_order = [
        Uuid::from_u128(0x300),
        Uuid::from_u128(0x100),
        Uuid::from_u128(0x200),
    ];
    let seeded: Vec<Pattern> = ids_in_creation_order
        .iter()
        .map(|id| context_pattern(*id, "same shape", 1.0, effectiveness_for(2, 2, 0.0)))
        .collect();
    let memory = memory_with(seeded).await;

    let inventory = enumerate_patterns(memory.get_all_patterns().await.expect("inventory"));
    let mut reversed = inventory.clone();
    reversed.reverse();

    let forward_list = build_pattern_list(inventory.clone(), 0.0, None, 10);
    let backward_list = build_pattern_list(reversed.clone(), 0.0, None, 10);
    let forward_ids: Vec<String> = forward_list
        .patterns
        .iter()
        .map(|p| p.pattern_id.clone())
        .collect();
    let backward_ids: Vec<String> = backward_list
        .patterns
        .iter()
        .map(|p| p.pattern_id.clone())
        .collect();

    let mut expected: Vec<String> = ids_in_creation_order
        .iter()
        .map(ToString::to_string)
        .collect();
    expected.sort();

    assert_eq!(
        forward_ids, backward_ids,
        "order must not depend on input order"
    );
    assert_eq!(forward_ids, expected, "equal confidence ties break by id");

    let forward_ranked = build_effectiveness_report(inventory, 10, 1);
    let backward_ranked = build_effectiveness_report(reversed, 10, 1);
    let forward_ranked_ids: Vec<String> = forward_ranked
        .rankings
        .iter()
        .map(|r| r.pattern_id.clone())
        .collect();
    let backward_ranked_ids: Vec<String> = backward_ranked
        .rankings
        .iter()
        .map(|r| r.pattern_id.clone())
        .collect();
    assert_eq!(
        forward_ranked_ids, backward_ranked_ids,
        "rankings must be stable across runs"
    );
    assert_eq!(
        forward_ranked_ids, expected,
        "equal effectiveness ties break by id"
    );
    assert_eq!(forward_ranked.total_patterns_analyzed, 3);
}

/// Acceptance #4: neither inspection command records a retrieval, so the
/// effectiveness data they report cannot be changed by inspecting it.
#[tokio::test]
async fn inspection_commands_leave_retrieval_counters_untouched() {
    let seeded: Vec<Pattern> = (0..3)
        .map(|i| {
            tool_sequence(
                Uuid::from_u128(i + 1),
                &format!("tool-{i}"),
                effectiveness_for(2, 2, 0.0),
            )
        })
        .collect();
    let memory = memory_with(seeded).await;

    let before = counter_snapshot(&memory).await;
    assert!(
        before.iter().all(|(_, retrieved, _, _)| *retrieved == 0),
        "seeded patterns start with zero retrievals"
    );

    list_patterns(
        0.0,
        None,
        20,
        &memory,
        &Config::default(),
        OutputFormat::Json,
    )
    .await
    .expect("pattern list");
    pattern_effectiveness(10, 0, &memory, &Config::default(), OutputFormat::Json)
        .await
        .expect("pattern effectiveness");

    assert_eq!(
        before,
        counter_snapshot(&memory).await,
        "inspection must not record retrievals (#1430)"
    );
}

/// Acceptance #5: a genuinely empty store reports an empty result, and both
/// commands still succeed (ADR-076 human diagnostics are printed in human mode
/// and pinned by `empty_diagnostics` tests).
#[tokio::test]
async fn empty_store_reports_empty_result() {
    let memory = test_memory();

    let listed = build_pattern_list(Vec::new(), 0.0, None, 20);
    assert_eq!(listed.total_count, 0);
    assert!(listed.patterns.is_empty());

    let ranked = build_effectiveness_report(Vec::new(), 10, 1);
    assert_eq!(ranked.total_patterns_analyzed, 0);
    assert!(ranked.rankings.is_empty());

    // `pattern list` at `limit: 0` still clamps to one row of an empty set.
    assert_eq!(
        build_pattern_list(Vec::new(), 0.0, None, 0).patterns.len(),
        0
    );

    list_patterns(
        0.0,
        None,
        20,
        &memory,
        &Config::default(),
        OutputFormat::Human,
    )
    .await
    .expect("pattern list on an empty store");
    pattern_effectiveness(10, 1, &memory, &Config::default(), OutputFormat::Human)
        .await
        .expect("pattern effectiveness on an empty store");

    assert!(
        counter_snapshot(&memory).await.is_empty(),
        "inspection must not create patterns or counters"
    );
}

/// The inventory is the same set the `--pattern-type` and `--min-uses` filters
/// used to see only partially: no pattern is dropped before filtering.
#[tokio::test]
async fn enumeration_keeps_every_pattern_before_filtering() {
    let seeded: Vec<Pattern> = (0..FILLERS)
        .map(|i| {
            context_pattern(
                Uuid::from_u128(i as u128 + 1),
                &format!("context-{i}"),
                0.5,
                effectiveness_for(1, 1, 0.0),
            )
        })
        .collect();
    let memory = memory_with(seeded).await;

    let inventory = enumerate_patterns(memory.get_all_patterns().await.expect("inventory"));
    assert_eq!(ids(&inventory).len(), FILLERS);
    assert_eq!(
        inventory
            .iter()
            .filter(|pattern| pattern.effectiveness().times_applied >= 1)
            .count(),
        FILLERS,
        "min_uses filtering happens over the full enumerated set"
    );
}
