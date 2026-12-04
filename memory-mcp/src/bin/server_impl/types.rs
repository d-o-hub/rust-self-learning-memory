//! Type definitions for MCP server
//!
//! This module contains all struct and enum definitions used by the MCP server,
//! including OAuth 2.1, MCP protocol, completion, elicitation, tasks, and embedding types.
//!
//! Note: Core protocol types (OAuthConfig, ProtectedResourceMetadata, InitializeResult,
//! McpTool, ListToolsResult) are now defined in the library's protocol module and re-exported
//! from core.rs for backward compatibility.

#![allow(dead_code)]

use serde::{Deserialize, Serialize};
use serde_json::Value;

// ============================================================
// OAuth 2.1 Types (deprecated - use library version)
// ============================================================

/// Authorization result
#[derive(Debug)]
pub enum AuthorizationResult {
    Authorized,
    MissingToken,
    InvalidToken(String),
    InsufficientScope(Vec<String>),
}

/// Authenticated caller derived from a validated access token
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedPrincipal {
    /// Token subject (`sub` claim)
    pub subject: String,
    /// Scopes granted by the token
    pub scopes: Vec<String>,
}

/// Outcome of the pre-dispatch authorization check (issues #1082, #1084)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestAuthorization {
    /// OAuth is disabled: the caller is unauthenticated and is rate limited as
    /// the process-scoped principal.
    Unauthenticated,
    /// Credentials were validated; the principal is trusted for rate limiting.
    Authenticated(AuthenticatedPrincipal),
    /// Request must be rejected. `description` never contains credential material.
    Rejected {
        /// JSON-RPC error code
        code: i32,
        /// Stable machine-readable error name
        error: String,
        /// Human-readable diagnostic
        description: String,
    },
}

// ============================================================
// MCP Core Protocol Types (deprecated - use library versions)
// ============================================================

/// MCP CallTool request parameters
#[derive(Debug, Deserialize)]
pub struct CallToolParams {
    pub name: String,
    pub arguments: Option<Value>,
}

/// MCP CallTool response
#[derive(Debug, Serialize)]
pub struct CallToolResult {
    pub content: Vec<Content>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_error: Option<bool>,
}

impl CallToolResult {
    /// Create a successful result
    pub fn success(content: Vec<Content>) -> Self {
        Self {
            content,
            is_error: None,
        }
    }

    /// Create an error result
    pub fn error(content: Vec<Content>) -> Self {
        Self {
            content,
            is_error: Some(true),
        }
    }
}

/// MCP Content structure
#[derive(Debug, Serialize)]
#[serde(tag = "type")]
pub enum Content {
    #[serde(rename = "text")]
    Text { text: String },
}

// ============================================================
// Completion Types (MCP 2025-11-25)
// ============================================================

/// Completion reference types (MCP 2025-11-25)
///
/// Decodes both the versioned protocol shape
/// (`{"type":"ref/prompt","name":...}` / `{"type":"ref/resource","uri":...}`)
/// and the legacy private externally-tagged shape
/// (`{"ref/prompt":{"name":...}}` / `{"ref/resource":{"uri":...}}`).
/// Malformed or unsupported references fail deserialization, which the
/// completion handler reports as a `-32602` Invalid params error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionRef {
    Prompt { name: String },
    Resource { uri: String },
}

impl<'de> serde::Deserialize<'de> for CompletionRef {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        let value = Value::deserialize(deserializer)?;
        let obj = value
            .as_object()
            .ok_or_else(|| D::Error::custom("reference must be a JSON object"))?;

        // Versioned shape: the `type` field selects the reference kind.
        if let Some(ref_type) = obj.get("type").and_then(Value::as_str) {
            return match ref_type {
                "ref/prompt" => {
                    let name = obj.get("name").and_then(Value::as_str).ok_or_else(|| {
                        D::Error::custom("prompt reference missing required field `name`")
                    })?;
                    Ok(CompletionRef::Prompt {
                        name: name.to_string(),
                    })
                }
                "ref/resource" => {
                    let uri = obj.get("uri").and_then(Value::as_str).ok_or_else(|| {
                        D::Error::custom("resource reference missing required field `uri`")
                    })?;
                    Ok(CompletionRef::Resource {
                        uri: uri.to_string(),
                    })
                }
                other => Err(D::Error::custom(format!(
                    "unsupported reference type `{other}` (expected `ref/prompt` or `ref/resource`)"
                ))),
            };
        }

        // Legacy private shape: externally-tagged single-key object.
        if let Some(prompt_ref) = obj.get("ref/prompt") {
            let name = prompt_ref
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    D::Error::custom("prompt reference missing required field `name`")
                })?;
            return Ok(CompletionRef::Prompt {
                name: name.to_string(),
            });
        }
        if let Some(resource_ref) = obj.get("ref/resource") {
            let uri = resource_ref
                .get("uri")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    D::Error::custom("resource reference missing required field `uri`")
                })?;
            return Ok(CompletionRef::Resource {
                uri: uri.to_string(),
            });
        }

        Err(D::Error::custom(
            "reference must carry a `type` field or a `ref/prompt`/`ref/resource` key",
        ))
    }
}

/// Completion argument for completion/complete request
#[derive(Debug, Deserialize)]
pub struct CompletionArgument {
    pub name: String,
    pub value: String,
}

/// Completion context (optional additional context)
#[derive(Debug, Deserialize)]
pub struct CompletionContext {
    #[serde(default)]
    pub arguments: std::collections::HashMap<String, Value>,
}

/// Completion request parameters
#[derive(Debug, Deserialize)]
pub struct CompletionParams {
    #[serde(rename = "ref")]
    pub reference: CompletionRef,
    pub argument: CompletionArgument,
    #[serde(default)]
    pub context: Option<CompletionContext>,
}

/// Completion result
#[derive(Debug, Serialize)]
pub struct CompletionResult {
    pub completion: CompletionValues,
}

/// Completion values response
#[derive(Debug, Serialize)]
pub struct CompletionValues {
    /// Completion suggestions. Required by the protocol schema and always
    /// serialized, including `[]` for a no-match success.
    pub values: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    #[serde(rename = "hasMore", skip_serializing_if = "Option::is_none")]
    pub has_more: Option<bool>,
}

// ============================================================
// Elicitation Types (MCP 2025-11-25)
// ============================================================

/// Elicitation request type - what kind of input is requested
///
/// Note: Elicitation support is implemented in mcp/elicitation.rs
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub enum ElicitationType {
    Text,
    Select,
    Confirm,
}

/// Prompt for the user in an elicitation request
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ElicitationPrompt {
    /// The prompt text to display to the user
    pub r#type: String,
    /// Human-readable description of what input is needed
    pub description: Option<String>,
    /// Additional data for select type elicitation
    pub options: Option<Vec<ElicitationOption>>,
}

/// Option for select type elicitation
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ElicitationOption {
    /// Label displayed to the user
    pub label: String,
    /// Value returned when selected
    pub value: Value,
}

/// Elicitation request parameters
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElicitationParams {
    /// Unique identifier for this elicitation
    pub elicitation_id: String,
    /// The prompt to send to the user
    pub prompt: ElicitationPrompt,
    /// Name of the tool that triggered this elicitation
    pub trigger: String,
}

/// Elicitation response parameters
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElicitationDataParams {
    /// The elicitation being responded to
    pub elicitation_id: String,
    /// The user's response data
    pub data: Value,
}

/// Elicitation result response
#[derive(Debug, Serialize)]
pub struct ElicitationResult {
    /// The elicitation that was resolved
    pub elicitation_id: String,
    /// The received data
    pub data: Value,
}

/// Parameters for cancelling an elicitation
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElicitationCancelParams {
    /// The elicitation to cancel
    pub elicitation_id: String,
}

/// Active elicitation tracker
#[derive(Debug, Clone)]
pub struct ActiveElicitation {
    pub id: String,
    pub prompt: ElicitationPrompt,
    pub trigger: String,
    pub created_at: std::time::Instant,
}

// ============================================================
// Task Types (MCP 2025-11-25)
// ============================================================

/// Task status enumeration
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum TaskStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
    Cancelled,
}

/// Task result type
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub enum TaskResultType {
    Text,
    Json,
    Error,
}

/// Task result
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TaskResult {
    pub r#type: TaskResultType,
    pub content: Value,
}

/// Task input parameters
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TaskInput {
    pub name: String,
    pub input: Option<Value>,
    pub metadata: Option<std::collections::HashMap<String, Value>>,
}

/// Task creation parameters
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskCreateParams {
    pub task_id: String,
    pub task: TaskInput,
}

/// Task status update parameters
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskUpdateParams {
    pub task_id: String,
    pub status: TaskStatus,
    pub progress: Option<u32>,
    pub partial_result: Option<Value>,
}

/// Task completion parameters
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskCompleteParams {
    pub task_id: String,
    pub result: TaskResult,
}

/// Task cancellation parameters
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskCancelParams {
    pub task_id: String,
    pub reason: Option<String>,
}

/// Active task tracker
#[derive(Debug, Clone)]
pub struct ActiveTask {
    pub id: String,
    pub name: String,
    pub status: TaskStatus,
    pub input: Option<Value>,
    pub metadata: Option<std::collections::HashMap<String, Value>>,
    pub progress: u32,
    pub result: Option<TaskResult>,
    pub created_at: std::time::Instant,
}

// ============================================================
// Embedding Configuration Types
// ============================================================

/// Embedding configuration from environment
#[derive(Debug, Clone)]
pub struct EmbeddingEnvConfig {
    pub provider: String,
    pub api_key: Option<String>,
    /// Environment variable name for API key (for documentation/debugging)
    pub api_key_env: String,
    pub model: Option<String>,
    pub similarity_threshold: f32,
    pub batch_size: usize,
}

// ============================================================
// Rate Limiting Types
// ============================================================

/// Rate limit configuration from environment
#[derive(Debug, Clone)]
pub struct RateLimitEnvConfig {
    pub enabled: bool,
    pub read_rps: u32,
    pub read_burst: u32,
    pub write_rps: u32,
    pub write_burst: u32,
    pub cleanup_interval_secs: u64,
    pub max_identities: usize,
}

impl Default for RateLimitEnvConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            read_rps: 100,
            read_burst: 150,
            write_rps: 20,
            write_burst: 30,
            cleanup_interval_secs: 60,
            max_identities: 10_000,
        }
    }
}

impl RateLimitEnvConfig {
    /// Load configuration from environment variables
    pub fn from_env() -> Self {
        Self {
            enabled: std::env::var("MCP_RATE_LIMIT_ENABLED")
                .ok()
                .and_then(|v| v.parse::<bool>().ok())
                .unwrap_or(true),
            read_rps: std::env::var("MCP_RATE_LIMIT_READ_RPS")
                .ok()
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(100),
            read_burst: std::env::var("MCP_RATE_LIMIT_READ_BURST")
                .ok()
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(150),
            write_rps: std::env::var("MCP_RATE_LIMIT_WRITE_RPS")
                .ok()
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(20),
            write_burst: std::env::var("MCP_RATE_LIMIT_WRITE_BURST")
                .ok()
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(30),
            cleanup_interval_secs: std::env::var("MCP_RATE_LIMIT_CLEANUP_INTERVAL_SECS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(60),
            max_identities: std::env::var("MCP_RATE_LIMIT_MAX_IDENTITIES")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|v| *v > 0)
                .unwrap_or(10_000),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
