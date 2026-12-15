//! Episode error messages that keep a failed read distinct from a missing record.
//!
//! Issue #1380: lookups used to be mapped to "Episode not found" whatever went
//! wrong, so a storage outage read as a deleted episode. Only a confirmed miss
//! may use that wording; every other error names the operation that failed.

use do_memory_core::Error;

/// Message for a failed episode lookup of `episode_id`.
pub fn lookup_error(episode_id: &str, error: Error) -> anyhow::Error {
    match error {
        Error::NotFound(_) => anyhow::anyhow!("Episode not found: {}", episode_id),
        other => anyhow::anyhow!("Failed to read episode {}: {}", episode_id, other),
    }
}

/// Message for a failed episode deletion of `episode_id`.
///
/// Deletion reaches the same verdict only from the core probe: an unknown ID and
/// a failed probe are different outcomes there (issue #1328), and the message
/// keeps that distinction.
pub fn deletion_error(episode_id: &str, error: Error) -> anyhow::Error {
    match error {
        Error::NotFound(_) => anyhow::anyhow!("Episode not found: {}", episode_id),
        other => anyhow::anyhow!("Failed to delete episode {}: {}", episode_id, other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn a_storage_failure_names_the_read_operation() {
        let error = lookup_error("ep-1", Error::Storage("redb file locked".to_string()));
        let message = error.to_string();

        assert!(message.contains("Failed to read episode ep-1"), "{message}");
        assert!(!message.contains("Episode not found"), "{message}");
    }

    #[test]
    fn a_confirmed_miss_says_not_found() {
        let error = lookup_error("ep-1", Error::NotFound(Uuid::new_v4()));
        assert!(error.to_string().contains("Episode not found: ep-1"));
    }

    #[test]
    fn a_deletion_failure_names_the_delete_operation() {
        let error = deletion_error("ep-1", Error::Storage("turso timeout".to_string()));
        let message = error.to_string();

        assert!(
            message.contains("Failed to delete episode ep-1"),
            "{message}"
        );
        assert!(!message.contains("Episode not found"), "{message}");
    }

    #[test]
    fn an_unknown_episode_is_a_confirmed_miss() {
        let error = deletion_error("ep-1", Error::NotFound(Uuid::new_v4()));
        assert!(error.to_string().contains("Episode not found: ep-1"));
    }
}
