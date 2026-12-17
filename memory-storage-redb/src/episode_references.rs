//! Rows that reference an episode, removed inside its deletion transaction.
//!
//! The cache stores relationships, episode↔pattern links and vectors in tables
//! keyed by their own id, so nothing ties them to the episode row: deleting the
//! episode alone used to leave all three behind (issue #1382). They are removed
//! here, inside the caller's write transaction, so a crash can never leave an
//! episode deleted while its edges survive.

use do_memory_core::episode::{EpisodePatternRelationship, EpisodeRelationship};
use do_memory_core::{Error, Result};
use redb::{ReadableTable, WriteTransaction};
use uuid::Uuid;

use crate::{EMBEDDINGS_TABLE, EPISODE_PATTERN_RELATIONSHIPS_TABLE, RELATIONSHIPS_TABLE};

/// The key `EmbeddingStorageBackend::store_episode_embedding` writes.
///
/// Distinct from the raw [`StorageBackend`](do_memory_core::StorageBackend) key,
/// which is an identity-scoped logical key ending in `:episode:<id>`. Both forms
/// belong to the episode, so the sweep matches both.
fn legacy_episode_embedding_key(episode_id: Uuid) -> String {
    format!("episode_{episode_id}")
}

/// The suffix shared by every identity-scoped logical key for this episode.
fn scoped_episode_embedding_suffix(episode_id: Uuid) -> String {
    format!(":episode:{episode_id}")
}

/// Remove every relationship, episode↔pattern link and vector naming
/// `episode_id`, inside `txn`.
///
/// # Errors
///
/// Returns the cache's own error when a table cannot be opened, a row cannot be
/// decoded, or a row cannot be removed. A row that cannot be decoded fails the
/// deletion rather than being skipped: the deleted episode's id cannot be read
/// from it, so silently ignoring it could leave an edge behind.
pub(crate) fn remove_episode_references(txn: &WriteTransaction, episode_id: Uuid) -> Result<()> {
    remove_incident_relationships(txn, episode_id)?;
    remove_pattern_links(txn, episode_id)?;
    remove_episode_embeddings(txn, episode_id)?;
    Ok(())
}

/// Remove relationships where the episode is either endpoint.
fn remove_incident_relationships(txn: &WriteTransaction, episode_id: Uuid) -> Result<()> {
    let mut table = txn
        .open_table(RELATIONSHIPS_TABLE)
        .map_err(|e| Error::Storage(format!("Failed to open relationships table: {}", e)))?;

    let mut incident = Vec::new();
    {
        let entries = table
            .iter()
            .map_err(|e| Error::Storage(format!("Failed to iterate relationships: {}", e)))?;
        for entry in entries {
            let (key, value) =
                entry.map_err(|e| Error::Storage(format!("Failed to read relationship: {}", e)))?;
            let relationship: EpisodeRelationship = postcard::from_bytes(value.value())
                .map_err(|e| Error::Storage(format!("Failed to decode relationship: {}", e)))?;
            if relationship.from_episode_id == episode_id
                || relationship.to_episode_id == episode_id
            {
                incident.push(key.value().to_string());
            }
        }
    }

    remove_keys(&mut table, &incident, "relationship")
}

/// Remove episode↔pattern links owned by the episode.
fn remove_pattern_links(txn: &WriteTransaction, episode_id: Uuid) -> Result<()> {
    let mut table = txn
        .open_table(EPISODE_PATTERN_RELATIONSHIPS_TABLE)
        .map_err(|e| {
            Error::Storage(format!(
                "Failed to open episode-pattern relationships table: {}",
                e
            ))
        })?;

    let mut owned = Vec::new();
    {
        let entries = table.iter().map_err(|e| {
            Error::Storage(format!(
                "Failed to iterate episode-pattern relationships: {}",
                e
            ))
        })?;
        for entry in entries {
            let (key, value) = entry.map_err(|e| {
                Error::Storage(format!(
                    "Failed to read episode-pattern relationship: {}",
                    e
                ))
            })?;
            let link: EpisodePatternRelationship =
                postcard::from_bytes(value.value()).map_err(|e| {
                    Error::Storage(format!(
                        "Failed to decode episode-pattern relationship: {}",
                        e
                    ))
                })?;
            if link.episode_id == episode_id {
                owned.push(key.value().to_string());
            }
        }
    }

    remove_keys(&mut table, &owned, "episode-pattern relationship")
}

/// Remove the episode's vectors under both key layouts.
fn remove_episode_embeddings(txn: &WriteTransaction, episode_id: Uuid) -> Result<()> {
    let mut table = txn
        .open_table(EMBEDDINGS_TABLE)
        .map_err(|e| Error::Storage(format!("Failed to open embeddings table: {}", e)))?;

    let legacy_key = legacy_episode_embedding_key(episode_id);
    let scoped_suffix = scoped_episode_embedding_suffix(episode_id);

    let mut owned = Vec::new();
    {
        let entries = table
            .iter()
            .map_err(|e| Error::Storage(format!("Failed to iterate embeddings: {}", e)))?;
        for entry in entries {
            let (key, _value) =
                entry.map_err(|e| Error::Storage(format!("Failed to read embedding: {}", e)))?;
            let key = key.value();
            if key == legacy_key || key.ends_with(&scoped_suffix) {
                owned.push(key.to_string());
            }
        }
    }

    remove_keys(&mut table, &owned, "embedding")
}

/// Remove each collected key, reporting the first refusal.
fn remove_keys(
    table: &mut redb::Table<'_, &'static str, &'static [u8]>,
    keys: &[String],
    kind: &str,
) -> Result<()> {
    for key in keys {
        table
            .remove(key.as_str())
            .map_err(|e| Error::Storage(format!("Failed to remove {} {}: {}", kind, key, e)))?;
    }
    Ok(())
}
