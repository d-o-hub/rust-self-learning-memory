//! Tests for the feedback command handlers.
//!
//! Declared from `core.rs` as `#[cfg(test)] mod tests;` so the handler file stays
//! within the 500-LOC gate.

use super::*;

fn memory_only_receipt() -> PersistenceReceipt {
    PersistenceReceipt::MemoryOnly {
        session_id: Uuid::new_v4(),
        episode_id: Uuid::new_v4(),
    }
}

fn persistence_failed_receipt() -> PersistenceReceipt {
    PersistenceReceipt::PersistenceFailed {
        session_id: Uuid::new_v4(),
        episode_id: Uuid::new_v4(),
        failed_backends: vec!["turso".to_string(), "redb".to_string()],
    }
}

#[test]
fn record_session_result_success_maps_to_receipt_durability() {
    for receipt in [memory_only_receipt(), persistence_failed_receipt()] {
        let result = RecordSessionResult {
            success: receipt.is_durable(),
            session_id: receipt.session_id().to_string(),
            episode_id: receipt.episode_id().to_string(),
            patterns_recommended: 2,
            playbooks_recommended: 1,
            receipt: receipt.clone(),
        };
        assert_eq!(result.success, result.receipt.is_durable());
        assert!(
            !result.success,
            "non-durable receipt must yield success=false"
        );
    }
}

#[test]
fn record_feedback_result_success_maps_to_receipt_durability() {
    for receipt in [memory_only_receipt(), persistence_failed_receipt()] {
        let result = RecordFeedbackResult {
            success: receipt.is_durable(),
            session_id: receipt.session_id().to_string(),
            patterns_applied: 1,
            episodes_consulted: 0,
            receipt: receipt.clone(),
        };
        assert_eq!(result.success, result.receipt.is_durable());
        assert!(
            !result.success,
            "non-durable receipt must yield success=false"
        );
    }
}

#[test]
fn record_session_human_output_renders_memory_only_durability_line() {
    let receipt = memory_only_receipt();
    let result = RecordSessionResult {
        success: receipt.is_durable(),
        session_id: receipt.session_id().to_string(),
        episode_id: receipt.episode_id().to_string(),
        patterns_recommended: 2,
        playbooks_recommended: 1,
        receipt: receipt.clone(),
    };
    let mut buf = Vec::new();
    result.write_human(&mut buf).unwrap();
    let out = String::from_utf8(buf).unwrap();
    assert!(out.contains(&format!(
        "Recorded recommendation session: {}",
        result.session_id
    )));
    assert!(out.contains("⚠️ Durability: Memory-only (process-local, will be lost on restart)"));
}

#[test]
fn record_feedback_human_output_renders_persistence_failed_durability_line() {
    let receipt = persistence_failed_receipt();
    let result = RecordFeedbackResult {
        success: receipt.is_durable(),
        session_id: receipt.session_id().to_string(),
        patterns_applied: 1,
        episodes_consulted: 0,
        receipt: receipt.clone(),
    };
    let mut buf = Vec::new();
    result.write_human(&mut buf).unwrap();
    let out = String::from_utf8(buf).unwrap();
    assert!(out.contains(&format!(
        "Recorded feedback for session: {}",
        result.session_id
    )));
    assert!(out.contains("❌ Durability: Persistence Failed (failed backends: turso, redb)"));
}

#[test]
fn record_session_result_serializes_receipt_field() {
    let receipt = memory_only_receipt();
    let result = RecordSessionResult {
        success: receipt.is_durable(),
        session_id: receipt.session_id().to_string(),
        episode_id: receipt.episode_id().to_string(),
        patterns_recommended: 0,
        playbooks_recommended: 0,
        receipt: receipt.clone(),
    };
    let json = serde_json::to_value(&result).unwrap();
    assert_eq!(json["success"], serde_json::Value::Bool(false));
    assert_eq!(json["receipt"]["state"], "memory_only");
    assert_eq!(
        json["receipt"]["session_id"],
        serde_json::Value::String(receipt.session_id().to_string())
    );
    assert_eq!(
        json["receipt"]["episode_id"],
        serde_json::Value::String(receipt.episode_id().to_string())
    );
}

#[test]
fn record_feedback_result_serializes_receipt_field() {
    let receipt = persistence_failed_receipt();
    let result = RecordFeedbackResult {
        success: receipt.is_durable(),
        session_id: receipt.session_id().to_string(),
        patterns_applied: 1,
        episodes_consulted: 0,
        receipt: receipt.clone(),
    };
    let json = serde_json::to_value(&result).unwrap();
    assert_eq!(json["success"], serde_json::Value::Bool(false));
    assert_eq!(json["receipt"]["state"], "persistence_failed");
    let failed_backends = json["receipt"]["failed_backends"]
        .as_array()
        .map(|v| v.iter().filter_map(|b| b.as_str()).collect::<Vec<_>>())
        .unwrap_or_default();
    assert_eq!(failed_backends, vec!["turso", "redb"]);
}

// ── UUID validation (issue #1433) ─────────────────────────────────────

#[test]
fn parse_uuid_list_names_the_option_and_entry_position() {
    let err = parse_uuid_list("--playbooks", &["not-a-uuid".to_string()])
        .expect_err("a malformed id must fail");
    let text = err.to_string();
    assert!(text.contains("Invalid --playbooks entry #1"), "got: {text}");
    assert!(text.contains("10 character(s)"), "got: {text}");
    assert!(
        !text.contains("not-a-uuid"),
        "the raw value must not be echoed: {text}"
    );
}

#[test]
fn parse_uuid_list_keeps_every_valid_id_and_trims_whitespace() {
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let parsed = parse_uuid_list("--consulted", &[format!(" {first}"), format!("{second} ")])
        .expect("valid ids parse");
    assert_eq!(parsed, vec![first, second]);
}

#[test]
fn parse_uuid_list_rejects_a_mixed_list_instead_of_dropping_the_bad_id() {
    let good = Uuid::new_v4();
    let err = parse_uuid_list("--playbooks", &[good.to_string(), "bad".to_string()])
        .expect_err("one bad id fails the whole list");
    assert!(err.to_string().contains("entry #2"), "got: {err}");
}

#[tokio::test]
async fn invalid_playbooks_persist_no_recommendation_session() {
    let memory = SelfLearningMemory::new();

    let err = record_session(
        Uuid::new_v4().to_string(),
        vec![],
        vec!["bad".to_string()],
        &memory,
        OutputFormat::Human,
        false,
    )
    .await
    .expect_err("an invalid playbook id must fail");

    assert!(err.to_string().contains("--playbooks"), "got: {err}");
    assert_eq!(
        memory.get_recommendation_stats().await.total_sessions,
        0,
        "a rejected list must not create a session"
    );
}

#[tokio::test]
async fn invalid_playbooks_fail_the_dry_run_preview_too() {
    let memory = SelfLearningMemory::new();

    let err = record_session(
        Uuid::new_v4().to_string(),
        vec![],
        vec![Uuid::new_v4().to_string(), "bad".to_string()],
        &memory,
        OutputFormat::Human,
        true,
    )
    .await
    .expect_err("the preview validates every id");

    assert!(err.to_string().contains("entry #2"), "got: {err}");
    assert_eq!(memory.get_recommendation_stats().await.total_sessions, 0);
}

#[tokio::test]
async fn valid_playbooks_still_preview_and_persist() {
    let memory = SelfLearningMemory::new();
    let episode = Uuid::new_v4().to_string();
    let playbooks = vec![Uuid::new_v4().to_string(), Uuid::new_v4().to_string()];

    record_session(
        episode.clone(),
        vec![],
        playbooks.clone(),
        &memory,
        OutputFormat::Human,
        true,
    )
    .await
    .expect("a valid preview succeeds");
    assert_eq!(
        memory.get_recommendation_stats().await.total_sessions,
        0,
        "a preview persists nothing"
    );

    record_session(
        episode,
        vec![],
        playbooks,
        &memory,
        OutputFormat::Human,
        false,
    )
    .await
    .expect("a valid record succeeds");
}

#[tokio::test]
async fn invalid_consulted_ids_persist_no_feedback() {
    let memory = SelfLearningMemory::new();

    let err = record_feedback(
        "not-a-session".to_string(),
        vec![],
        vec![Uuid::new_v4().to_string(), "bad".to_string()],
        "success".to_string(),
        "done".to_string(),
        None,
        &memory,
        OutputFormat::Human,
        false,
    )
    .await
    .expect_err("an invalid session or consulted id must fail");

    assert!(err.to_string().contains("session"), "got: {err}");
    assert_eq!(
        memory.get_recommendation_stats().await.total_feedback,
        0,
        "a rejected list must not record feedback"
    );
}

#[tokio::test]
async fn valid_consulted_ids_preview_then_record_feedback() {
    let memory = SelfLearningMemory::new();
    // Feedback must reference a resolved session, so register one directly.
    let session_id = Uuid::new_v4();
    memory
        .record_recommendation_session_checked(RecommendationSession {
            session_id,
            episode_id: Uuid::new_v4(),
            timestamp: chrono::Utc::now(),
            recommended_pattern_ids: vec![],
            recommended_playbook_ids: vec![],
        })
        .await;

    let consulted = vec![Uuid::new_v4().to_string(), Uuid::new_v4().to_string()];

    record_feedback(
        session_id.to_string(),
        vec![],
        consulted.clone(),
        "success".to_string(),
        "done".to_string(),
        Some(0.9),
        &memory,
        OutputFormat::Human,
        true,
    )
    .await
    .expect("a valid preview succeeds");
    assert_eq!(
        memory.get_recommendation_stats().await.total_feedback,
        0,
        "a preview records nothing"
    );

    record_feedback(
        session_id.to_string(),
        vec![],
        consulted,
        "success".to_string(),
        "done".to_string(),
        Some(0.9),
        &memory,
        OutputFormat::Human,
        false,
    )
    .await
    .expect("a valid record succeeds");
    assert_eq!(memory.get_recommendation_stats().await.total_feedback, 1);
}
