//! A pass instant holds the tenure's capture pass, or the lane thread at the pass's Publish, while the owner's turn
//! keeps serving. The hooks here are what the two test-build seams of `host` read: the pass's hook at the head of
//! the duties' capture turn, and the lane's hook ahead of and behind a Publish's store write. The watch of the
//! tenure shares their state, lets one pass go for each ask and states the pass in the owner's record.
//!
//! Invariants:
//!
//! - FIRST-PUBLISH-FREE: no hook holds until a Publish of the tenure committed, which the seam of the pass shows
//!   as the duties' own count, so the tenure's first Publish and the open behind it run as they do with no instant.
//! - IDLE-UNTIL-ASKED: behind that Publish the idle pass is held unless an ask is owed a pass. An ask is owed one
//!   pass, the first that ends its walk, and an ask that finds a released pass still running stands until the
//!   idle pass. An ask that finds a Publish of the tenure unsettled, as the seam of the pass shows it beside the
//!   count, stands until a Confirm settled that Publish. The duties start the pass that an ask is owed only where
//!   the log holds a block behind the cut of the checkpoint that their read names: behind an unchanged log they
//!   defer the start, and that pass reaches no stage until the owner acknowledges an act.
//! - ONE-HOLD: a pass let go holds at the instant's stage until an ask releases it, and at no later stage.
//! - SERVES-THROUGH: a hold parks no thread of the owner's turn. The pass's hook ends the pass's turn and returns,
//!   and the lane's hook waits on the lane thread.
//! - LANE-ENDS-UNWOUND: a lane hold that the tenure's end finds standing ends by unwinding its job, which the lane
//!   contains, so a Publish held ahead of its store write sends no request behind the tenure's end.
//!
//! A lane instant holds only a threaded lane: an inline lane drops the lane's hook, so its pass let go publishes
//! with no hold and the record never shows the instant's stage.
//!
//! The two hooks share one stage, one hold and one count of turns. That holds while every point of the lane's
//! hook lies inside a pass's Publish, where the seam of the pass shows its hook nothing; a point of the lane
//! outside a Publish needs a stage and a hold of its own.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use super::super::cell::ops::Op;
use super::instants::{Checkpoint, Instant, Want};
use super::ops::Counts;
use crate::host::lane::hold::{self, Point, Stage};

/// The word of the idle pass in a record.
pub(crate) const IDLE: &str = "idle";

/// What the owner's record states of the pass of a tenure that a pass instant armed.
///
/// `stage` is the word of the stage the hooks last showed: [`IDLE`], or a pass instant's word. `unit` is the index
/// of the unit written and read back at `unit-written`. `held` reads whether the pass or the lane stands held at
/// `stage`, and `turns` counts the owner's turns that ended under that hold. `reached` reads whether the pass that
/// was last let go was held at the instant's stage, and stays `true` behind a release. `before` is the checkpoint
/// of the tenure that the owner's view of the shard record named when the pass was let go. `committed` is the one
/// the pass's Publish committed: the checkpoint its returned read names, and where no hook of the lane read one,
/// the checkpoint the owner's view names in `before`'s place once the duties count the Publish as committed. The
/// duties count a Publish whose store write returned an error as abandoned, a write that committed all the same
/// included: behind one the record names no `committed`, and no pass is let go until a Confirm settles that
/// Publish. Where the Confirm finds it committed, the duties count it: from then on the record names the
/// checkpoint the view names as `committed`, which is that pass's own, and the pass let go next starts from it.
/// `before` and such a `committed` are the owner's view of the shard record while the tenure is the checkpoint's
/// one writer, and no read of the store at the let-go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Passing {
    pub(crate) stage: String,
    pub(crate) unit: Option<u32>,
    pub(crate) held: bool,
    pub(crate) turns: u64,
    pub(crate) reached: bool,
    pub(crate) before: Option<Checkpoint>,
    pub(crate) committed: Option<Checkpoint>,
}

/// An invalidation that the wire took and the owner did not acknowledge; the record names one, the last taken.
/// `persisted` states one of three places of the removal's journal record against the persisted prefix. `true`:
/// inside it, the journal's end, sampled on the turn on which the record entered the log, lies at or below the
/// prefix. `false`: above it, or not yet in the log. Null: unknown, where the watch holds no sample of that
/// turn, where the log's sequence number rose by more than one between two reads of the flight, and where the
/// flight ended with no record seen. The watch takes a rise of the sequence number by one during the flight as
/// the removal's record: the harness sends one act at a time and the pass stands at its hold, so no other
/// writer appends in that interval. A later invalidation replaces an earlier one that stands unacknowledged, and
/// its acknowledgment clears the member: a null `removal` does not show that an earlier invalidation was
/// acknowledged, and a cycle that lands mutations under a hold samples one mutation of each kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Removal {
    pub(crate) key: u64,
    pub(crate) version: u64,
    pub(crate) persisted: Option<bool>,
}

/// Where the pass that an ask let go stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Going {
    /// No pass is let go: behind the tenure's first Publish the idle pass waits for an ask.
    #[default]
    Nowhere,
    /// An ask is owed a pass that has not ended its walk.
    Owed,
    /// The pass ended its walk and has not come back idle.
    Walked,
}

/// What the hooks and the watch of one tenure share.
#[derive(Debug, Default)]
struct State {
    /// The tenure's Publishes that committed, as the seam of the pass last showed the duties' count.
    published: u64,
    /// Whether a Publish of the tenure stood unsettled at the call of the seam that showed `published`.
    unsettled: bool,
    /// `published` when a pass was last let go.
    let_go: Option<u64>,
    going: Going,
    /// The stage the hooks last showed, with the unit's index at `unit-written`.
    stage: Option<(&'static str, Option<u32>)>,
    held: bool,
    /// An ask released the hold of the pass let go.
    released: bool,
    /// The pass that was last let go was held at the instant's stage.
    reached: bool,
    ended: bool,
    turns: u64,
    before: Option<Checkpoint>,
    /// The checkpoint that the returned read of the let-go pass's Publish named.
    committed: Option<Checkpoint>,
}

impl State {
    fn shown(&mut self, word: &'static str, unit: Option<u32>) {
        if self.stage != Some((word, unit)) {
            self.stage = Some((word, unit));
            self.turns = 0;
        }
    }

    /// Shows the stage of `instant` and holds there where the tenure is armed with it (ONE-HOLD).
    fn stands(&mut self, armed: Instant, instant: Instant, unit: Option<u32>) {
        self.shown(instant.word(), unit);
        self.held = self.published > 0 && armed == instant && !self.released;
        self.reached |= self.held;
    }

    /// Whether the duties count a Publish as committed since the pass was last let go.
    fn landed(&self) -> bool {
        self.let_go.is_some_and(|at| self.published > at)
    }
}

#[derive(Debug, Default)]
struct Holds {
    state: Mutex<State>,
    wake: Condvar,
}

impl Holds {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The pass's hook of a tenure armed with `armed`. Each call takes the duties' count of committed Publishes and,
/// from the same call, whether a Publish of the tenure stands unsettled.
fn pass_hook(holds: Arc<Holds>, armed: Instant) -> hold::PassHook {
    Box::new(move |stage, published, unsettled| {
        let mut state = holds.state();
        (state.published, state.unsettled) = (published, unsettled);
        match stage {
            Stage::Idle => {
                state.shown(IDLE, None);
                if state.going == Going::Walked {
                    state.going = Going::Nowhere;
                }
                state.held = published > 0 && state.going != Going::Owed;
            }
            Stage::WalkDone => {
                if state.going == Going::Owed {
                    state.going = Going::Walked;
                }
                state.stands(armed, Instant::WalkDone, None);
            }
            Stage::UnitWritten(unit) => state.stands(armed, Instant::UnitWritten, Some(unit)),
            Stage::UnitsVerified => state.stands(armed, Instant::UnitsVerified, None),
        }
        state.held
    })
}

/// The lane's hook of a tenure armed with `armed`. It notes the checkpoint that the Publish of a pass let go
/// committed, and waits at the instant's point until an ask releases the hold or the tenure ends.
fn lane_hook(holds: Arc<Holds>, armed: Instant) -> hold::LaneHook {
    Box::new(move |point| {
        let mut state = holds.state();
        let instant = match point {
            Point::Submitted => Instant::PublishSubmitted,
            Point::Committed(named) => {
                if state.going == Going::Walked {
                    state.committed = named.map(Checkpoint::from);
                }
                Instant::PublishCommitted
            }
        };
        state.stands(armed, instant, None);
        let held = state.held;
        while state.held && !state.released && !state.ended {
            state = (holds.wake.wait(state)).unwrap_or_else(PoisonError::into_inner);
        }
        let unwinds = held && !state.released;
        state.held = false;
        drop(state);
        if unwinds {
            // LANE-ENDS-UNWOUND. `resume_unwind` runs no panic hook, and the lane's `ran` contains the unwind.
            std::panic::resume_unwind(Box::new("the tenure ended under a held lane"));
        }
    })
}

/// `unhooked` removes the calling thread's two hooks.
pub(super) fn unhooked() {
    hold::PASS.take();
    hold::LANE.take();
}

/// The watch's part of a tenure that a pass instant armed.
pub(super) struct Pass {
    armed: Instant,
    holds: Arc<Holds>,
    /// The record of the standing hold is published, or given up behind a publication that failed.
    recorded: bool,
    taken: Option<Taken>,
}

/// An invalidation from the turn the wire took it: the acknowledgments counted when it was last taken, whether it
/// is the act in flight, the journal's sequence number at the watch's first read for this act, the journal's end
/// on the turn that read the sequence number one above it, and whether the watch cannot tell that turn.
struct Taken {
    key: u64,
    version: u64,
    acked: u64,
    in_flight: bool,
    seq: Option<u64>,
    end: Option<u64>,
    unknown: bool,
}

impl Taken {
    /// Whether the watch still looks for the turn on which the removal's record entered the log.
    fn unseen(&self) -> bool {
        self.end.is_none() && !self.unknown
    }

    /// Takes one turn's read of the journal's next sequence number and its end. The record's turn is the one
    /// that reads the number one above the first read. A turn with no read, and a number that rose by more than
    /// one between two reads, leave that turn unknown for good.
    fn sampled(&mut self, read: Option<(u64, u64)>) {
        match (read, self.seq) {
            (None, _) => self.unknown = true,
            (Some((seq, _)), None) => self.seq = Some(seq),
            (Some((seq, end)), Some(first)) if seq == first + 1 => self.end = Some(end),
            (Some((seq, _)), Some(first)) => self.unknown = seq > first,
        }
    }
}

impl Pass {
    /// The part of a watch that `instant` arms: `Some` for a pass instant.
    pub(super) fn of(instant: Option<Instant>) -> Option<Self> {
        let armed = instant.filter(|instant| instant.pass())?;
        Some(Self {
            armed,
            holds: Arc::default(),
            recorded: false,
            taken: None,
        })
    }

    pub(super) fn armed(&self) -> Instant {
        self.armed
    }

    /// Installs the two hooks on the calling thread, which runs the tenure's turns and starts its lane.
    pub(super) fn install(&self) {
        hold::PASS.set(Some(pass_hook(Arc::clone(&self.holds), self.armed)));
        hold::LANE.set(Some(lane_hook(Arc::clone(&self.holds), self.armed)));
    }

    /// Ends one turn: counts the turn of a standing hold, and returns whether a hold at the instant's stage
    /// stands whose record is yet to be published.
    pub(super) fn turn(&mut self) -> bool {
        let mut state = self.holds.state();
        if state.held {
            state.turns += 1;
        }
        let word = self.armed.word();
        state.held && state.stage.is_some_and(|(stage, _)| stage == word) && !self.recorded
    }

    pub(super) fn recorded(&mut self) {
        self.recorded = true;
    }

    /// Does what an ask wants and returns whether it is done; an ask that is not done stands for a later look.
    ///
    /// `Pass` lets one pass go once a Publish of the tenure committed, none stands unsettled and `named`, the
    /// checkpoint of the tenure that the owner's view names, is the one the store names: where the pass last let
    /// go committed, the view must have moved off that pass's `before`, to the checkpoint its returned read named
    /// where a hook read one. While a Publish whose store write returned an error stands unsettled the ask
    /// stands: the Confirm that settles it can raise the count of committed Publishes and move the view, and a pass
    /// let go ahead of it would show that rise as its own commit beside the older checkpoint as its `before`. An
    /// ask that stands while no Confirm settles the Publish ends at its asker's limit.
    /// Beside a pass let go and not released the ask changes nothing and is done, and beside a released pass that
    /// has not come back idle it stands. `Release` ends the hold of the pass let go.
    pub(super) fn wanted(
        &mut self,
        want: Want,
        named: impl FnOnce() -> Option<Checkpoint>,
    ) -> bool {
        let mut state = self.holds.state();
        match want {
            Want::Record => {}
            Want::Pass if state.going != Going::Nowhere => return !state.released,
            Want::Pass => {
                let admits = state.published > 0 && !state.unsettled;
                let Some(named) = named().filter(|_| admits) else {
                    return false;
                };
                let lags = state.landed()
                    && (Some(named) == state.before
                        || state.committed.is_some_and(|last| last != named));
                if lags {
                    return false;
                }
                (state.before, state.committed) = (Some(named), None);
                (state.going, state.let_go) = (Going::Owed, Some(state.published));
                (state.released, state.reached) = (false, false);
                // The idle pass is let go: its hold ends here, ahead of the hook's next answer.
                state.held = false;
                self.recorded = false;
            }
            Want::Release => {
                state.released = true;
                // The hooks answer for the idle pass; the hold of a pass let go ends here.
                state.held &= state.going == Going::Nowhere;
                self.holds.wake.notify_all();
            }
        }
        true
    }

    /// The pass as a record states it. `named` is the checkpoint of the tenure that the owner's view names, which
    /// the record states as committed where no returned read named one, the duties count a Publish as committed
    /// since the pass was let go and the view moved off `before`.
    pub(super) fn passing(&self, named: Option<Checkpoint>) -> Passing {
        let state = self.holds.state();
        let viewed = named.filter(|named| state.landed() && Some(*named) != state.before);
        let (stage, unit) = state.stage.unwrap_or((IDLE, None));
        Passing {
            stage: stage.to_owned(),
            unit,
            held: state.held,
            turns: state.turns,
            reached: state.reached,
            before: state.before,
            committed: state.committed.or(viewed),
        }
    }

    /// Ends the tenure's holds: a lane held at a point unwinds its job (LANE-ENDS-UNWOUND).
    pub(super) fn ended(&self) {
        self.holds.state().ended = true;
        self.holds.wake.notify_all();
    }

    /// Follows the invalidation in flight among `acts` at one turn's end. `journal` reads the journal's next
    /// sequence number and its end under one try of the capture mutex, and runs at most once a turn, only while
    /// the removal's record of a standing invalidation is unseen. The watch first reads the journal on the turn
    /// the wire takes the invalidation, ahead of its first frame, and on every later turn of the flight until the
    /// record enters the log or its place becomes unknown, the turn on which the wire gives the act up
    /// unacknowledged included where neither happened before it; a recorded end and an unknown place each stop
    /// the reads, also where the act is sent again. The place of the record is unknown where a try fails on a
    /// turn ahead of the one that saw the record, where the sequence number rose by more than one between
    /// two reads, and where the flight ended with no record seen, since no later turn is read.
    pub(super) fn follow(&mut self, acts: Counts, journal: impl FnOnce() -> Option<(u64, u64)>) {
        let flight = (acts.flight).filter(|request| request.op == Op::Invalidate);
        let flying = |taken: &Taken| {
            flight
                .is_some_and(|request| (request.key, request.version) == (taken.key, taken.version))
        };
        // One read serves the turn: the act whose flight ended on it and the act taken on it.
        let (mut journal, mut read) = (Some(journal), None);
        let mut sample = move || {
            if let Some(journal) = journal.take() {
                read = journal();
            }
            read
        };
        // The flight of the standing invalidation ended: an acknowledgment counted since the wire took it is its
        // own, since the wire holds one act in flight.
        if let Some(taken) = self
            .taken
            .as_mut()
            .filter(|taken| taken.in_flight && !flying(taken))
        {
            if acts.acked > taken.acked {
                self.taken = None;
            } else {
                if taken.unseen() {
                    taken.sampled(sample());
                }
                taken.in_flight = false;
                taken.unknown |= taken.end.is_none();
            }
        }
        if let Some(request) = flight {
            match self.taken.as_mut().filter(|taken| flying(taken)) {
                // The standing invalidation is sent again: it keeps what its earlier flight saw.
                Some(taken) if !taken.in_flight => {
                    (taken.in_flight, taken.acked) = (true, acts.acked);
                }
                Some(_) => {}
                None => {
                    self.taken = Some(Taken {
                        key: request.key,
                        version: request.version,
                        acked: acts.acked,
                        in_flight: true,
                        seq: None,
                        end: None,
                        unknown: false,
                    });
                }
            }
        }
        if let Some(taken) = self.taken.as_mut()
            && taken.in_flight
            && taken.unseen()
        {
            taken.sampled(sample());
        }
    }

    /// The invalidation that stands taken and not acknowledged, with the place of its removal's journal record
    /// against the journal's persisted prefix.
    pub(super) fn removal(&self, persisted: u64) -> Option<Removal> {
        self.taken.as_ref().map(|taken| Removal {
            key: taken.key,
            version: taken.version,
            persisted: match (taken.unknown, taken.end) {
                (true, _) => None,
                (false, Some(end)) => Some(end <= persisted),
                // Every turn since the wire took the act was read, and none saw the record enter the log.
                (false, None) => Some(false),
            },
        })
    }
}
