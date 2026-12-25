//! Input schemas shared by every registry that advertises the same tool.
//!
//! `create_default_tools()` and the lazy registry builders both publish
//! `query_memory` and `analyze_patterns`. Each schema lives here once and is
//! built from the same bound constants the handlers enforce (issue #1451), so
//! discovery, validation and execution cannot drift. Every parameter a handler
//! honours is advertised here: `fields` and `with_provenance` included
//! (issue #1449).

use crate::constants::{
    DEFAULT_ANALYZE_LIMIT, DEFAULT_QUERY_LIMIT, MAX_QUERY_LIMIT, MIN_QUERY_LIMIT,
};
use serde_json::{Value, json};

/// The input schema carried by `query_memory` in every registry.
#[must_use]
pub fn query_memory_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "query": {
                "type": "string",
                "description": "Search query describing the task or context"
            },
            "domain": {
                "type": "string",
                "description": "Task domain (e.g., 'web-api', 'data-processing')"
            },
            "task_type": {
                "type": "string",
                "enum": ["code_generation", "debugging", "refactoring", "testing", "analysis", "documentation"],
                "description": "Type of task being performed"
            },
            "limit": {
                "type": "integer",
                "default": DEFAULT_QUERY_LIMIT,
                "minimum": MIN_QUERY_LIMIT,
                "maximum": MAX_QUERY_LIMIT,
                "description": "Maximum number of episodes to retrieve"
            },
            "sort": {
                "type": "string",
                "enum": ["relevance", "newest", "oldest", "duration", "success"],
                "default": "relevance",
                "description": "Sort order for results"
            },
            "fields": {
                "type": "array",
                "items": {"type": "string"},
                "description": "Fields to return (e.g., ['episodes.id', 'episodes.task_description', 'patterns.success_rate'])",
                "default": null
            },
            "with_provenance": {
                "type": "boolean",
                "default": false,
                "description": "When true, include F4.1 redacted retrieval provenance (fingerprint, cache_hit, index_generation; never raw query text)"
            }
        },
        "required": ["query", "domain"]
    })
}

/// The input schema carried by `analyze_patterns` in every registry.
#[must_use]
pub fn analyze_patterns_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "task_type": {
                "type": "string",
                "description": "Type of task to analyze patterns for"
            },
            "min_success_rate": {
                "type": "number",
                "default": 0.7,
                "minimum": 0.0,
                "maximum": 1.0,
                "description": "Minimum success rate for patterns (0.0-1.0)"
            },
            "limit": {
                "type": "integer",
                "default": DEFAULT_ANALYZE_LIMIT,
                "minimum": MIN_QUERY_LIMIT,
                "maximum": MAX_QUERY_LIMIT,
                "description": "Maximum number of patterns to return"
            },
            "fields": {
                "type": "array",
                "items": {"type": "string"},
                "description": "Fields to return (e.g., ['patterns.tool_sequence', 'statistics.most_common_tools'])",
                "default": null
            }
        },
        "required": ["task_type"]
    })
}
