//! The storage's own word on the pass in flight, a second witness of a span's share beside the bound of
//! [`passes`](super::passes).
//!
//! The bound rests on a deadline of the lane's store calls that the file store does not enforce, and no naming shows a
//! call that outlasts it. The storage tells for one capture whether its pass is in flight, by
//! [`Storage::capture_side_len`], which both trees hold with one signature. The witness asks it once a turn.
//!
//! Invariants:
//!
//! - SHOWN-AT-BOTH-ENDS: the witness counts the time between two of its readings only where both show one capture in
//!   flight. A capture has one pass, so that pass stood in flight for all of that time. The storage ends a pass at the
//!   owner's turn behind the adoption of its Publish, so the count holds up to that turn for each pass.
//! - NO-GUESS: the question is one try of the capture mutex. A try that finds the mutex held says nothing of the pass: it
//!   is no reading, the next one stands in its place, and the count of such turns is kept apart.
//! - WITHHOLDS-ALONE: a span whose witness shows less time than its bound prints no row, and no span prints one on the
//!   witness's word.

use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{CaptureError, Storage};

#[derive(Default)]
pub(super) struct Witness {
    /// The capture that the next question names: the one behind the last that ended.
    asked: u32,
    /// The last reading that showed a pass in flight, with its capture.
    flying: Option<(u64, u32)>,
    /// The time that the readings showed since [`begin`](Self::begin).
    shown_us: u64,
    /// The turns since then whose try found the capture mutex held.
    contended: u64,
}

impl Witness {
    /// Asks `storage` at `at_us` for the pass behind the last one that ended. `named` is the capture that the owner's
    /// report names, whose pass has ended.
    pub(super) fn turn(&mut self, at_us: u64, storage: &Storage<TestPlatform>, named: Option<u32>) {
        self.asked = self.asked.max(named.unwrap_or(0).saturating_add(1));
        self.read(at_us, storage.capture_side_len(self.asked).map(drop));
    }

    /// One answer of the storage for the capture asked: `Ok` where its pass is in flight.
    pub(super) fn read(&mut self, at_us: u64, answer: Result<(), CaptureError>) {
        match answer {
            Ok(()) => {
                if let Some((since_us, capture)) = self.flying
                    && capture == self.asked
                {
                    self.shown_us += at_us.saturating_sub(since_us);
                }
                self.flying = Some((at_us, self.asked));
            }
            Err(CaptureError::Unavailable) => self.contended += 1,
            Err(refused) => {
                self.flying = None;
                // The capture asked was the last to start, and its pass ended. Any other refusal is of one yet to start.
                if refused == CaptureError::Idle {
                    self.asked = self.asked.saturating_add(1);
                }
            }
        }
    }

    /// Counts from `at_us` on, the instant of the last reading.
    pub(super) fn begin(&mut self, at_us: u64) {
        (self.shown_us, self.contended) = (0, 0);
        // A last reading that gave no answer leaves an earlier one standing.
        self.flying = self.flying.map(|(_, capture)| (at_us, capture));
    }

    /// The time that the readings showed a pass in flight for, and the turns that gave none.
    pub(super) fn shown(&self) -> (u64, u64) {
        (self.shown_us, self.contended)
    }
}
