//! Unit tests for the `server_impl` protocol types.
//!
//! Split from `types.rs` to keep the source file under the 500-line ceiling.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;

#[test]
fn completion_ref_rejects_malformed_references() {
    for (label, value, expected) in [
        ("array", serde_json::json!([]), "must be a JSON object"),
        (
            "prompt without name",
            serde_json::json!({"type": "ref/prompt"}),
            "missing required field `name`",
        ),
        (
            "resource without uri",
            serde_json::json!({"type": "ref/resource"}),
            "missing required field `uri`",
        ),
        (
            "unknown type",
            serde_json::json!({"type": "ref/tool"}),
            "unsupported reference type",
        ),
        (
            "legacy prompt without name",
            serde_json::json!({"ref/prompt": {}}),
            "missing required field `name`",
        ),
        (
            "legacy resource without uri",
            serde_json::json!({"ref/resource": {}}),
            "missing required field `uri`",
        ),
        (
            "no discriminator",
            serde_json::json!({"name": "query_memory"}),
            "must carry a `type` field",
        ),
    ] {
        let error = serde_json::from_value::<CompletionRef>(value.clone())
            .expect_err(&format!("{label} must be rejected"));
        assert!(error.to_string().contains(expected), "{label}: {error}");
    }
}

#[test]
fn call_tool_result_error_marks_the_result_as_failed() {
    let result = CallToolResult::error(vec![Content::Text {
        text: "boom".to_string(),
    }]);
    assert_eq!(result.is_error, Some(true));
    assert_eq!(result.content.len(), 1);
}

#[test]
fn test_rate_limit_env_config_bounds_identities() {
    let config = RateLimitEnvConfig::default();
    assert!(config.enabled);
    assert!(config.max_identities > 0);
    assert!(config.read_burst > 0);
    assert!(config.write_burst > 0);

    // A zero/garbage override must never disable bucket bounding entirely
    assert!(RateLimitEnvConfig::from_env().max_identities > 0);
}
