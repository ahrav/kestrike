//! A pass instant holds the tenure's capture pass, or the lane thread at the pass's Publish, while the owner's turn
//! keeps serving. The hooks here are what the two test-build seams of `host` read: the pass's hook at the head of
//! the duties' capture turn, and the lane's hook ahead of and behind a Publish's store write. The watch of the
//! tenure shares their state, lets one pass go for each ask and states the pass in the owner's record.
//!
//! Invariants:
//!
//! - FIRST-PUBLISH-FREE: no hook holds until a Publish of the tenure committed, so the tenure's first Publish and
//!   the open behind it run as they do with no instant.
//! - IDLE-UNTIL-ASKED: behind that Publish the idle pass is held unless an ask is owed a pass. An ask is owed one
//!   pass, the first that ends its walk.
//! - ONE-HOLD: a pass let go holds at the instant's stage until an ask releases it, and at no later stage.
//! - SERVES-THROUGH: a hold parks no thread of the owner's turn. The pass's hook ends the pass's turn and returns,
//!   and the lane's hook waits on the lane thread.
//! - LANE-ENDS-UNWOUND: a lane hold that the tenure's end finds standing ends by unwinding its job, which the lane
//!   contains, so a Publish held ahead of its store write sends no request behind the tenure's end.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use super::super::cell::ops::Op;
use super::instants::{Checkpoint, Instant, Want};
use super::ops::Acts;
use crate::host::lane::hold::{self, Point, Stage};

/// The word of the idle pass in a record.
pub(crate) const IDLE: &str = "idle";

/// What the owner's record states of the pass of a tenure that a pass instant armed.
///
/// `stage` is the word of the stage the hooks last showed: [`IDLE`], or a pass instant's word. `unit` is the index
/// of the unit written and read back at `unit-written`. `held` reads whether the pass or the lane stands held at
/// `stage`, and `turns` counts the owner's turns that ended under that hold. `reached` reads whether the pass that
/// was last let go was held at the instant's stage, and stays `true` behind a release. `before` is the checkpoint
/// the store named when the pass was let go, and `committed` the one the pass's Publish committed: the checkpoint
/// its returned read names, or the one the owner's view of the shard record names in `before`'s place.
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

/// An invalidation that the wire took and the owner did not acknowledge. `persisted` reads whether the removal's
/// journal record lies inside the persisted prefix: the journal's end, sampled on the turn on which the record
/// entered the log, lies at or below the prefix. It reads `false` while no record of the removal entered the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Removal {
    pub(crate) key: u64,
    pub(crate) version: u64,
    pub(crate) persisted: bool,
}

/// What the hooks and the watch of one tenure share.
#[derive(Debug, Default)]
struct State {
    /// The tenure's passes that ended unpublished, as the last turn's end counted them.
    unpublished: u64,
    /// `unpublished` on the turn the running pass first stood with every unit verified.
    proved: Option<u64>,
    /// A Publish of the tenure committed.
    published: bool,
    /// An ask is owed a pass that has not ended its walk.
    owed: bool,
    /// A pass let go for an ask has not come back idle.
    running: bool,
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
        self.held = self.published && armed == instant && !self.released;
        self.reached |= self.held;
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

/// The pass's hook of a tenure armed with `armed`. A pass that stood with every unit verified and came back idle
/// with no pass counted unpublished meanwhile committed its Publish: the duties count every pass that ends
/// unpublished on the turn that ends it, ahead of the turn that shows the idle pass.
fn pass_hook(holds: Arc<Holds>, armed: Instant) -> hold::PassHook {
    Box::new(move |stage| {
        let mut state = holds.state();
        match stage {
            Stage::Idle => {
                if let Some(proved) = state.proved.take() {
                    state.published |= proved == state.unpublished;
                }
                state.shown(IDLE, None);
                state.running &= state.owed;
                state.held = state.published && !state.owed;
            }
            Stage::WalkDone => {
                state.owed = false;
                state.stands(armed, Instant::WalkDone, None);
            }
            Stage::UnitWritten(unit) => state.stands(armed, Instant::UnitWritten, Some(unit)),
            Stage::UnitsVerified => {
                let unpublished = state.unpublished;
                state.proved.get_or_insert(unpublished);
                state.stands(armed, Instant::UnitsVerified, None);
            }
        }
        state.held
    })
}

/// The lane's hook of a tenure armed with `armed`. It notes the checkpoint a Publish committed behind the tenure's
/// first, and waits at the instant's point until an ask releases the hold or the tenure ends.
fn lane_hook(holds: Arc<Holds>, armed: Instant) -> hold::LaneHook {
    Box::new(move |point| {
        let mut state = holds.state();
        let instant = match point {
            Point::Submitted => Instant::PublishSubmitted,
            Point::Committed(named) => {
                if state.published {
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
    /// The record of the standing hold is published.
    recorded: bool,
    taken: Option<Taken>,
}

/// An invalidation from the turn the wire took it: the acknowledgments counted when it was last taken, whether it
/// is the act in flight, the journal's sequence number when the watch first read it for this act, and the
/// journal's end on the first turn that read a higher one.
struct Taken {
    key: u64,
    version: u64,
    acked: u64,
    in_flight: bool,
    seq: Option<u64>,
    end: Option<u64>,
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

    /// Ends one turn: takes the count of the passes that ended unpublished and counts the turn of a standing
    /// hold. It returns whether a hold at the instant's stage stands whose record is yet to be published.
    pub(super) fn turn(&mut self, unpublished: u64) -> bool {
        let mut state = self.holds.state();
        state.unpublished = unpublished;
        if state.held {
            state.turns += 1;
        }
        let word = self.armed.word();
        state.held && state.stage.is_some_and(|(stage, _)| stage == word) && !self.recorded
    }

    pub(super) fn recorded(&mut self) {
        self.recorded = true;
    }

    /// Does what an ask wants and returns whether it is done. `Pass` lets one pass go once a Publish of the tenure
    /// committed and `named`, the checkpoint of the tenure that the owner's view names, is the last one committed;
    /// while a pass let go has not come back idle it changes nothing. `Release` ends the hold of the pass let go.
    pub(super) fn wanted(
        &mut self,
        want: Want,
        named: impl FnOnce() -> Option<Checkpoint>,
    ) -> bool {
        let mut state = self.holds.state();
        match want {
            Want::Record => {}
            Want::Pass if state.running => {}
            Want::Pass => {
                let named = named();
                let latest =
                    named.is_some() && state.committed.is_none_or(|last| named == Some(last));
                if !state.published || !latest {
                    return false;
                }
                (state.before, state.committed) = (named, None);
                (state.owed, state.running, state.released) = (true, true, false);
                state.reached = false;
                self.recorded = false;
            }
            Want::Release => {
                state.released = true;
                self.holds.wake.notify_all();
            }
        }
        true
    }

    /// The pass as a record states it. `named` is the checkpoint of the tenure that the owner's view names, which
    /// the record takes as committed once it differs from `before` and no returned read named one.
    pub(super) fn passing(&self, named: Option<Checkpoint>) -> Passing {
        let mut state = self.holds.state();
        if state.committed.is_none() && state.before.is_some() && named != state.before {
            state.committed = named;
        }
        let (stage, unit) = state.stage.unwrap_or((IDLE, None));
        Passing {
            stage: stage.to_owned(),
            unit,
            held: state.held,
            turns: state.turns,
            reached: state.reached,
            before: state.before,
            committed: state.committed,
        }
    }

    /// Ends the tenure's holds: a lane held at a point unwinds its job (LANE-ENDS-UNWOUND).
    pub(super) fn ended(&self) {
        self.holds.state().ended = true;
        self.holds.wake.notify_all();
    }

    /// Follows the invalidation in flight among `acts` at one turn's end. `journal` reads the journal's next
    /// sequence number and its end under one try of the capture mutex, and runs only while an invalidation is in
    /// flight whose removal's record is unseen. The watch first reads the journal on the turn the wire takes the
    /// invalidation, ahead of its first frame; where that try fails, a later first read can stand behind the
    /// record, which then reads as not persisted.
    pub(super) fn follow(&mut self, acts: Acts, journal: impl FnOnce() -> Option<(u64, u64)>) {
        let flight = (acts.flight).filter(|request| request.op == Op::Invalidate);
        let flying = |taken: &Taken| {
            flight
                .is_some_and(|request| (request.key, request.version) == (taken.key, taken.version))
        };
        // The flight of the standing invalidation ended: an acknowledgment counted since the wire took it is its
        // own, since the wire holds one act in flight.
        if let Some(taken) = self
            .taken
            .as_mut()
            .filter(|taken| taken.in_flight && !flying(taken))
        {
            taken.in_flight = false;
            if acts.acked > taken.acked {
                self.taken = None;
            }
        }
        if let Some(request) = flight {
            match self.taken.as_mut().filter(|taken| flying(taken)) {
                // The standing invalidation is sent again.
                Some(taken) if !taken.in_flight => {
                    (taken.in_flight, taken.acked) = (true, acts.acked)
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
                    });
                }
            }
        }
        let unseen = |taken: &&mut Taken| taken.in_flight && taken.end.is_none();
        let Some(taken) = self.taken.as_mut().filter(unseen) else {
            return;
        };
        let Some((seq, end)) = journal() else {
            return;
        };
        match taken.seq {
            None => taken.seq = Some(seq),
            Some(first) if seq > first => taken.end = Some(end),
            Some(_) => {}
        }
    }

    /// The invalidation that stands taken and not acknowledged, against the journal's persisted prefix.
    pub(super) fn removal(&self, persisted: u64) -> Option<Removal> {
        self.taken.as_ref().map(|taken| Removal {
            key: taken.key,
            version: taken.version,
            persisted: taken.end.is_some_and(|end| end <= persisted),
        })
    }
}
