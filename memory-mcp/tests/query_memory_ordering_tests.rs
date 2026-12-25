//! `query_memory` candidate-pool, matching and ordering contract (issue #1453).
//!
//! The handler used to pass the requested page size straight into retrieval,
//! so text matching and the requested sort only ever reordered (or emptied)
//! the provider's top-N. These tests pin the fixed contract: the candidate set
//! is independent of the page size, strict matching and the requested stable
//! sort apply to that set, and the limit truncates last.
#![allow(missing_docs)]
#![allow(clippy::expect_used)]

use do_memory_core::{
    ComplexityLevel, MemoryConfig, SelfLearningMemory, TaskContext, TaskOutcome, TaskType,
};
use do_memory_mcp::types::SandboxConfig;
use do_memory_mcp::{MemoryMCPServer, QueryMemoryRequest};
use serde_json::Value;
use std::sync::Arc;
use uuid::Uuid;

const OLDER: &str = "fix the flaky login test timeout";
const NEWER: &str = "document the flaky login test approach";
const NON_MATCHING: &str = "flaky login: test suite stability";
const MATCHING_QUERY: &str = "flaky login test";
const BROADER_QUERY: &str = "flaky login";

fn context(tags: &[&str]) -> TaskContext {
    TaskContext {
        domain: "web-api".to_string(),
        language: None,
        framework: None,
        complexity: ComplexityLevel::Moderate,
        tags: tags.iter().map(|tag| (*tag).to_string()).collect(),
    }
}

/// Keyword retrieval without spatiotemporal clustering or MMR: the provider
/// order is then a deterministic relevance ranking, which is what these tests
/// need to place a candidate above or below another.
fn memory() -> Arc<SelfLearningMemory> {
    Arc::new(SelfLearningMemory::with_config(MemoryConfig {
        quality_threshold: 0.0,
        batch_config: None,
        enable_spatiotemporal_indexing: false,
        enable_diversity_maximization: false,
        ..Default::default()
    }))
}

async fn server(memory: Arc<SelfLearningMemory>) -> MemoryMCPServer {
    MemoryMCPServer::new(SandboxConfig::default(), memory)
        .await
        .expect("Failed to create MCP server")
}

async fn complete(memory: &SelfLearningMemory, episode_id: Uuid, outcome: TaskOutcome) {
    memory
        .complete_episode(episode_id, outcome)
        .await
        .expect("episode completion must succeed");
}

fn success() -> TaskOutcome {
    TaskOutcome::Success {
        verdict: "fixed".to_string(),
        artifacts: vec![],
    }
}

fn partial() -> TaskOutcome {
    TaskOutcome::PartialSuccess {
        verdict: "documented".to_string(),
        completed: vec!["notes".to_string()],
        failed: vec![],
    }
}

async fn query(server: &MemoryMCPServer, query_text: &str, sort: &str, limit: usize) -> Value {
    server
        .query_memory(
            query_text.to_string(),
            "web-api".to_string(),
            Some("testing".to_string()),
            limit,
            sort.to_string(),
            None,
        )
        .await
        .expect("query_memory must succeed")
}

fn descriptions(page: &Value) -> Vec<String> {
    page["episodes"]
        .as_array()
        .expect("episodes array")
        .iter()
        .map(|episode| {
            episode["task_description"]
                .as_str()
                .expect("task description")
                .to_string()
        })
        .collect()
}

/// Two matching episodes in reverse relevance and time order: the older one
/// carries the matching tag and a successful outcome (so retrieval ranks it
/// first), the newer one is a partial success with a longer duration.
async fn reversed_fixture() -> (MemoryMCPServer, String, String) {
    let memory = memory();
    let older_id = memory
        .start_episode(OLDER.to_string(), context(&["testing"]), TaskType::Testing)
        .await;
    complete(&memory, older_id, success()).await;

    let newer_id = memory
        .start_episode(NEWER.to_string(), context(&[]), TaskType::Testing)
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    complete(&memory, newer_id, partial()).await;

    (server(memory).await, OLDER.to_string(), NEWER.to_string())
}

/// `limit: 1` returns the first entry of the same query with `limit: 2`, and
/// that entry is the correct episode for the requested sort.
#[tokio::test]
async fn query_memory_orders_the_candidate_set_before_truncating() {
    let (server, older, newer) = reversed_fixture().await;

    let cases = [
        ("oldest", older.as_str()),
        ("newest", newer.as_str()),
        ("duration", newer.as_str()),
        ("success", older.as_str()),
    ];

    for (sort, expected) in cases {
        let single = descriptions(&query(&server, MATCHING_QUERY, sort, 1).await);
        assert_eq!(
            single,
            vec![expected.to_string()],
            "sort '{sort}' limit 1 must return the {sort} match, not the top-ranked one"
        );

        let page = descriptions(&query(&server, MATCHING_QUERY, sort, 2).await);
        assert_eq!(
            page.first().map(String::as_str),
            Some(expected),
            "sort '{sort}' limit 1 must equal the first entry of limit 2, got {page:?}"
        );
    }
}

/// A first-ranked candidate that does not literally contain the query is
/// skipped instead of emptying the page (issue #1453).
#[tokio::test]
async fn query_memory_skips_non_matching_top_candidate() {
    let memory = memory();
    let matching_id = memory
        .start_episode(OLDER.to_string(), context(&[]), TaskType::Testing)
        .await;
    complete(
        &memory,
        matching_id,
        TaskOutcome::Failure {
            reason: "timed out".to_string(),
            error_details: None,
        },
    )
    .await;

    let non_matching_id = memory
        .start_episode(
            NON_MATCHING.to_string(),
            context(&["testing"]),
            TaskType::Testing,
        )
        .await;
    complete(&memory, non_matching_id, success()).await;

    let server = server(memory).await;

    // The trap holds: on a query both episodes contain, the non-matching
    // episode is the top-ranked one.
    let ranked = descriptions(&query(&server, BROADER_QUERY, "relevance", 1).await);
    assert_eq!(
        ranked,
        vec![NON_MATCHING.to_string()],
        "fixture must rank the non-matching episode first"
    );

    let matched = descriptions(&query(&server, MATCHING_QUERY, "relevance", 1).await);
    assert_eq!(
        matched,
        vec![OLDER.to_string()],
        "the next literal match must be returned instead of an empty page"
    );
}

/// A query with no literal match returns an empty page, never the unfiltered
/// top-N.
#[tokio::test]
async fn query_memory_returns_empty_for_unmatched_query() {
    let (server, _, _) = reversed_fixture().await;

    let page = query(&server, "quantum chromodynamics", "relevance", 5).await;
    assert!(
        descriptions(&page).is_empty(),
        "an unmatched query must return no episodes: {page}"
    );
    assert_eq!(page["insights"]["total_episodes"], serde_json::json!(0));
}

/// The provenance and non-provenance paths return identical episodes, and the
/// provenance envelope stays redacted (issue #1453).
#[tokio::test]
async fn query_memory_provenance_matches_plain_path() {
    let (server, _, _) = reversed_fixture().await;

    let plain = query(&server, MATCHING_QUERY, "oldest", 1).await;
    let provenanced = server
        .query_memory_with_options(QueryMemoryRequest {
            query: MATCHING_QUERY.to_string(),
            domain: "web-api".to_string(),
            task_type: Some("testing".to_string()),
            limit: 1,
            sort: "oldest".to_string(),
            fields: None,
            with_provenance: true,
        })
        .await
        .expect("provenanced query must succeed");

    assert_eq!(
        descriptions(&provenanced),
        descriptions(&plain),
        "provenance must not change the returned episodes"
    );

    let provenance = &provenanced["provenance"];
    for key in ["fingerprint", "cache_hit", "index_generation"] {
        assert!(
            provenance.get(key).is_some(),
            "provenance must report '{key}': {provenance}"
        );
    }
    let rendered = provenance.to_string();
    assert!(
        !rendered.contains(MATCHING_QUERY),
        "provenance must never embed the raw query: {rendered}"
    );
}
