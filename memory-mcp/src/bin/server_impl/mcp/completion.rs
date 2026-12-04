//! # Completion Handlers (MCP 2025-11-25)
//!
//! Completion handler for the completion/complete request type.
//!
//! The server does not advertise the standard `completions` capability (issue
//! #1335): the only suggestion sets it can produce are tool-specific domains,
//! and there are no discoverable standard targets (`prompts/list`,
//! `resources/templates`). The handler below still decodes the versioned
//! reference shapes and always serializes the schema-required `values` array,
//! so requests that do arrive are answered with well-formed payloads.

use do_memory_mcp::jsonrpc::{JsonRpcError, JsonRpcRequest, JsonRpcResponse};
use serde_json::json;
use tracing::{error, info};

use super::super::types::{CompletionParams, CompletionRef, CompletionResult, CompletionValues};

/// Domain suggestions for the `query_memory` tool argument `domain`.
const QUERY_MEMORY_DOMAINS: &[&str] = &[
    "web-api",
    "data-processing",
    "code-generation",
    "debugging",
    "refactoring",
    "testing",
    "analysis",
    "documentation",
    "infrastructure",
    "security",
];

/// Task-type suggestions for the `analyze_patterns` tool argument `task_type`.
const ANALYZE_PATTERNS_TASK_TYPES: &[&str] = &[
    "code_generation",
    "debugging",
    "refactoring",
    "testing",
    "analysis",
    "documentation",
];

/// Analysis-type suggestions for the `advanced_pattern_analysis` tool argument
/// `analysis_type`.
const ADVANCED_PATTERN_ANALYSIS_TYPES: &[&str] = &["statistical", "predictive", "comprehensive"];

/// Handle completion/complete request (MCP 2025-11-25)
pub async fn handle_completion_complete(request: JsonRpcRequest) -> Option<JsonRpcResponse> {
    // Notifications must not produce a response
    request.id.as_ref()?;
    info!("Handling completion/complete request");

    let params: CompletionParams = match request.params {
        Some(params) => match serde_json::from_value(params) {
            Ok(p) => p,
            Err(e) => {
                return Some(invalid_params(
                    request.id,
                    &format!("Invalid completion reference: {e}"),
                ));
            }
        },
        None => return Some(invalid_params(request.id, "Missing params")),
    };

    let completions = match generate_completions(&params) {
        Ok(values) => values,
        Err(message) => return Some(invalid_params(request.id, &message)),
    };

    let result = CompletionResult {
        completion: completions,
    };

    match serde_json::to_value(result) {
        Ok(value) => Some(JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id: request.id,
            result: Some(value),
            error: None,
        }),
        Err(e) => {
            error!("Failed to serialize completion response: {}", e);
            Some(JsonRpcResponse {
                jsonrpc: "2.0".to_string(),
                id: request.id,
                result: None,
                error: Some(JsonRpcError {
                    code: -32603,
                    message: "Internal error".to_string(),
                    data: Some(json!({"details": format!("Response serialization failed: {}", e)})),
                }),
            })
        }
    }
}

/// Build the documented `-32602` Invalid params response for invalid or
/// unsupported completion targets.
fn invalid_params(id: Option<serde_json::Value>, details: &str) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0".to_string(),
        id,
        result: None,
        error: Some(JsonRpcError {
            code: -32602,
            message: "Invalid params".to_string(),
            data: Some(json!({"details": details})),
        }),
    }
}

/// Generate completions based on reference type and argument value.
///
/// Only prompt references naming a supported suggestion target are served.
/// Every other target — unknown prompt names and all resource references — is
/// invalid/unsupported and yields the documented protocol error behavior.
fn generate_completions(params: &CompletionParams) -> Result<CompletionValues, String> {
    let prefix = params.argument.value.as_str();
    let suggestions: &[&str] = match &params.reference {
        CompletionRef::Resource { uri } => {
            return Err(format!(
                "resource references are not supported by this server (`{uri}`)"
            ));
        }
        CompletionRef::Prompt { name } => match name.as_str() {
            "query_memory" => QUERY_MEMORY_DOMAINS,
            "analyze_patterns" => ANALYZE_PATTERNS_TASK_TYPES,
            "advanced_pattern_analysis" => ADVANCED_PATTERN_ANALYSIS_TYPES,
            other => return Err(format!("invalid prompt name `{other}`")),
        },
    };

    let values: Vec<String> = suggestions
        .iter()
        .filter(|s| s.starts_with(prefix))
        .map(|s| s.to_string())
        .collect();
    let total = values.len() as u64;
    Ok(CompletionValues {
        values,
        total: Some(total),
        has_more: Some(false),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_request_without_params_is_invalid_params() {
        let mut request = complete_request(Some(serde_json::json!(9)), serde_json::json!({}));
        request.params = None;
        let error = response_error(handle_completion_complete(request).await);
        assert_eq!(error.code, -32602);
        assert_eq!(error.message, "Invalid params");
        let details = error
            .data
            .as_ref()
            .and_then(|data| data.get("details"))
            .and_then(|details| details.as_str())
            .unwrap_or_default();
        assert!(details.contains("Missing params"), "{details}");
    }
    fn complete_request(
        id: Option<serde_json::Value>,
        params: serde_json::Value,
    ) -> JsonRpcRequest {
        JsonRpcRequest {
            jsonrpc: Some("2.0".to_string()),
            id,
            method: "completion/complete".to_string(),
            params: Some(params),
        }
    }

    fn response_result(resp: Option<JsonRpcResponse>) -> serde_json::Value {
        let resp = resp.expect("expected a response");
        assert!(
            resp.error.is_none(),
            "unexpected error: {:?}",
            resp.error.unwrap().message
        );
        resp.result.expect("expected a result")
    }

    fn response_error(resp: Option<JsonRpcResponse>) -> JsonRpcError {
        let resp = resp.expect("expected a response");
        assert!(
            resp.result.is_none(),
            "unexpected result: {:?}",
            resp.result
        );
        resp.error.expect("expected an error")
    }

    #[tokio::test]
    async fn standard_prompt_ref_returns_prefix_matches() {
        let request = complete_request(
            Some(json!(1)),
            json!({
                "ref": {"type": "ref/prompt", "name": "query_memory"},
                "argument": {"name": "domain", "value": "web"}
            }),
        );
        let completion =
            response_result(handle_completion_complete(request).await)["completion"].clone();
        assert_eq!(completion["values"], json!(["web-api"]));
        assert_eq!(completion["total"], json!(1));
        assert_eq!(completion["hasMore"], json!(false));
    }

    #[tokio::test]
    async fn other_supported_prompt_targets_match_prefix() {
        for (name, prefix, expected) in [
            ("analyze_patterns", "debug", json!(["debugging"])),
            ("advanced_pattern_analysis", "pred", json!(["predictive"])),
        ] {
            let request = complete_request(
                Some(json!(1)),
                json!({
                    "ref": {"type": "ref/prompt", "name": name},
                    "argument": {"name": "x", "value": prefix}
                }),
            );
            let completion =
                response_result(handle_completion_complete(request).await)["completion"].clone();
            assert_eq!(completion["values"], expected, "target `{name}`");
        }
    }

    #[tokio::test]
    async fn no_match_success_includes_empty_values_array() {
        let request = complete_request(
            Some(json!(2)),
            json!({
                "ref": {"type": "ref/prompt", "name": "query_memory"},
                "argument": {"name": "domain", "value": "zzz"}
            }),
        );
        let completion =
            response_result(handle_completion_complete(request).await)["completion"].clone();
        assert_eq!(completion["values"], json!([]));
        assert_eq!(completion["total"], json!(0));
        assert_eq!(completion["hasMore"], json!(false));
    }

    #[tokio::test]
    async fn private_ref_shape_still_supported() {
        let request = complete_request(
            Some(json!(3)),
            json!({
                "ref": {"ref/prompt": {"name": "query_memory"}},
                "argument": {"name": "domain", "value": "data"}
            }),
        );
        let completion =
            response_result(handle_completion_complete(request).await)["completion"].clone();
        assert_eq!(completion["values"], json!(["data-processing"]));
    }

    #[tokio::test]
    async fn resource_ref_is_unsupported_target() {
        let request = complete_request(
            Some(json!(4)),
            json!({
                "ref": {"type": "ref/resource", "uri": "memory://episodes/{id}"},
                "argument": {"name": "id", "value": "abc"}
            }),
        );
        let err = response_error(handle_completion_complete(request).await);
        assert_eq!(err.code, -32602);
        assert!(
            err.message.contains("Invalid params") && err.data.is_some(),
            "expected Invalid params error, got {:?}",
            err
        );
    }

    #[tokio::test]
    async fn unknown_prompt_name_is_invalid_target() {
        let request = complete_request(
            Some(json!(5)),
            json!({
                "ref": {"type": "ref/prompt", "name": "no_such_prompt"},
                "argument": {"name": "domain", "value": "web"}
            }),
        );
        let err = response_error(handle_completion_complete(request).await);
        assert_eq!(err.code, -32602);
        let details = err.data.expect("error details");
        assert!(
            details["details"]
                .as_str()
                .unwrap_or_default()
                .contains("invalid prompt name"),
            "expected invalid prompt name detail, got {details}"
        );
    }

    #[tokio::test]
    async fn unsupported_ref_type_is_invalid_target() {
        let request = complete_request(
            Some(json!(6)),
            json!({
                "ref": {"type": "ref/tool", "name": "query_memory"},
                "argument": {"name": "domain", "value": "web"}
            }),
        );
        let err = response_error(handle_completion_complete(request).await);
        assert_eq!(err.code, -32602);
    }

    #[tokio::test]
    async fn missing_prompt_name_is_invalid_target() {
        let request = complete_request(
            Some(json!(7)),
            json!({
                "ref": {"type": "ref/prompt"},
                "argument": {"name": "domain", "value": "web"}
            }),
        );
        let err = response_error(handle_completion_complete(request).await);
        assert_eq!(err.code, -32602);
    }

    #[tokio::test]
    async fn notification_produces_no_response() {
        let request = complete_request(None, json!({"ref": {}, "argument": {}}));
        assert!(handle_completion_complete(request).await.is_none());
    }

    #[test]
    fn empty_values_always_serialize_values_array() {
        let empty = CompletionValues {
            values: vec![],
            total: Some(0),
            has_more: Some(false),
        };
        let value = serde_json::to_value(empty).expect("serialize");
        assert_eq!(value["values"], json!([]));
        assert_eq!(value["total"], json!(0));
        assert_eq!(value["hasMore"], json!(false));
    }
}
