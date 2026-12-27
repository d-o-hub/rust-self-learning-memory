//! Coalesced cold-corpus backfill (issue #1448).
//!
//! A cache miss whose in-memory corpus is too small reads every configured
//! tier. Concurrent identical requests used to repeat that read once per
//! caller; one in-flight backfill per (generation, backend identity) is now
//! shared, while a failed or cancelled leader leaves the next request free to
//! retry — no persisted negative result and no poisoned gate.

use parking_lot::Mutex;
use std::sync::Arc;
use tokio::sync::Notify;

use super::super::SelfLearningMemory;

/// Identity of one backfill: the cache generation plus the addresses of the
/// distinct backends involved. An aliased handle contributes one address.
pub(super) type BackfillKey = (u64, Option<usize>, Option<usize>);

#[derive(Default)]
struct State {
    /// The backfill currently reading, if any.
    running: Option<(BackfillKey, Arc<Notify>)>,
    /// Number of flights that performed their reads.
    completed: u64,
    /// Identity of the most recently completed flight.
    last_completed: Option<BackfillKey>,
}

/// Single-flight gate for cold-corpus backfills.
///
/// The slot is guarded by a `parking_lot` mutex (never held across an `.await`)
/// and waiters park on a [`Notify`], so a leader that is dropped — including a
/// cancelled task — still releases the gate.
#[derive(Default)]
pub(crate) struct BackfillFlights {
    state: Mutex<State>,
}

impl BackfillFlights {
    /// Join the running flight for `key`, or take the lead.
    ///
    /// Returns a [`BackfillLeader`] when this caller must perform the reads, and
    /// `None` once a flight for the same identity has performed them.
    pub(super) async fn join_or_lead(self: &Arc<Self>, key: BackfillKey) -> Option<BackfillLeader> {
        loop {
            let (done, completed_before) = {
                let mut state = self.state.lock();
                match state.running.as_ref() {
                    Some((running_key, done)) if *running_key == key => {
                        (Arc::clone(done), state.completed)
                    }
                    _ => {
                        let done = Arc::new(Notify::new());
                        state.running = Some((key, Arc::clone(&done)));
                        return Some(BackfillLeader {
                            flights: Arc::clone(self),
                            key,
                            done,
                            finished: false,
                        });
                    }
                }
            };

            // Register interest before re-checking, so a flight that finishes
            // between the check and the await still wakes this waiter.
            let notified = done.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            let still_running = {
                let state = self.state.lock();
                matches!(state.running.as_ref(), Some((running_key, _)) if *running_key == key)
            };
            if still_running {
                notified.await;
            }

            {
                let state = self.state.lock();
                let completed_for_this_key =
                    state.last_completed == Some(key) && state.completed > completed_before;
                if completed_for_this_key {
                    return None;
                }
            }

            // The flight ended without performing its reads (a failed or
            // cancelled leader): try again rather than treating a miss as done.
        }
    }
}

/// Marks the caller in charge of one backfill's reads.
///
/// Dropping it releases the gate for the next caller. Only [`Self::complete`]
/// records that the reads actually happened, so a failed or cancelled flight is
/// retried rather than being treated as a completed backfill.
pub(super) struct BackfillLeader {
    flights: Arc<BackfillFlights>,
    key: BackfillKey,
    done: Arc<Notify>,
    finished: bool,
}

impl BackfillLeader {
    /// Report that this flight performed its reads.
    pub(super) fn complete(mut self) {
        self.finished = true;
    }
}

impl Drop for BackfillLeader {
    fn drop(&mut self) {
        {
            let mut state = self.flights.state.lock();
            let mine = matches!(
                state.running.as_ref(),
                Some((running_key, running_done))
                    if *running_key == self.key && Arc::ptr_eq(running_done, &self.done)
            );
            if mine {
                state.running = None;
                if self.finished {
                    state.completed += 1;
                    state.last_completed = Some(self.key);
                }
            }
        }
        self.done.notify_waiters();
    }
}

impl SelfLearningMemory {
    /// Identity of the current backfill: generation plus distinct backend addresses.
    fn backfill_key(&self) -> BackfillKey {
        let cache = self
            .cache_storage
            .as_ref()
            .map(|backend| Arc::as_ptr(backend).cast::<()>() as usize);
        let durable = self
            .turso_storage
            .as_ref()
            .map(|backend| Arc::as_ptr(backend).cast::<()>() as usize);
        (self.query_cache.index_generation(), cache, durable)
    }

    /// Read every configured tier once per identity, sharing concurrent callers.
    ///
    /// A tier that aliases another is read once, and a read failure stays a
    /// failed backfill: the corpus simply keeps what it had.
    pub(super) async fn backfill_from_storage(&self) {
        let Some(leader) = self
            .backfill_flights
            .join_or_lead(self.backfill_key())
            .await
        else {
            return;
        };

        let since = chrono::TimeZone::timestamp_millis_opt(&chrono::Utc, 0)
            .single()
            .unwrap_or_else(chrono::Utc::now);

        if let Some(cache) = &self.cache_storage {
            if let Ok(fetched) = cache
                .query_episodes_since(since, Some(crate::MAX_QUERY_LIMIT))
                .await
            {
                self.merge_backfilled_episodes(fetched, crate::sync::EpisodeOrigin::Cache)
                    .await;
            }
        }

        // A handle aliased by both slots must not be read a second time.
        let aliases_cache = self
            .cache_storage
            .as_ref()
            .zip(self.turso_storage.as_ref())
            .is_some_and(|(cache, durable)| Arc::ptr_eq(cache, durable));
        if let (false, Some(durable)) = (aliases_cache, self.turso_storage.as_ref()) {
            if let Ok(fetched) = durable
                .query_episodes_since(since, Some(crate::MAX_QUERY_LIMIT))
                .await
            {
                self.merge_backfilled_episodes(fetched, crate::sync::EpisodeOrigin::Durable)
                    .await;
            }
        }

        leader.complete();
    }
}

#[cfg(test)]
#[path = "backfill_tests.rs"]
mod tests;
