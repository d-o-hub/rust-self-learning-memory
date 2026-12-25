// Core tool handlers for the MCP server
//!
//! This module contains core tool execution methods: list_tools, get_tool, query_memory, and analyze_patterns.

use crate::protocol::ToolStub;
use crate::types::Tool;
use anyhow::Result;
use do_memory_core::{Episode, Pattern, TaskOutcome};
use serde_json::json;
use std::collections::HashMap;
use tracing::debug;

/// Parameters for [`crate::server::MemoryMCPServer::query_memory_with_options`].
#[derive(Debug, Clone)]
pub struct QueryMemoryRequest {
    /// Search query
    pub query: String,
    /// Task domain
    pub domain: String,
    /// Optional task type filter
    pub task_type: Option<String>,
    /// Maximum results to return
    pub limit: usize,
    /// Sort order (relevance, newest, oldest, duration, success)
    pub sort: String,
    /// Optional field projection paths
    pub fields: Option<Vec<String>>,
    /// When true, include F4.1 redacted retrieval provenance (ADR-074)
    pub with_provenance: bool,
}

/// Calculate a success score for an episode (higher = more successful)
fn outcome_score(episode: &Episode) -> u8 {
    match &episode.outcome {
        Some(TaskOutcome::Success { .. }) => 3,
        Some(TaskOutcome::PartialSuccess { .. }) => 2,
        Some(TaskOutcome::Failure { .. }) => 1,
        Some(TaskOutcome::Abstained { .. }) => 1, // Between failure and partial in core; clamped to u8 scale
        None => 0,
    }
}

impl crate::server::MemoryMCPServer {
    /// List all available tools
    ///
    /// Returns tools based on progressive disclosure - commonly used tools
    /// are returned first, advanced tools are shown after usage patterns indicate need.
    ///
    /// With lazy loading, this initially returns only core tools to significantly
    /// reduce input token usage. Extended tools are loaded on-demand.
    #[expect(clippy::unused_async, clippy::unused_async_trait_impl)]
    pub async fn list_tools(&self) -> Vec<Tool> {
        // Get currently loaded tools (core + session-loaded extended)
        let loaded_tools = self.tool_registry.get_loaded_tools();

        debug!(
            "Listed {} tools (core + session-loaded, extended tools available on-demand)",
            loaded_tools.len()
        );
        loaded_tools
    }

    /// Returns the names of all tools known to the registry (core + extended),
    /// regardless of progressive disclosure state.
    pub fn list_all_tool_names(&self) -> Vec<String> {
        self.tool_registry.list_tool_names()
    }

    /// List every registered tool with its full schema (core + extended).
    ///
    /// Data source for the default (non-lazy) `tools/list` response: a freshly
    /// created server advertises the complete registry, not merely the tools
    /// loaded so far. Session/progressive-disclosure state is not modified, so
    /// [`Self::list_tools`] ordering and usage metrics are unaffected.
    pub fn list_all_tools(&self) -> Vec<Tool> {
        let tools = self.tool_registry.get_all_tools();
        debug!("Listed {} registered tools (full registry)", tools.len());
        tools
    }

    /// List name/description stubs for every registered tool (core + extended).
    ///
    /// Data source for the lazy (`lazy=true`) `tools/list` response. Covers the
    /// whole registry without loading execution state or cloning full schemas.
    pub fn list_all_tool_stubs(&self) -> Vec<ToolStub> {
        self.tool_registry.get_all_tool_stubs()
    }

    /// Get a specific tool by name
    ///
    /// Loads the tool on-demand from the registry if not already loaded.
    pub async fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tool_registry.load_tool(name).await
    }

    /// Execute the query_memory tool
    ///
    /// # Arguments
    ///
    /// * `query` - Search query
    /// * `domain` - Task domain
    /// * `task_type` - Optional task type filter
    /// * `limit` - Maximum results to return
    /// * `sort` - Sort order (relevance, newest, oldest, duration, success)
    ///
    /// # Returns
    ///
    /// Returns a JSON array of relevant episodes
    ///
    /// # Field Selection
    ///
    /// Clients can request specific fields using the `fields` parameter:
    /// ```json
    /// {
    ///   "query": "test",
    ///   "domain": "web-api",
    ///   "fields": ["episodes.id", "episodes.task_description", "patterns.success_rate"]
    /// }
    /// ```
    pub async fn query_memory(
        &self,
        query: String,
        domain: String,
        task_type: Option<String>,
        limit: usize,
        sort: String,
        fields: Option<Vec<String>>,
    ) -> Result<serde_json::Value> {
        self.query_memory_with_options(QueryMemoryRequest {
            query,
            domain,
            task_type,
            limit,
            sort,
            fields,
            with_provenance: false,
        })
        .await
    }

    /// Execute `query_memory` with optional F4.1 redacted provenance (ADR-074).
    ///
    /// When `with_provenance` is true, the response includes a `provenance` object
    /// (fingerprint, cache_hit, index_generation, etc.) and `latency_ms`. Raw query
    /// text is never returned in provenance.
    pub async fn query_memory_with_options(
        &self,
        request: QueryMemoryRequest,
    ) -> Result<serde_json::Value> {
        let QueryMemoryRequest {
            query,
            domain,
            task_type,
            limit,
            sort,
            fields,
            with_provenance,
        } = request;

        self.track_tool_usage("query_memory").await;

        // Start monitoring request
        let request_id = format!(
            "query_memory_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        self.monitoring
            .start_request(request_id.clone(), "query_memory".to_string())
            .await;

        debug!(
            "Querying memory: query='{}', domain='{}', limit={}, with_provenance={}",
            query, domain, limit, with_provenance
        );

        let start = std::time::Instant::now();

        // Build task context from parameters
        let context = do_memory_core::TaskContext {
            domain,
            language: None,
            framework: None,
            complexity: do_memory_core::ComplexityLevel::Moderate,
            tags: task_type
                .as_ref()
                .map(|t| vec![t.clone()])
                .unwrap_or_default(),
        };

        // Query actual memory for relevant episodes (returns Vec<Arc<Episode>>)
        // F4.1: use provenance path when diagnostics are requested.
        let (arc_episodes, provenance) = if with_provenance {
            let provenanced = self
                .memory
                .retrieve_relevant_context_with_provenance(query.clone(), context.clone(), limit)
                .await;
            (provenanced.episodes, Some(provenanced.provenance))
        } else {
            let episodes = self
                .memory
                .retrieve_relevant_context(query.clone(), context.clone(), limit)
                .await;
            (episodes, None)
        };

        // Strict filtering: only return episodes that actually contain the query.
        // Dereference Arc<Episode> to access Episode fields
        let query_lc = query.to_lowercase();
        let mut episodes: Vec<_> = arc_episodes
            .into_iter()
            .filter(|arc_ep| {
                let ep = arc_ep.as_ref();
                if ep.task_description.to_lowercase().contains(&query_lc) {
                    return true;
                }
                for step in &ep.steps {
                    if step.action.to_lowercase().contains(&query_lc) {
                        return true;
                    }
                    if step
                        .parameters()
                        .to_string()
                        .to_lowercase()
                        .contains(&query_lc)
                    {
                        return true;
                    }
                    if let Some(result) = &step.result {
                        if serde_json::to_string(result)
                            .unwrap_or_default()
                            .to_lowercase()
                            .contains(&query_lc)
                        {
                            return true;
                        }
                    }
                }
                false
            })
            .map(|arc_ep| arc_ep.as_ref().clone())
            .collect();

        // Apply sorting
        match sort.as_str() {
            "newest" => {
                episodes.sort_by_key(|b| std::cmp::Reverse(b.start_time));
            }
            "oldest" => {
                episodes.sort_by_key(|a| a.start_time);
            }
            "duration" => {
                episodes.sort_by(|a, b| {
                    let dur_a = a.end_time.map(|e| e - a.start_time);
                    let dur_b = b.end_time.map(|e| e - b.start_time);
                    dur_b.cmp(&dur_a)
                });
            }
            "success" => {
                episodes.sort_by(|a, b| {
                    let score_a = outcome_score(a);
                    let score_b = outcome_score(b);
                    score_b.cmp(&score_a)
                });
            }
            _ => {} // "relevance" - keep default order
        }

        // Also get relevant patterns
        let patterns = self
            .memory
            .retrieve_relevant_patterns(&context, limit)
            .await;

        // Calculate insights from retrieved data
        let success_count = episodes
            .iter()
            .filter(|e| e.reward.as_ref().is_some_and(|r| r.total > 0.7))
            .count();

        let avg_success_rate = if !episodes.is_empty() {
            success_count as f32 / episodes.len() as f32
        } else {
            0.0
        };

        let duration_ms = start.elapsed().as_millis() as u64;

        // End monitoring request
        self.monitoring.end_request(&request_id, true, None).await;

        debug!("Memory query completed in {}ms", duration_ms);

        // Build result (optionally attach F4.1 redacted provenance)
        let mut result = json!({
            "episodes": episodes,
            "patterns": patterns,
            "insights": {
                "total_episodes": episodes.len(),
                "relevant_patterns": patterns.len(),
                "success_rate": avg_success_rate
            }
        });

        if let Some(prov) = provenance {
            if let Some(obj) = result.as_object_mut() {
                obj.insert(
                    "provenance".to_string(),
                    serde_json::to_value(prov).unwrap_or(json!({})),
                );
                obj.insert("latency_ms".to_string(), json!(duration_ms));
            }
        }

        // Apply field projection if requested
        if let Some(field_list) = fields {
            use crate::server::tools::field_projection::FieldSelector;
            let selector = FieldSelector::new(field_list.into_iter().collect());
            return selector.apply(&result);
        }

        Ok(result)
    }

    /// Execute the analyze_patterns tool
    ///
    /// # Arguments
    ///
    /// * `task_type` - Type of task to analyze
    /// * `min_success_rate` - Minimum success rate filter
    /// * `limit` - Maximum patterns to return
    ///
    /// # Returns
    ///
    /// Returns a JSON array of patterns with statistics
    ///
    /// # Field Selection
    ///
    /// Clients can request specific fields:
    /// ```json
    /// {
    ///   "task_type": "code_generation",
    ///   "fields": ["patterns.tool_sequence", "statistics.most_common_tools"]
    /// }
    /// ```
    pub async fn analyze_patterns(
        &self,
        task_type: String,
        min_success_rate: f32,
        limit: usize,
        fields: Option<Vec<String>>,
    ) -> Result<serde_json::Value> {
        self.track_tool_usage("analyze_patterns").await;

        debug!(
            "Analyzing patterns: task_type='{}', min_success_rate={}, limit={}",
            task_type, min_success_rate, limit
        );

        // Build context for pattern retrieval
        let context = do_memory_core::TaskContext {
            domain: task_type.clone(),
            language: None,
            framework: None,
            complexity: do_memory_core::ComplexityLevel::Moderate,
            tags: vec![task_type],
        };

        // Retrieve patterns from memory
        let all_patterns = self
            .memory
            .retrieve_relevant_patterns(&context, limit * 2)
            .await;

        // Filter by success rate and limit
        let filtered_patterns: Vec<_> = all_patterns
            .into_iter()
            .filter(|p| p.success_rate() >= min_success_rate)
            .take(limit)
            .collect();

        // Calculate statistics from the returned patterns, matching the
        // `query_memory` convention of `0.0` for an empty result set
        // (issue #1452).
        let total_patterns = filtered_patterns.len();
        let avg_success_rate = if filtered_patterns.is_empty() {
            0.0
        } else {
            let sum: f32 = filtered_patterns.iter().map(Pattern::success_rate).sum();
            sum / filtered_patterns.len() as f32
        };

        // Extract most common tools from patterns
        let mut tool_counts: HashMap<String, usize> = HashMap::new();
        for pattern in &filtered_patterns {
            match pattern {
                Pattern::ToolSequence { tools, .. } => {
                    for tool in tools {
                        *tool_counts.entry(tool.clone()).or_insert(0) += 1;
                    }
                }
                Pattern::DecisionPoint { action, .. } => {
                    *tool_counts.entry(action.clone()).or_insert(0) += 1;
                }
                Pattern::ErrorRecovery { recovery_steps, .. } => {
                    for step in recovery_steps {
                        *tool_counts.entry(step.clone()).or_insert(0) += 1;
                    }
                }
                Pattern::ContextPattern {
                    recommended_approach,
                    ..
                } => {
                    *tool_counts.entry(recommended_approach.clone()).or_insert(0) += 1;
                }
            }
        }

        let mut most_common_tools: Vec<_> = tool_counts.into_iter().collect();
        most_common_tools.sort_by_key(|b| std::cmp::Reverse(b.1));
        let most_common_tools: Vec<String> = most_common_tools
            .into_iter()
            .take(5)
            .map(|(tool, _)| tool)
            .collect();

        // Build result
        let result = json!({
            "patterns": filtered_patterns,
            "statistics": {
                "total_patterns": total_patterns,
                "avg_success_rate": avg_success_rate,
                "most_common_tools": most_common_tools
            }
        });

        // Apply field projection if requested
        if let Some(field_list) = fields {
            use crate::server::tools::field_projection::FieldSelector;
            let selector = FieldSelector::new(field_list.into_iter().collect());
            return selector.apply(&result);
        }

        Ok(result)
    }

    /// Execute the bulk_episodes tool
    ///
    /// # Arguments
    ///
    /// * `episode_ids` - List of episode UUIDs to retrieve
    ///
    /// # Returns
    ///
    /// Returns a result with requested count, found count, and episodes
    pub async fn get_episodes_by_ids(
        &self,
        episode_ids: &[uuid::Uuid],
    ) -> Result<Vec<do_memory_core::Episode>> {
        self.track_tool_usage("bulk_episodes").await;

        debug!("Bulk retrieving {} episodes", episode_ids.len());

        let episodes = self.memory.get_episodes_by_ids(episode_ids).await?;

        debug!(
            "Found {} of {} requested episodes",
            episodes.len(),
            episode_ids.len()
        );

        Ok(episodes)
    }
}
