//! The hit span of a tenure: the load, the span at the tape's times and the reading behind its close, one step for each
//! turn of the tenure's watch.
//!
//! Invariants:
//!
//! - BEHIND-THE-LOAD: the span asks the tenure for its passes behind the end of the load's last fill, and it opens at the
//!   second of two namings that follow. So the load runs under no pass and with the log closed, and no fill of it stands
//!   in flight inside the span. A pass that started ahead of the load's end voids the span.
//! - NO-FILL: a get that misses ends the span ahead of the fill that would answer it, so the span changes no membership
//!   and its hits share the owner with the passes alone.
//! - ENDS-INSIDE: the span closes at a reading behind the end of its last request, so each of its samples ends inside it.
//! - ONE-READING: the front is stepped in both calls of a serving turn, so a request ends at the client's first read behind
//!   the owner's send of its reply. The passes and the storage's word are read behind the duties' turn alone, once in each
//!   serving turn: the bound's allowance is of a whole serving turn, which two readings would cut in two, and the storage
//!   ends a pass inside the duties' turn, where a second question would show it a part of a turn longer.
//! - SHIPPED-POLL: a span opens only on a thread whose helpers' pools are polled as a shipped build polls them. The
//!   default of a test build waits at a poll for a running job, and a span over it would time that wait.
//! - ONE-PHASE: the samples file holds the span's requests as the phase `steady`, from which the judge reads the row. The
//!   judge asks for all five phases, so the other four stand in the file with no row.

use serde_json::Value;

use super::super::cell::ops::Outcome;
use super::super::cell::owner::Cut;
use super::super::cell::samples::{Samples, unwritten};
use super::super::cell::tape::Header;
use super::super::cell::timed::{Row, Sample};
use super::super::io2::tenure::Counted;
use super::client::Objects;
use super::front::Front;
use super::passes::{Passes, Requests};
use super::rows::HIT;
use super::span::{Load, PHASE, Spanned};
use super::tenure::Turn;
use super::witness::started;
use crate::storage::WAIT_RECOVERY;

/// Where the span stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Loads,
    /// The load ended, and no naming that takes a span came since.
    Loaded,
    Plays,
    /// The span closed, and its bound waits for the next naming.
    Closed,
    Over,
}

/// The rows of a run and what its client asks them by.
#[derive(Clone, Copy)]
pub(super) struct Played<'r> {
    /// The tape's load rows.
    pub(super) load: &'r [Row],
    /// The span's rows, by [`hits`](super::span::hits).
    pub(super) hits: &'r [Row],
    pub(super) objects: Objects<'r>,
    /// The most requests that stand at once.
    pub(super) flights: usize,
}

pub(super) struct HitSpan<'r> {
    played: Played<'r>,
    stage: Stage,
    front: Front<'r>,
    passes: Passes,
    samples: Samples,
    /// The span's requests that ended, by their ends.
    counts: Counted,
    /// The rows that the samples file took. The front counts a request's end ahead of its row, so a miss, which is
    /// written nowhere, and a row that a full file refuses leave fewer rows than ends.
    written: u64,
    /// Whether a call of the watch, up to the span's opening, read that a poll of a helpers' pool waits for a running job.
    waits: Option<bool>,
    /// The serving turns so far, and the first of them that read a capture policy of the duties.
    turns: u64,
    policed: Option<u64>,
    /// The instant of the load's begin.
    load_from: u64,
    /// The first reading behind the step in which the front's load ended, by which the client had taken the last fill's
    /// acknowledgement.
    fills_at: Option<u64>,
    /// The passes that started ahead of the load's end, the load's refused fills, the length of its phase and the end of
    /// its last fill from its begin.
    loaded: Option<(u32, u64, [u64; 2])>,
    /// The owner's report as [`Spanned::reported`] holds it.
    reported: [Value; 2],
    cut: Option<Cut>,
}

/// What a hit span left.
pub(super) struct Left {
    pub(super) span: Spanned,
    pub(super) samples: Samples,
    /// The capture that the owner's report named last. The tenure's captures count from one.
    pub(super) used: u32,
    /// Whether a call of the watch, up to the span's opening, read that a poll of a helpers' pool waits for a running job.
    pub(super) waits: Option<bool>,
}

impl<'r> HitSpan<'r> {
    /// A span that starts with the load. Its samples file opens with `header` and the run's name, and holds at most
    /// `limit` bytes.
    ///
    /// # Errors
    ///
    /// The cut of a header line that the file does not take.
    pub(super) fn new(
        played: Played<'r>,
        (header, run, limit): (&Header, &str, u64),
    ) -> Result<Self, Cut> {
        let mut samples = Samples::bounded(limit);
        samples.header(header, run)?;
        Ok(Self {
            stage: Stage::Loads,
            front: Front::load(played.load, played.objects, played.flights),
            played,
            passes: Passes::default(),
            samples,
            counts: Counted::default(),
            written: 0,
            waits: None,
            turns: 0,
            policed: None,
            load_from: 0,
            fills_at: None,
            loaded: None,
            cut: None,
            reported: [Value::Null, Value::Null],
        })
    }

    /// One call of the watch. `clock` never goes back. Returns whether the span is over, from which on a call does
    /// nothing. A cut ends it, and stands in what the span leaves. The load, the wait for an opening and the wait behind
    /// the close have no bound here: the caller stops the tenure at a time of its own.
    pub(super) fn turn(
        &mut self,
        turn: &Turn<'_, '_>,
        clock: &mut dyn FnMut() -> Option<u64>,
    ) -> bool {
        if self.stage == Stage::Over {
            return true;
        }
        if let Err(cut) = self.stepped(turn, clock) {
            self.cut = Some(cut);
            self.stage = Stage::Over;
        }
        let over = self.stage == Stage::Over;
        if over {
            self.reported[1] = (turn.reported)();
        }
        over
    }

    fn stepped(
        &mut self,
        turn: &Turn<'_, '_>,
        clock: &mut dyn FnMut() -> Option<u64>,
    ) -> Result<(), Cut> {
        // A helpers' pool keeps what the switch read at its start, so one reading of it that is on stands to the opening.
        if matches!(self.stage, Stage::Loads | Stage::Loaded) {
            self.waits = Some(self.waits == Some(true) || WAIT_RECOVERY.get());
        }
        // The load has its phase from the first turn on, since no turn ahead of it reads the clock.
        if self.stage == Stage::Loads && self.samples.whole() {
            let at_us = clock().ok_or_else(|| Cut::new("clock"))?;
            self.samples.begin("load", at_us, None)?;
            self.load_from = at_us;
        }
        let (samples, written) = (&mut self.samples, &mut self.written);
        let mut take = |sample: Sample| match sample.outcome {
            Outcome::Miss => Err(Cut::new(format!(
                "steady: the get of key {} missed, and the hit span sends no fill",
                sample.key
            ))),
            _ => samples.take(sample).map(|()| *written += 1),
        };
        // A front whose rows have ended turns the client alone, which keeps its session.
        let ended = (self.front).step(&mut turn.client.borrow_mut(), clock, &mut take);
        if self.stage == Stage::Plays {
            self.counts = self.front.counts();
        }
        let ended = ended?;
        // The load's last fill has ended once the front says so. The load's phase closes at a later reading: behind the
        // duties' turn, and once the storage counts its passes. So the first reading behind this step is kept apart.
        if self.stage == Stage::Loads && ended && self.fills_at.is_none() {
            self.fills_at = Some(clock().ok_or_else(|| Cut::new("clock"))?);
        }
        // The call ahead of the duties' turn reads what the owner just sent and no more: see ONE-READING.
        if !turn.behind {
            return Ok(());
        }
        // A span that opens in this call begins at the clock's next reading, and the report is read ahead of it.
        let reported = (self.stage == Stage::Loaded).then(|| (turn.reported)());
        let at_us = clock().ok_or_else(|| Cut::new("clock"))?;
        self.passes.turn(at_us, turn);
        self.turns += 1;
        if self.policed.is_none() && turn.captures.refused.is_some() {
            self.policed = Some(self.turns);
        }
        self.stage = match self.stage {
            Stage::Loads if ended => match started(turn.storage) {
                None => Stage::Loads,
                Some(passes) => {
                    let phase_us = at_us.saturating_sub(self.load_from);
                    let from_us = self.load_from;
                    let fills_us =
                        (self.fills_at).map_or(phase_us, |at_us| at_us.saturating_sub(from_us));
                    let refused = self.front.counts().fills_refused;
                    self.loaded = Some((passes, refused, [phase_us, fills_us]));
                    turn.passes.set(true);
                    self.samples.end(at_us)?;
                    Stage::Loaded
                }
            },
            Stage::Loaded if self.policed.is_none() => Stage::Loaded,
            Stage::Loaded if self.passes.opens().map_err(Cut::new)? => {
                if self.waits == Some(true) {
                    return Err(Cut::new(
                        "steady: a helpers' pool waits for its running job",
                    ));
                }
                self.reported[0] = reported.into();
                let begin_us = self.passes.open(Requests::Hits).map_err(Cut::new)?;
                self.samples.begin(PHASE, begin_us, None)?;
                let Played {
                    hits,
                    objects,
                    flights,
                    ..
                } = self.played;
                self.front = Front::tape((hits, begin_us), objects, flights);
                Stage::Plays
            }
            Stage::Plays if ended => {
                self.samples.end(self.passes.close())?;
                Stage::Closed
            }
            Stage::Closed if self.passes.whole() => {
                for (phase, command_us) in [
                    ("saturation", None),
                    ("restart", Some(at_us)),
                    ("refill", Some(at_us)),
                ] {
                    self.samples.begin(phase, at_us, command_us)?;
                    self.samples.end(at_us)?;
                }
                Stage::Over
            }
            stage => stage,
        };
        Ok(())
    }

    /// What the span leaves, over or not. A cut leaves its phase open behind the rows that the span took ahead of it.
    pub(super) fn left(mut self) -> Left {
        let cut = match self.stage {
            Stage::Over => self.cut,
            stage => Some(Cut::new(format!(
                "the tenure ended while the span {stage:?}"
            ))),
        };
        let written = self.samples.rows();
        let cut = match cut {
            Some(cut) => Some(unwritten(cut, written)),
            None => written.err(),
        };
        Left {
            span: Spanned {
                row: HIT,
                flight: self.passes.flight(),
                counts: self.counts,
                rows: self.written,
                cut,
                reported: self.reported,
                part: self.passes.part(),
                load: self.loaded.map(
                    |(passes_ahead, fills_refused, [phase_us, fills_ended_us])| Load {
                        policy_turn: self.policed,
                        passes_ahead,
                        fills_refused,
                        phase_us,
                        fills_ended_us,
                    },
                ),
            },
            samples: self.samples,
            used: self.passes.named(),
            waits: self.waits,
        }
    }
}
