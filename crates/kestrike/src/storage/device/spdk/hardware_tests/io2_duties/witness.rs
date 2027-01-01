//! The storage's own word on the pass in flight, by which a hit span prints its row. The bound of
//! [`passes`](super::passes) stands beside it.
//!
//! The bound rests on a deadline of the lane's store calls that the file store does not enforce, and no naming shows a
//! call that outlasts it. The storage tells for one capture whether its pass is in flight, by
//! [`Storage::capture_side_len`], which both trees hold with one signature. The witness asks it once in each turn of an
//! open span.
//!
//! Invariants:
//!
//! - ONE-STRETCH: over a run of answers that each show one capture in flight, the time from the first to the one three
//!   ahead of the last is seen in flight, and no other time is. A start gives its pass a new counter, a pass that ended or
//!   was abandoned never flies again, and so a capture is in flight in one stretch. The storage ends a pass at the owner's
//!   turn behind the adoption of its Publish, so the last answer can stand behind the pass. That end is one try of the
//!   capture mutex in each owner's turn until one takes it. A try that the lane's hold costs, in a turn whose question
//!   finds the mutex free, puts one more answer behind the adoption. A hold that lasts over a question ends the run of
//!   answers instead, so each hold of the lane costs one such try at most, and behind an adoption the lane holds the
//!   mutex in two steps at most, the two that [`passes`](super::passes) counts into a gap. So three answers at most stand
//!   behind the adoption, and the one three ahead of the last stands ahead of it. No read that both trees hold shows the
//!   adoption or a try of the owner, so the count of two steps is a premise that the time seen rests on.
//! - NO-GUESS: the question is one try of the capture mutex. A try that finds the mutex held shows nothing, and it ends
//!   the run of answers, since the pass can have ended there. It is counted apart, and what it costs shows in the time
//!   seen.
//! - CARRIES-THE-ROW: a hit span whose time seen in flight reads the share or more prints its row whatever its bound reads,
//!   and one whose time seen falls under the share prints none. So no time is counted here that a pass may not have flown,
//!   under the premise that ONE-STRETCH names.
//! - ASKED-IN-SPAN: the witness asks in no other turn. A thread that tries the capture mutex and finds it held by the
//!   question gives up its try. Beside the owner's thread, which asks, the lane alone tries it, in the job that opens the
//!   log and in a suffix step. The log stands open ahead of a span, and a step that loses its try leaves its work to the
//!   next step, which can write the store once more. The load can leave such work behind. No hit waits for it and none is
//!   refused by it. The watch's reading of the owner's report ([`Turn::checkpoint`](super::tenure::Turn::checkpoint))
//!   tries the same mutex once in each serving turn, in the load and in every span, one of fills included, on both trees,
//!   and no count shows it.

use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{CaptureError, Storage};

/// The passes that `storage` started so far, each under the next counter from one on, and none where a try finds the
/// capture mutex held or the captures ended. It asks once for each, so it is asked where no pass is timed.
pub(super) fn started(storage: &Storage<TestPlatform>) -> Option<u32> {
    let answer = |count| storage.capture_side_len(count).map(drop);
    let current = |count: &u32| answer(*count) != Err(CaptureError::Superseded);
    let count = (0..).find(current)?;
    matches!(answer(count), Ok(()) | Err(CaptureError::Idle)).then_some(count)
}

/// What a witness's answers showed over a span.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Shown {
    /// The time seen in flight.
    pub(super) flown_us: u64,
    /// The longest stretch in which no pass was seen in flight.
    pub(super) unseen_us: u64,
    /// The longest time from the first to the last answer that showed one capture, whatever the questions between them
    /// found, and none where no answer showed a capture. It is the distance between two answers and the length of no
    /// pass: a pass starts ahead of its first answer, its last answer can stand ahead of the adoption of its Publish or
    /// behind it, and a span's close can cut it short. No row stands by it.
    pub(super) shown_us: Option<u64>,
    /// The questions asked, and those of them whose try found the capture mutex held.
    pub(super) asked: u64,
    pub(super) held: u64,
}

/// The answers of a run that can stand behind the adoption of their pass's Publish, as ONE-STRETCH counts them: the last,
/// and one for each of the lane's two steps.
const BEHIND: u32 = 3;

#[derive(Default)]
pub(super) struct Witness {
    /// The capture that the next question names: the one behind the last that ended.
    capture: u32,
    /// The capture that was last seen in flight.
    flying: Option<u32>,
    /// The instant up to which a pass was seen in flight last, or the span's begin.
    seen_us: u64,
    /// The instants of the last [`BEHIND`] answers of the run that shows the capture flying, the oldest first, and the
    /// run's answers so far.
    recent: [u64; BEHIND as usize],
    answers: u32,
    /// The capture that an answer showed last, and the instant of its first answer.
    first: Option<(u32, u64)>,
    shown: Shown,
}

impl Witness {
    /// Starts a span at `at_us`.
    pub(super) fn begun(at_us: u64) -> Self {
        Self {
            seen_us: at_us,
            ..Self::default()
        }
    }

    /// Asks the storage at `at_us` for the pass behind the last one that ended, by `ask`, its answer for a capture. `named`
    /// is the capture that the owner's report names, whose pass has ended.
    ///
    /// # Errors
    ///
    /// The storage's answer where it is the last that the storage gives: its captures are closed or poisoned.
    pub(super) fn turn(
        &mut self,
        at_us: u64,
        named: u32,
        ask: impl FnOnce(u32) -> Result<(), CaptureError>,
    ) -> Result<(), CaptureError> {
        // An ended pass whose own answer a held mutex hid is behind the capture asked once the report names it.
        self.capture = self.capture.max(named.saturating_add(1));
        self.read(at_us, ask(self.capture))
    }

    /// One answer of the storage for the capture asked: `Ok` where its pass is in flight.
    pub(super) fn read(
        &mut self,
        at_us: u64,
        answer: Result<(), CaptureError>,
    ) -> Result<(), CaptureError> {
        self.shown.asked += 1;
        if answer.is_ok() {
            let (capture, first_us) = self.first.unwrap_or((self.capture, at_us));
            let first_us = if capture == self.capture {
                first_us
            } else {
                at_us
            };
            self.first = Some((self.capture, first_us));
            let shown_us = at_us.saturating_sub(first_us);
            let longest = (self.shown.shown_us).map_or(shown_us, |longest| longest.max(shown_us));
            self.shown.shown_us = Some(longest);
        }
        match answer {
            Ok(()) if self.flying == Some(self.capture) => {
                // The answer that leaves the last three stands ahead of the adoption: the time up to it is seen.
                let [oldest, ahead, last] = self.recent;
                self.recent = [ahead, last, at_us];
                self.answers += 1;
                if self.answers > BEHIND {
                    self.shown.flown_us += oldest.saturating_sub(self.seen_us);
                    self.seen_us = oldest;
                }
            }
            Ok(()) => {
                let unseen_us = at_us.saturating_sub(self.seen_us);
                self.shown.unseen_us = self.shown.unseen_us.max(unseen_us);
                self.flying = Some(self.capture);
                (self.seen_us, self.recent, self.answers) = (at_us, [at_us; BEHIND as usize], 1);
            }
            // The pass can have ended behind the last answer, so the next one begins a stretch of its own.
            Err(CaptureError::Unavailable) => {
                self.shown.held += 1;
                self.flying = None;
            }
            // The capture asked was the last to start, and its pass ended.
            Err(CaptureError::Idle) => self.capture = self.capture.saturating_add(1),
            Err(CaptureError::Poisoned | CaptureError::Closed) => return answer,
            // The capture asked is yet to start, or its pass was abandoned.
            Err(_) => {}
        }
        Ok(())
    }

    /// What the answers showed of a span that ends at `at_us`.
    pub(super) fn shown(&self, at_us: u64) -> Shown {
        let last_us = at_us.saturating_sub(self.seen_us);
        Shown {
            unseen_us: self.shown.unseen_us.max(last_us),
            ..self.shown
        }
    }
}
