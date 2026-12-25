use super::*;
use do_memory_core::SelfLearningMemory;
use do_memory_mcp::SandboxConfig;
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn test_handle_query_memory_field_truncation() {
    let memory = Arc::new(SelfLearningMemory::new());
    let mut server = MemoryMCPServer::new(SandboxConfig::default(), memory)
        .await
        .unwrap();

    // Verify constant
    assert_eq!(do_memory_mcp::constants::MAX_QUERY_FIELDS, 20);

    let many_fields: Vec<String> = (0..100).map(|i| format!("field_{i}")).collect();
    let args = json!({
        "query": "test",
        "fields": many_fields,
        "limit": 5000
    });
    // Confirm handler runs with large input without panic
    let _ = handle_query_memory(&mut server, Some(args)).await;
}

#[tokio::test]
async fn test_handle_query_memory_with_provenance() {
    let memory = Arc::new(SelfLearningMemory::new());
    let mut server = MemoryMCPServer::new(SandboxConfig::default(), memory)
        .await
        .unwrap();

    let secret = "user password secret query about tokens";
    let args = json!({
        "query": secret,
        "domain": "web-api",
        "limit": 5,
        "with_provenance": true
    });
    let content = handle_query_memory(&mut server, Some(args))
        .await
        .expect("handler should succeed with with_provenance");
    let Content::Text { text } = &content[0];
    let value: serde_json::Value = serde_json::from_str(text).expect("valid json");
    assert!(
        value.get("provenance").is_some(),
        "handler with_provenance must include provenance: {text}"
    );
    assert!(
        !text.contains("password") && !text.contains(secret),
        "handler must not echo raw query into provenance: {text}"
    );
}

/// Seed `rates.len()` distinct tool-sequence patterns that all qualify for the
/// `testing` task type, one per requested success rate (issue #1450).
async fn seed_tool_sequence_patterns(memory: &SelfLearningMemory, rates: &[f32]) {
    let context = do_memory_core::TaskContext {
        domain: "testing".to_string(),
        language: None,
        framework: None,
        complexity: do_memory_core::ComplexityLevel::Moderate,
        tags: vec!["testing".to_string()],
    };
    let episode_id = memory
        .start_episode(
            "seed patterns for analyze_patterns".to_string(),
            context.clone(),
            do_memory_core::TaskType::Testing,
        )
        .await;

    let patterns = rates
        .iter()
        .enumerate()
        .map(|(index, rate)| do_memory_core::Pattern::ToolSequence {
            id: uuid::Uuid::new_v4(),
            tools: vec![format!("seed_tool_{index}")],
            context: context.clone(),
            success_rate: *rate,
            avg_latency: chrono::Duration::milliseconds(1),
            occurrence_count: 1,
            effectiveness: Default::default(),
        })
        .collect();

    memory
        .store_patterns(episode_id, patterns)
        .await
        .expect("seeding patterns must succeed");
}

/// Run the analyze handler and return the parsed response document.
async fn analyze_response(server: &mut MemoryMCPServer, args: serde_json::Value) -> Value {
    let content = handle_analyze_patterns(server, Some(args))
        .await
        .expect("analyze_patterns must succeed");
    let Content::Text { text } = &content[0];
    serde_json::from_str(text).expect("analyze_patterns must return JSON")
}

/// The advertised `limit` bound and the bound the handler enforces are the same
/// constants (issue #1450).
#[tokio::test]
async fn test_handle_analyze_patterns_honors_advertised_limit() {
    use do_memory_mcp::constants::{DEFAULT_ANALYZE_LIMIT, MAX_QUERY_LIMIT, MIN_QUERY_LIMIT};
    use do_memory_mcp::server::shared_tool_schemas::analyze_patterns_schema;

    let schema = analyze_patterns_schema();
    let limit_schema = &schema["properties"]["limit"];
    assert_eq!(limit_schema["minimum"], json!(MIN_QUERY_LIMIT));
    assert_eq!(limit_schema["maximum"], json!(MAX_QUERY_LIMIT));
    assert_eq!(limit_schema["default"], json!(DEFAULT_ANALYZE_LIMIT));

    let memory = Arc::new(SelfLearningMemory::new());
    let seeded = MAX_QUERY_LIMIT + 1;
    seed_tool_sequence_patterns(&memory, &vec![1.0; seeded]).await;
    let mut server = MemoryMCPServer::new(SandboxConfig::default(), memory)
        .await
        .unwrap();

    let inside_range = analyze_response(
        &mut server,
        json!({"task_type": "testing", "min_success_rate": 0.0, "limit": 101}),
    )
    .await;
    assert_eq!(
        inside_range["patterns"]
            .as_array()
            .expect("patterns array")
            .len(),
        101,
        "a limit inside the published range must be honoured"
    );

    let beyond_cap = analyze_response(
        &mut server,
        json!({"task_type": "testing", "min_success_rate": 0.0, "limit": 5000}),
    )
    .await;
    assert_eq!(
        beyond_cap["patterns"]
            .as_array()
            .expect("patterns array")
            .len(),
        MAX_QUERY_LIMIT,
        "a limit beyond the cap must return exactly the cap"
    );

    let omitted = analyze_response(
        &mut server,
        json!({"task_type": "testing", "min_success_rate": 0.0}),
    )
    .await;
    assert_eq!(
        omitted["patterns"]
            .as_array()
            .expect("patterns array")
            .len(),
        DEFAULT_ANALYZE_LIMIT,
        "an omitted limit must fall back to the documented default"
    );
}

/// `fields` reaches the projection engine with the same bounded parsing the
/// query handler uses (issue #1449).
#[tokio::test]
async fn test_handle_analyze_patterns_field_selection() {
    let memory = Arc::new(SelfLearningMemory::new());
    seed_tool_sequence_patterns(&memory, &[1.0, 0.5]).await;
    let mut server = MemoryMCPServer::new(SandboxConfig::default(), memory)
        .await
        .unwrap();

    let selected = analyze_response(
        &mut server,
        json!({
            "task_type": "testing",
            "min_success_rate": 0.0,
            "fields": ["statistics.most_common_tools"]
        }),
    )
    .await;
    assert!(
        selected.get("patterns").is_none(),
        "a nested statistics selection must not return patterns: {selected}"
    );
    let statistics = selected["statistics"]
        .as_object()
        .expect("statistics object");
    assert_eq!(statistics.len(), 1);
    assert!(statistics.contains_key("most_common_tools"));

    let full = analyze_response(
        &mut server,
        json!({"task_type": "testing", "min_success_rate": 0.0}),
    )
    .await;
    assert!(full.get("patterns").is_some());
    assert_eq!(
        full["statistics"].as_object().expect("statistics").len(),
        3,
        "an omitted fields argument must return the full document"
    );

    let empty_selection = analyze_response(
        &mut server,
        json!({"task_type": "testing", "min_success_rate": 0.0, "fields": []}),
    )
    .await;
    assert!(
        empty_selection.get("patterns").is_some(),
        "an empty fields array must stay backward compatible: {empty_selection}"
    );
    assert_eq!(
        empty_selection["statistics"]
            .as_object()
            .expect("statistics")
            .len(),
        3,
        "an empty fields array must return the full statistics block"
    );

    let mut bounded_fields: Vec<Value> = (0..do_memory_mcp::constants::MAX_QUERY_FIELDS)
        .map(|index| json!(format!("dummy_{index}")))
        .collect();
    bounded_fields.push(json!("patterns"));
    let bounded = analyze_response(
        &mut server,
        json!({
            "task_type": "testing",
            "min_success_rate": 0.0,
            "fields": bounded_fields
        }),
    )
    .await;
    assert_eq!(
        bounded,
        json!({}),
        "entries beyond MAX_QUERY_FIELDS must be dropped, as in the query handler"
    );

    let non_string_entries = analyze_response(
        &mut server,
        json!({
            "task_type": "testing",
            "min_success_rate": 0.0,
            "fields": [7, true, "statistics.total_patterns"]
        }),
    )
    .await;
    assert_eq!(
        non_string_entries,
        json!({"statistics": {"total_patterns": 2}}),
        "non-string field entries must be ignored"
    );
}

/// Success rates of the patterns a response actually returned.
fn returned_success_rates(document: &Value) -> Vec<f64> {
    document["patterns"]
        .as_array()
        .expect("patterns array")
        .iter()
        .map(|pattern| {
            pattern["tool_sequence"]["success_rate"]
                .as_f64()
                .expect("tool sequence success rate")
        })
        .collect()
}

fn average(rates: &[f64]) -> f64 {
    rates.iter().sum::<f64>() / rates.len() as f64
}

/// `avg_success_rate` describes the returned patterns instead of echoing the
/// threshold (issue #1452).
#[tokio::test]
async fn test_handle_analyze_patterns_average_success_rate() {
    let memory = Arc::new(SelfLearningMemory::new());
    seed_tool_sequence_patterns(&memory, &[0.8, 1.0, 0.2]).await;
    let mut server = MemoryMCPServer::new(SandboxConfig::default(), memory)
        .await
        .unwrap();

    let above_threshold = analyze_response(
        &mut server,
        json!({"task_type": "testing", "min_success_rate": 0.7}),
    )
    .await;
    assert_eq!(
        returned_success_rates(&above_threshold).len(),
        2,
        "only patterns at or above the threshold qualify"
    );
    let reported = above_threshold["statistics"]["avg_success_rate"]
        .as_f64()
        .expect("avg_success_rate");
    assert!(
        (reported - 0.9).abs() < 1e-5,
        "0.8 and 1.0 must average to 0.9, not the 0.7 threshold: {reported}"
    );
    assert!(
        (reported - average(&returned_success_rates(&above_threshold))).abs() < 1e-5,
        "avg_success_rate must be the mean of the returned patterns"
    );

    let single = analyze_response(
        &mut server,
        json!({"task_type": "testing", "min_success_rate": 0.95}),
    )
    .await;
    assert_eq!(returned_success_rates(&single), vec![1.0]);
    assert_eq!(single["statistics"]["avg_success_rate"], json!(1.0));

    let limited = analyze_response(
        &mut server,
        json!({"task_type": "testing", "min_success_rate": 0.0, "limit": 2}),
    )
    .await;
    let limited_rates = returned_success_rates(&limited);
    assert_eq!(limited_rates.len(), 2, "the limit must truncate the report");
    let limited_avg = limited["statistics"]["avg_success_rate"]
        .as_f64()
        .expect("avg_success_rate");
    assert!(
        (limited_avg - average(&limited_rates)).abs() < 1e-5,
        "a truncated report must average only the returned patterns: {limited_avg} vs {limited_rates:?}"
    );

    let low_rate_memory = Arc::new(SelfLearningMemory::new());
    seed_tool_sequence_patterns(&low_rate_memory, &[0.2]).await;
    let mut low_rate_server = MemoryMCPServer::new(SandboxConfig::default(), low_rate_memory)
        .await
        .unwrap();
    let empty = analyze_response(
        &mut low_rate_server,
        json!({"task_type": "testing", "min_success_rate": 0.9}),
    )
    .await;
    assert_eq!(empty["statistics"]["total_patterns"], json!(0));
    assert_eq!(empty["statistics"]["avg_success_rate"], json!(0.0));
}

#[tokio::test]
async fn test_advanced_analysis_truncation() {
    let memory = Arc::new(SelfLearningMemory::new());
    let mut server = MemoryMCPServer::new(SandboxConfig::default(), memory)
        .await
        .unwrap();
    let mut data = std::collections::HashMap::new();
    for i in 0..20 {
        data.insert(format!("v{i}"), vec![0.0; 2000]);
    }
    let _ = handle_advanced_pattern_analysis(
        &mut server,
        Some(json!({"analysis_type": "statistical", "time_series_data": data})),
    )
    .await;
}

#[tokio::test]
async fn test_advanced_analysis_within_series_limit() {
    let memory = Arc::new(SelfLearningMemory::new());
    let mut server = MemoryMCPServer::new(SandboxConfig::default(), memory)
        .await
        .unwrap();
    let mut data = std::collections::HashMap::new();
    for i in 0..5 {
        data.insert(format!("v{i}"), vec![0.0; 2000]);
    }
    let _ = handle_advanced_pattern_analysis(
        &mut server,
        Some(json!({"analysis_type": "statistical", "time_series_data": data})),
    )
    .await;
}

#[tokio::test]
async fn test_get_metrics_truncation() {
    let memory = Arc::new(SelfLearningMemory::new());
    let mut server = MemoryMCPServer::new(SandboxConfig::default(), memory)
        .await
        .unwrap();
    let _ = handle_get_metrics(&mut server, Some(json!({"metric_type": "a".repeat(200)}))).await;
}

#[tokio::test]
async fn test_get_metrics_short_input() {
    let memory = Arc::new(SelfLearningMemory::new());
    let mut server = MemoryMCPServer::new(SandboxConfig::default(), memory)
        .await
        .unwrap();
    let _ = handle_get_metrics(&mut server, Some(json!({"metric_type": "short"}))).await;
}

#[tokio::test]
async fn test_get_metrics_multibyte_truncation() {
    let memory = Arc::new(SelfLearningMemory::new());
    let mut server = MemoryMCPServer::new(SandboxConfig::default(), memory)
        .await
        .unwrap();
    let long_unicode = "あ".repeat(200);
    let _ = handle_get_metrics(&mut server, Some(json!({"metric_type": long_unicode}))).await;
}

#[tokio::test]
async fn test_relationship_handlers_rate_limit_by_process_identity() -> anyhow::Result<()> {
    use do_memory_mcp::server::rate_limiter::OperationType;

    let memory = Arc::new(SelfLearningMemory::new());
    let mut server = MemoryMCPServer::new(SandboxConfig::default(), memory).await?;
    assert!(
        server.rate_limiter().is_enabled(),
        "this test requires rate limiting to be enabled"
    );

    // Saturate the process-scoped write bucket
    let identity = server.rate_limit_identity();
    let burst = server.rate_limiter().config.write_burst_size.max(1);
    for _ in 0..burst {
        server.check_rate_limit(&identity, OperationType::Write);
    }

    // #1084: the caller-supplied `client_id` must not select the bucket, so the
    // saturated process bucket still rejects the relationship write.
    let error = handle_add_episode_relationship(&mut server, Some(json!({"client_id": "rotated"})))
        .await
        .expect_err("a saturated write bucket must reject the relationship write");
    assert!(
        error.to_string().contains("Rate limit exceeded"),
        "unexpected error: {error}"
    );
    Ok(())
}
