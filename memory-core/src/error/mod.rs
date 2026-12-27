use uuid::Uuid;

pub mod cache;
pub mod relationship;

pub use cache::CacheError;
pub use relationship::RelationshipError;

/// Result type alias for memory operations
pub type Result<T> = std::result::Result<T, Error>;

/// Error types for the self-learning memory system
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Storage error: {0}")]
    Storage(String),

    #[error("Learning error: {0}")]
    Learning(String),

    #[error("MCP error: {0}")]
    MCP(String),

    #[error("Episode not found: {0}")]
    NotFound(Uuid),

    #[error("Pattern error: {0}")]
    Pattern(String),

    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("Execution timeout")]
    ExecutionTimeout,

    #[error("Circuit breaker open")]
    CircuitBreakerOpen,

    #[error("Invalid input: {0}")]
    InvalidInput(String),

    #[error("Invalid state: {0}")]
    InvalidState(String),

    #[error("Security validation failed: {0}")]
    Security(String),

    #[error("Validation failed: {0}")]
    ValidationFailed(String),

    #[error("Quota exceeded: {0}")]
    QuotaExceeded(String),

    #[error("Rate limit exceeded: {0}")]
    RateLimitExceeded(String),

    /// Timed out waiting for a retry concurrency permit (S1.6).
    #[error("Retry queue timeout: waited longer than configured retry_queue_timeout")]
    RetryQueueTimeout,

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Configuration error: {0}")]
    Configuration(String),

    #[error("Embedding error: {0}")]
    Embedding(#[from] anyhow::Error),

    /// Relationship operation error with detailed context.
    #[error("{0}")]
    Relationship(#[from] RelationshipError),

    /// Cache operation error with detailed context.
    #[error("{0}")]
    Cache(#[from] CacheError),

    /// The on-disk schema version does not match this binary and the database
    /// holds data that must be migrated or explicitly reset by an operator
    /// (issue #1069).
    ///
    /// This error is returned **before** any write is performed: the database
    /// file and every table are left untouched so the data can be backed up or
    /// migrated by an external tool.
    #[error(
        "schema migration required for '{path}': stored version {stored_version:?}, current version {current_version} ({detail})"
    )]
    SchemaMigrationRequired {
        /// Path to the database file that requires migration.
        path: String,
        /// Schema version recorded in the database, if any.
        stored_version: Option<u64>,
        /// Schema version this binary expects.
        current_version: u64,
        /// Human-readable explanation of why migration is required.
        detail: String,
    },

    /// An optional capability was requested from a backend that does not
    /// support it (ADR-081 pattern).
    ///
    /// Returned by optional [`crate::StorageBackend`] methods whose default
    /// implementation cannot honor the request, so an unsupported operation
    /// can never report durable success through `Ok(())`, `None`, or an empty
    /// vector.
    #[error("capability unavailable: {operation} is not supported by this storage backend")]
    CapabilityUnavailable {
        /// Name of the unsupported [`crate::StorageBackend`] operation.
        operation: &'static str,
    },

    /// An episode deletion reached only some of its storage tiers (issue #1328).
    ///
    /// Tiers that already dropped the episode are idempotent, so replaying the
    /// deletion completes the remaining work. Retention accounting must report
    /// this as an error instead of counting a completed delete.
    #[error("incomplete deletion of episode {episode_id}: {failures}")]
    PartialDeletion {
        /// Episode whose deletion is incomplete.
        episode_id: Uuid,
        /// Backends that still hold the episode, each with its own error.
        failures: DeletionFailures,
    },

    /// Pattern re-extraction persisted only part of its work (issue #1438).
    ///
    /// Each entry names the affected record, the operation that failed and the
    /// tier that refused it, so a caller can report what is missing instead of
    /// counting an incomplete repair as durable success.
    #[error("incomplete pattern extraction for episode {episode_id}: {}", failures.join("; "))]
    IncompleteExtraction {
        /// Episode whose extraction is incomplete.
        episode_id: Uuid,
        /// One entry per failed record, naming the operation and the tier.
        failures: Vec<String>,
    },

    /// An episode write reached only some of its storage tiers (issue #1422).
    ///
    /// The tiers that accepted the write already hold the new value and the
    /// in-memory copy reflects it, so replaying the same edit converges. The
    /// caller must not treat this as full success: a restart would revert to
    /// whichever tier kept the old row.
    #[error("incomplete {operation} of episode {episode_id}: {failures}")]
    PartialWrite {
        /// Episode whose write is incomplete.
        episode_id: Uuid,
        /// Operation that did not reach every tier (`update`, `archive`, `restore`).
        operation: &'static str,
        /// Backends that refused the write, each with its own error.
        failures: DeletionFailures,
    },
}

/// Storage tiers that refused an operation on an episode.
///
/// Each entry is a `(role, error)` pair. The role is `durable`, `cache`, or
/// `storage` when both configured slots alias a single backend. Used by
/// [`Error::PartialDeletion`] (issue #1328) and [`Error::PartialWrite`]
/// (issue #1422).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeletionFailures(Vec<(&'static str, String)>);

impl DeletionFailures {
    /// Build the list from `(role, error)` pairs, keeping each backend's own message.
    #[must_use]
    pub fn new(failures: Vec<(&'static str, String)>) -> Self {
        Self(failures)
    }

    /// Iterate over `(role, error)` pairs.
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.0.iter().map(|(role, error)| (*role, error.as_str()))
    }
}

impl std::fmt::Display for DeletionFailures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (index, (role, error)) in self.0.iter().enumerate() {
            if index > 0 {
                f.write_str("; ")?;
            }
            write!(f, "{role}: {error}")?;
        }
        Ok(())
    }
}

impl Error {
    /// Build a [`Error::CapabilityUnavailable`] for `operation`.
    ///
    /// Convenience constructor for the optional [`crate::StorageBackend`]
    /// methods whose default implementation must not fabricate durable success.
    #[must_use]
    pub const fn capability_unavailable(operation: &'static str) -> Self {
        Self::CapabilityUnavailable { operation }
    }

    /// Check if this error is recoverable (can retry with backoff)
    #[must_use]
    pub fn is_recoverable(&self) -> bool {
        match self {
            // Recoverable errors (can retry with backoff)
            Error::Storage(_)
            | Error::MCP(_)
            | Error::ExecutionTimeout
            | Error::CircuitBreakerOpen
            | Error::RateLimitExceeded(_)
            | Error::Io(_)
            | Error::Embedding(_)
            // A retry finishes the tiers that already dropped the episode.
            | Error::PartialDeletion { .. }
            // A retry re-applies the edit to the tier that refused it.
            | Error::PartialWrite { .. }
            // A retry re-extracts what did not persist.
            | Error::IncompleteExtraction { .. } => true,
            // Non-recoverable errors
            Error::Learning(_)
            | Error::NotFound(_)
            | Error::Pattern(_)
            | Error::Serialization(_)
            | Error::InvalidInput(_)
            | Error::InvalidState(_)
            | Error::Security(_)
            | Error::ValidationFailed(_)
            | Error::QuotaExceeded(_)
            | Error::Configuration(_)
            | Error::RetryQueueTimeout
            | Error::SchemaMigrationRequired { .. }
            | Error::CapabilityUnavailable { .. } => false,
            // Relationship errors - generally non-recoverable
            Error::Relationship(rel_err) => {
                matches!(rel_err, RelationshipError::ValidationFailed { .. })
            }
            // Cache errors - some are recoverable
            Error::Cache(cache_err) => matches!(
                cache_err,
                CacheError::EvictionFailed { .. }
                    | CacheError::SerializationFailed { .. }
                    | CacheError::EntryTooLarge { .. }
            ),
        }
    }

    /// Check if this is a relationship error
    #[must_use]
    pub fn is_relationship_error(&self) -> bool {
        matches!(self, Error::Relationship(_))
    }

    /// Check if this is a cache error
    #[must_use]
    pub fn is_cache_error(&self) -> bool {
        matches!(self, Error::Cache(_))
    }

    /// Get the relationship error if this is one
    #[must_use]
    pub fn as_relationship_error(&self) -> Option<&RelationshipError> {
        match self {
            Error::Relationship(e) => Some(e),
            _ => None,
        }
    }

    /// Get the cache error if this is one
    #[must_use]
    pub fn as_cache_error(&self) -> Option<&CacheError> {
        match self {
            Error::Cache(e) => Some(e),
            _ => None,
        }
    }

    /// Check if this is a schema-migration-required error (issue #1069).
    ///
    /// When this is `true` the database was deliberately left untouched.
    #[must_use]
    pub fn is_schema_migration_required(&self) -> bool {
        matches!(self, Error::SchemaMigrationRequired { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_error_from_relationship_error() {
        let rel_err = RelationshipError::SelfReference {
            episode_id: Uuid::new_v4(),
        };
        let err: Error = rel_err.into();
        assert!(err.is_relationship_error());
        assert!(!err.is_recoverable());
    }

    #[test]
    fn test_error_from_cache_error() {
        let cache_err = CacheError::EntryTooLarge {
            key: "test".to_string(),
            size: 100,
            max_size: 50,
        };
        let err: Error = cache_err.into();
        assert!(err.is_cache_error());
        assert!(err.is_recoverable());
    }

    #[test]
    fn test_as_relationship_error() {
        let rel_err = RelationshipError::NotFound {
            relationship_id: Uuid::new_v4(),
        };
        let err = Error::Relationship(rel_err.clone());

        assert!(err.as_relationship_error().is_some());
        assert_eq!(err.as_relationship_error(), Some(&rel_err));

        let other_err = Error::NotFound(Uuid::new_v4());
        assert!(other_err.as_relationship_error().is_none());
    }

    #[test]
    fn test_as_cache_error() {
        let cache_err = CacheError::EvictionFailed {
            reason: "test".to_string(),
        };
        let err = Error::Cache(cache_err.clone());

        assert!(err.as_cache_error().is_some());
        assert_eq!(err.as_cache_error(), Some(&cache_err));

        let other_err = Error::Storage("test".to_string());
        assert!(other_err.as_cache_error().is_none());
    }

    #[test]
    fn test_recoverable_cache_errors() {
        let eviction_err = Error::Cache(CacheError::EvictionFailed {
            reason: "test".to_string(),
        });
        assert!(eviction_err.is_recoverable());

        let serialization_err = Error::Cache(CacheError::SerializationFailed {
            key: "key".to_string(),
            error: "test".to_string(),
        });
        assert!(serialization_err.is_recoverable());

        let config_err = Error::Cache(CacheError::InvalidConfiguration {
            field: "test".to_string(),
            value: "invalid".to_string(),
        });
        assert!(!config_err.is_recoverable());
    }

    #[test]
    fn test_recoverable_relationship_errors() {
        let validation_err = Error::Relationship(RelationshipError::ValidationFailed {
            reason: "test".to_string(),
        });
        assert!(validation_err.is_recoverable());

        let self_ref_err = Error::Relationship(RelationshipError::SelfReference {
            episode_id: Uuid::new_v4(),
        });
        assert!(!self_ref_err.is_recoverable());
    }

    #[test]
    fn test_capability_unavailable_is_not_recoverable() {
        let err = Error::CapabilityUnavailable {
            operation: "cleanup_episodes",
        };
        assert!(!err.is_recoverable());
        assert_eq!(
            err.to_string(),
            "capability unavailable: cleanup_episodes is not supported by this storage backend"
        );
    }

    #[test]
    fn test_error_display() {
        let rel_err = RelationshipError::SelfReference {
            episode_id: Uuid::new_v4(),
        };
        let err = Error::Relationship(rel_err);
        let msg = err.to_string();
        assert!(msg.contains("self-referencing"));
    }
}
