// Tool handlers for the MCP server
//!
//! This module contains all the tool execution methods for the MemoryMCPServer,
//! organized into focused submodules for maintainability.

pub mod advanced;
pub mod batch;
pub mod core;
pub mod embeddings;
pub mod episode_complete;
pub mod episode_create;
pub mod episode_get;
pub mod episode_relationships;
pub mod episode_steps;
pub mod episode_timeline;
pub mod episode_update;
pub mod external_signals;
pub mod field_projection;
pub mod management;
pub mod monitoring;
pub mod pattern_search;
pub mod query_ordering;
pub mod registry;
