//! Postcard codec for recommendation feedback rows (issue #1336).
//!
//! redb stores feedback as postcard bytes, and postcard is not self-describing:
//! a struct is a bare sequence of its fields, with no field names and no length
//! prefix. Adding the ordering `revision` field to
//! [`RecommendationFeedback`] therefore changes the wire shape, and rows written
//! before the field existed simply end after `agent_rating`. [`decode`] accepts
//! both shapes: it tries the current type first and falls back to the
//! five-field [`LegacyRecommendationFeedback`] mirror, which decodes to revision
//! `0` ("no ordering metadata").
//!
//! The new field is a plain `u64`. That is deliberate: a serde enum — even an
//! externally tagged one — would change the shape of the persisted record far
//! more invasively, and an *internally* tagged enum cannot be postcard-decoded
//! at all (postcard's `deserialize_any` is `WontImplement`, ADR-081 §7).

use do_memory_core::memory::attribution::{LegacyRecommendationFeedback, RecommendationFeedback};

/// Encode one feedback row for redb.
pub(crate) fn encode(feedback: &RecommendationFeedback) -> Result<Vec<u8>, postcard::Error> {
    postcard::to_allocvec(feedback)
}

/// Decode a stored feedback row, accepting pre-#1336 rows without ordering
/// metadata.
///
/// Only a row that is neither the current shape nor the legacy shape is an
/// error; a legacy row is returned with
/// [`RecommendationFeedback::UNORDERED_REVISION`].
pub(crate) fn decode(bytes: &[u8]) -> Result<RecommendationFeedback, postcard::Error> {
    match postcard::from_bytes::<RecommendationFeedback>(bytes) {
        Ok(feedback) => Ok(feedback),
        Err(current_error) => match postcard::from_bytes::<LegacyRecommendationFeedback>(bytes) {
            Ok(legacy) => Ok(RecommendationFeedback::from(legacy)),
            Err(_) => Err(current_error),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use do_memory_core::TaskOutcome;
    use uuid::Uuid;

    fn feedback(revision: u64) -> RecommendationFeedback {
        RecommendationFeedback {
            session_id: Uuid::new_v4(),
            applied_pattern_ids: vec!["pattern-a".to_string()],
            consulted_episode_ids: vec![Uuid::new_v4()],
            outcome: TaskOutcome::Success {
                verdict: "done".to_string(),
                artifacts: vec!["out.txt".to_string()],
            },
            agent_rating: Some(0.9),
            revision,
        }
    }

    #[test]
    fn current_rows_round_trip_with_their_revision() {
        // Arrange
        let original = feedback(4);

        // Act
        let bytes = encode(&original).expect("encode");
        let decoded = decode(&bytes).expect("decode");

        // Assert
        assert_eq!(decoded, original);
        assert_eq!(decoded.revision, 4);
    }

    #[test]
    fn legacy_rows_decode_without_ordering_metadata() {
        // Arrange: bytes exactly as a pre-#1336 process wrote them.
        let original = feedback(0);
        let legacy_bytes =
            postcard::to_allocvec(&LegacyRecommendationFeedback::from(original.clone()))
                .expect("encode legacy");

        // Act
        let decoded = decode(&legacy_bytes).expect("legacy rows must stay readable");

        // Assert
        assert_eq!(decoded.revision, RecommendationFeedback::UNORDERED_REVISION);
        assert_eq!(decoded.session_id, original.session_id);
        assert_eq!(decoded.applied_pattern_ids, original.applied_pattern_ids);
        assert_eq!(decoded.outcome, original.outcome);
        assert_eq!(decoded.agent_rating, original.agent_rating);
    }

    #[test]
    fn legacy_bytes_cannot_decode_as_the_current_shape() {
        // Arrange: documents why the fallback exists at all.
        let legacy_bytes = postcard::to_allocvec(&LegacyRecommendationFeedback::from(feedback(0)))
            .expect("encode");

        // Act
        let current = postcard::from_bytes::<RecommendationFeedback>(&legacy_bytes);

        // Assert
        assert!(
            current.is_err(),
            "postcard is not self-describing; the legacy shape must not decode as-is"
        );
    }

    #[test]
    fn corrupt_rows_stay_errors() {
        // Arrange: neither the current shape nor the legacy shape.
        let bytes: &[u8] = &[];

        // Act
        let decoded = decode(bytes);

        // Assert
        assert!(decoded.is_err(), "a corrupt row must never decode silently");
    }
}
