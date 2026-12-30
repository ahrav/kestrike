//! The hold of a capture pass, or of its Publish, at an instant of a crash exercise, with what the owner's record
//! states of that pass, and the record of the checkpoint that a start's recovery loaded.
//!
//! Invariants:
//!
//! - ONE-ORDERED-PASS: the passes of an armed tenure run as the duties start them until the duties' read names a
//!   checkpoint of the tenure. From then on a pass starts behind a command's [`Order::Start`] alone, and one such
//!   order is taken a tenure. Behind the hold's release, and behind an ordered pass that ended short of its
//!   instant, published or abandoned, no pass starts. An order whose pass has nothing to capture stands: the duties
//!   defer a pass over a journal with no record behind the current checkpoint (`CeilingNeedsChange`).
//! - OWNER-SERVES: a hold stops the pass and no turn of the owner. The hook of the pass returns at once, and at the
//!   two instants of the Publish the store lane's thread alone waits.
//! - LANE-ENDS-HELD: the end of the tenure ends a hold of the lane's thread ahead of the lane's join, and the held
//!   job then unwinds with no further store request. So a tenure that ends at `publish-submitted` leaves the store
//!   as a kill there leaves it.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use super::super::cell::exercise::record_name;
use super::super::cell::ops::Op;
use super::super::cell::owner::FORM;
use super::instants::{Turn, end, line};
use crate::failover::records::NamedCheckpoint;
use crate::host::lane::{LANE_HOOK, PASS_HOOK, Point};

/// The [`Point`] at which a pass stands, as the owner's record words it. A start arms a hold at each but `Idle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Stage {
    Idle,
    WalkDone,
    UnitWritten,
    UnitsVerified,
    PublishSubmitted,
    PublishCommitted,
}

impl Stage {
    pub(crate) const HELD: [Self; 5] = [
        Self::WalkDone,
        Self::UnitWritten,
        Self::UnitsVerified,
        Self::PublishSubmitted,
        Self::PublishCommitted,
    ];

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::WalkDone => "walk-done",
            Self::UnitWritten => "unit-written",
            Self::UnitsVerified => "units-verified",
            Self::PublishSubmitted => "publish-submitted",
            Self::PublishCommitted => "publish-committed",
        }
    }

    /// Whether the hold stands on the store lane's thread, which an inline lane has none of.
    pub(crate) fn on_lane(self) -> bool {
        matches!(self, Self::PublishSubmitted | Self::PublishCommitted)
    }

    fn of(point: Point) -> Self {
        match point {
            Point::Idle => Self::Idle,
            Point::WalkDone => Self::WalkDone,
            Point::UnitWritten(_) => Self::UnitWritten,
            Point::UnitsVerified => Self::UnitsVerified,
            Point::PublishSubmitted => Self::PublishSubmitted,
            Point::PublishCommitted(_) => Self::PublishCommitted,
        }
    }
}

/// What a command's ask orders of the armed tenure's pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Order {
    /// Starts the tenure's one ordered pass, which holds at the armed instant.
    Start,
    /// Ends the hold: the pass goes on to its end.
    Release,
}

/// A checkpoint by the name the shard record gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Named {
    pub(crate) slot: u32,
    pub(crate) session: u64,
    pub(crate) capture: u32,
    pub(crate) units: u32,
}

impl From<NamedCheckpoint> for Named {
    fn from(named: NamedCheckpoint) -> Self {
        let NamedCheckpoint {
            slot,
            session,
            capture,
            units,
        } = named;
        Self {
            slot,
            session,
            capture,
            units,
        }
    }
}

/// The member `pass` of the owner's record, which an owner armed at one of the pass's instants states alone.
///
/// `stage` is null while the pass moves between two of its points, and `unit` stands beside `unit-written` alone:
/// the stage's units below it are written and read back. `ahead` is the checkpoint of this tenure that the store
/// named ahead of the ordered pass, and with no pass ordered the one it names. `published` is the checkpoint that
/// the ordered pass committed: at `publish-committed` by the read that the lane's store write returned, ahead of
/// the duties' adoption of it. `removal` is null while no invalidation stands taken and not acknowledged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Passing {
    pub(crate) stage: Option<Stage>,
    pub(crate) unit: Option<u32>,
    pub(crate) ahead: Option<Named>,
    pub(crate) published: Option<Named>,
    pub(crate) removal: Option<Removal>,
}

/// An invalidation from the turn on which the owner took it until its acknowledgment ends a flight of the same act.
/// The wire can end its flight with no answer while the owner still holds it, as it does beside a held lane, so the
/// key and the version stand here and not in the record's `in_flight` alone. `persisted` states whether the
/// removal's journal record lies below the persisted prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Removal {
    pub(crate) key: u64,
    pub(crate) version: u64,
    pub(crate) persisted: bool,
}

impl Passing {
    /// Whether the member states what a hold at `stage` writes.
    pub(super) fn stands_at(&self, stage: Stage) -> bool {
        let unit = match stage {
            Stage::UnitWritten => self.unit.is_some_and(|unit| unit > 0),
            _ => self.unit.is_none(),
        };
        unit && self.stage == Some(stage)
            && self.ahead.is_some()
            && self.published.is_some() == (stage == Stage::PublishCommitted)
            && self.ahead != self.published
    }
}

/// Where the armed tenure stands with its one ordered pass.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The duties' read has named no checkpoint of the tenure.
    #[default]
    First,
    /// The duties' read named one, and no order was taken.
    Waiting,
    /// An order was taken, and its pass has not left `idle`.
    Ordered,
    /// The ordered pass runs, short of its instant.
    Running,
    /// The pass stands at the armed instant: the owner's turns move it no further, or the lane's thread waits.
    Held,
    /// The hold was released, or the ordered pass ended short of its instant.
    Over,
}

/// What the two hooks keep between their calls. `named` is the last checkpoint of the tenure that the duties' read
/// named, `ahead` the one it named at the order, and `committed` the one that the ordered pass's Publish returned.
#[derive(Default)]
struct Standing {
    step: Step,
    point: Option<Point>,
    named: Option<Named>,
    ahead: Option<Named>,
    committed: Option<Named>,
    ended: bool,
}

/// The state of the hold, which the owner's thread and the lane's share.
struct Gate {
    armed: Stage,
    standing: Mutex<Standing>,
    moved: Condvar,
}

impl Gate {
    fn standing(&self) -> MutexGuard<'_, Standing> {
        (self.standing.lock()).unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs on the owner's thread once a turn, ahead of the pass's transition, and returns whether the turn makes
    /// none. While the lane's thread holds, the pass waits for its completion by itself.
    fn turned(&self, point: Option<Point>, named: Option<Named>) -> bool {
        let mut standing = self.standing();
        let at = point.map(Stage::of);
        let idle = at == Some(Stage::Idle);
        standing.point = point;
        standing.named = named.or(standing.named);
        standing.step = match standing.step {
            Step::First if idle && standing.named.is_some() => Step::Waiting,
            Step::Ordered | Step::Running if at == Some(self.armed) => Step::Held,
            Step::Ordered if !idle => Step::Running,
            Step::Running if idle => Step::Over,
            step => step,
        };
        match standing.step {
            Step::First | Step::Ordered | Step::Running => false,
            Step::Waiting => true,
            Step::Held => !self.armed.on_lane(),
            Step::Over => idle,
        }
    }

    /// Runs on the lane's thread. It notes what a Publish of the ordered pass committed, and where `point` is the
    /// armed instant it holds the thread until the release or the tenure's end. The end unwinds the job, so a hold
    /// ahead of the store write leaves that write unmade.
    fn reached(&self, point: Point) {
        let mut standing = self.standing();
        if standing.step == Step::First {
            return;
        }
        if let Point::PublishCommitted(named) = point {
            standing.committed = Some(named.into());
        }
        if Stage::of(point) != self.armed || standing.step == Step::Over {
            return;
        }
        standing.step = Step::Held;
        while standing.step == Step::Held && !standing.ended {
            standing = (self.moved.wait(standing)).unwrap_or_else(PoisonError::into_inner);
        }
        if standing.step == Step::Held {
            drop(standing);
            std::panic::resume_unwind(Box::new(()));
        }
    }
}

/// The pass of a tenure that was armed at `armed`, as the tenure's watch holds it on the owner's thread.
pub(super) struct Pass {
    gate: Arc<Gate>,
    /// The invalidation in flight, by key and version, with the count of INVALIDATEs the owner held as it took off.
    flight: Option<((u64, u64), usize)>,
    /// The last invalidation that the owner took and has not acknowledged, with the journal's end read on that turn
    /// or behind it. The owner appends the removal's record in the call that takes the INVALIDATE, so the record
    /// lies below that end. The pattern's sender sends no act behind one with no acknowledgment, so one stands.
    taken: Option<((u64, u64), Option<u64>)>,
    acked: u64,
    recorded: bool,
}

impl Pass {
    pub(super) fn new(armed: Stage) -> Self {
        let gate = Gate {
            armed,
            standing: Mutex::default(),
            moved: Condvar::new(),
        };
        Self {
            gate: Arc::new(gate),
            flight: None,
            taken: None,
            acked: 0,
            recorded: false,
        }
    }

    /// Arms the two seams of the calling thread, the owner's. The lane's start takes the second one from it. The
    /// two hooks stay allocated for the process's life, one pair an armed tenure.
    pub(super) fn plant(&self) {
        let gate = Arc::clone(&self.gate);
        PASS_HOOK.set(Some(Box::leak(Box::new(
            move |point, named: Option<NamedCheckpoint>| gate.turned(point, named.map(Named::from)),
        ))));
        let gate = Arc::clone(&self.gate);
        LANE_HOOK.set(Some(Box::leak(Box::new(move |point| gate.reached(point)))));
    }

    /// Takes what [`Pass::plant`] left on the calling thread.
    pub(super) fn uproot() {
        PASS_HOOK.set(None);
        LANE_HOOK.set(None);
    }

    /// Ends a hold of the lane's thread for good (LANE-ENDS-HELD).
    pub(super) fn end(&self) {
        self.gate.standing().ended = true;
        self.gate.moved.notify_all();
    }

    /// The armed instant on each turn on which the pass holds there and [`Pass::record`] has not run.
    pub(super) fn unrecorded(&self) -> Option<Stage> {
        let holds = self.gate.standing().step == Step::Held;
        (!self.recorded && holds).then_some(self.gate.armed)
    }

    pub(super) fn record(&mut self) {
        self.recorded = true;
    }

    /// Takes `order` and returns `true`, or `false` for a start ahead of the tenure's first named checkpoint,
    /// which stands for a later turn. A start behind another one, and a release with no hold, change nothing.
    pub(super) fn ordered(&self, order: Order) -> bool {
        let mut standing = self.gate.standing();
        match (order, standing.step) {
            (Order::Start, Step::First) => return false,
            (Order::Start, Step::Waiting) => {
                (standing.step, standing.ahead) = (Step::Ordered, standing.named);
            }
            (Order::Release, Step::Held) => {
                standing.step = Step::Over;
                self.gate.moved.notify_all();
            }
            _ => {}
        }
        true
    }

    /// Notes on each turn the invalidation that the owner took. An INVALIDATE leaves the client no earlier than the
    /// turn behind its start, so the count at the flight's first turn holds none of it.
    pub(super) fn note_removal(&mut self, turn: &Turn<'_>) {
        let act = (turn.acts.flight)
            .filter(|request| request.op == Op::Invalidate)
            .map(|request| (request.key, request.version));
        let flown = self.flight.map(|(act, _)| act);
        if flown != act {
            // One act flies at a time, so a count that rose as this flight ended counts this act.
            let acked = turn.acts.acked > self.acked;
            self.taken = (self.taken).filter(|(taken, _)| !acked || Some(*taken) != flown);
            self.flight = act.map(|act| (act, turn.held_invalidations));
        }
        self.acked = turn.acts.acked;
        if let Some((act, held_before)) = self.flight
            && turn.held_invalidations > held_before
            && self.taken.is_none_or(|(taken, _)| taken != act)
        {
            self.taken = Some((act, None));
        }
        if let Some((_, behind @ None)) = &mut self.taken {
            *behind = turn.storage.with_suffix(|log| end(log)).ok();
        }
    }

    /// The record's member for a turn whose journal is persisted below `persisted`.
    pub(super) fn stated(&self, persisted: u64) -> Passing {
        let standing = self.gate.standing();
        let ahead = standing.ahead.or(standing.named);
        let moved = standing.named.filter(|named| Some(*named) != ahead);
        let removal = self.taken.map(|((key, version), behind)| Removal {
            key,
            version,
            persisted: behind.is_some_and(|behind| behind <= persisted),
        });
        Passing {
            stage: match standing.step {
                Step::Held if self.gate.armed.on_lane() => Some(self.gate.armed),
                _ => standing.point.map(Stage::of),
            },
            unit: match standing.point {
                Some(Point::UnitWritten(unit)) => Some(unit),
                _ => None,
            },
            ahead,
            published: standing.committed.or(moved),
            removal,
        }
    }
}

/// The record `cell-loaded.<ordinal>`, which stands beside each accepted open of a gated start. `checkpoint` is
/// the one that the start's recovery loaded, and null for a start that opened cold or fresh.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Loaded {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    pub(crate) checkpoint: Option<Named>,
}

impl Loaded {
    pub(super) const KIND: &'static str = "loaded";

    /// The record's name and its text for start `ordinal` of `(run, cycle)`.
    pub(super) fn of(
        (run, cycle, ordinal): (&str, u64, u64),
        checkpoint: Option<NamedCheckpoint>,
    ) -> (String, String) {
        let record = Self {
            form: FORM,
            run: run.to_owned(),
            cycle,
            ordinal,
            checkpoint: checkpoint.map(Named::from),
        };
        (record_name(Self::KIND, ordinal), line(&record))
    }
}
