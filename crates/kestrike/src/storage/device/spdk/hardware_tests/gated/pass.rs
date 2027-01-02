//! The hold of a capture pass, or of its Publish, at an instant of a crash exercise, with what the owner's record
//! states of that pass, and the record of the checkpoint that a start's warm load was given.
//!
//! Invariants:
//!
//! - ONE-ORDERED-PASS: the passes of an armed tenure run as the duties start them until the duties' read names a
//!   checkpoint of the tenure. From then on a pass starts behind a command's [`Order::Start`] alone, and one such
//!   order has its effect in a tenure. Behind the hold's release, and behind an ordered pass that ended short of its
//!   instant, published or abandoned, no pass starts. An order whose pass has nothing to capture stands: the duties
//!   defer a pass over a journal with no record behind the current checkpoint (`CeilingNeedsChange`).
//! - OWNER-SERVES: a hold stops the pass and no turn of the owner. The hook of the pass returns at once, and at the
//!   two instants of the Publish the store lane's thread alone waits.
//! - LANE-ENDS-HELD: the end of the tenure ends a hold of the lane's thread ahead of the lane's join, and the held
//!   job then unwinds with no further store request. So a tenure that ends at `publish-submitted` leaves the store
//!   as a kill there leaves it.

use std::path::Path;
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

    /// `None` for the points of a transfer and of a page request, which are none of a pass.
    fn of(point: Point) -> Option<Self> {
        Some(match point {
            Point::Idle => Self::Idle,
            Point::WalkDone => Self::WalkDone,
            Point::UnitWritten(_) => Self::UnitWritten,
            Point::UnitsVerified => Self::UnitsVerified,
            Point::PublishSubmitted => Self::PublishSubmitted,
            Point::PublishCommitted(_) => Self::PublishCommitted,
            Point::TransferSubmitted
            | Point::Transferred
            | Point::PageSubmitted(_)
            | Point::PageReturned(_) => return None,
        })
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
        Self {
            slot: named.slot,
            session: named.session,
            capture: named.capture,
            units: named.units,
        }
    }
}

/// The member `pass` of the owner's record, which an owner armed at one of the pass's instants states alone.
///
/// `stage` is null while the pass moves between two of its points, and `unit` stands beside `unit-written` alone:
/// the stage's units below it are written and read back. Beside an answer the two name the point that the last turn
/// to ask for the hold read, which the pass can have left; a hold's record alone shows that the pass stands there. The
/// answer to a release that the owner takes states neither. `ahead` is the checkpoint of this tenure that the store
/// named ahead of the ordered pass, and with no pass ordered the one it names. `published` is the checkpoint that
/// the ordered pass committed: at `publish-committed` by the read that the lane's store write returned, ahead of
/// the duties' adoption of it. `removal` is null while no invalidation stands as [`Removal`] words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Passing {
    pub(crate) stage: Option<Stage>,
    pub(crate) unit: Option<u32>,
    pub(crate) ahead: Option<Named>,
    pub(crate) published: Option<Named>,
    pub(crate) removal: Option<Removal>,
}

/// An invalidation from the turn on which the owner took it until an acknowledgment ends a flight of the same act.
/// The wire can end its flight with no answer while the owner still holds it, as it does beside a held lane, so the
/// key and the version stand here and not in the record's `in_flight` alone. They also stay where the owner
/// acknowledged with no flight open. `persisted` is true where the take appended a journal record and the journal's
/// end read on that turn lies below the persisted prefix. So it is false for a take that appended none or whose turn,
/// or the one ahead of it, read no journal, and a false value does not show the removal's record unwritten.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Removal {
    pub(crate) key: u64,
    pub(crate) version: u64,
    pub(crate) persisted: bool,
}

impl Passing {
    /// Whether an armed owner of `session` can state the member so, at a hold or beside an answer: a unit beside
    /// `unit-written` alone, checkpoints of its own session with a unit each, and a committed one that is a later
    /// capture in another slot than the one ahead of it.
    pub(super) fn stated_by(&self, session: u64) -> bool {
        let unit = match self.stage {
            Some(Stage::UnitWritten) => self.unit.is_some_and(|unit| unit > 0),
            _ => self.unit.is_none(),
        };
        let own = |named: &Named| named.session == session && named.units > 0;
        let later = |published: Named| {
            let behind =
                |ahead: Named| published.capture > ahead.capture && published.slot != ahead.slot;
            self.ahead.is_some_and(behind)
        };
        unit && self.published.is_none_or(later)
            && [self.ahead, self.published].iter().flatten().all(own)
    }

    /// Whether the member states what a hold at `stage` writes, beside [`Passing::stated_by`].
    pub(super) fn stands_at(&self, stage: Stage) -> bool {
        self.stage == Some(stage)
            && self.ahead.is_some()
            && self.published.is_some() == (stage == Stage::PublishCommitted)
    }
}

/// Where the armed tenure stands with its one ordered pass.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The duties' read has named no checkpoint of the tenure.
    #[default]
    First,
    /// The duties' read named one, and no order had its effect.
    Waiting,
    /// An order had its effect, and its pass has not left `idle`.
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
    /// none. While the lane's thread holds, the pass waits for its completion by itself. A checkpoint of no unit is
    /// none that a Publish of the tenure wrote, as the gated open reads it.
    fn turned(&self, point: Option<Point>, named: Option<Named>) -> bool {
        let mut standing = self.standing();
        let at = point.and_then(Stage::of);
        let idle = at == Some(Stage::Idle);
        standing.point = point;
        standing.named = named.filter(|named| named.units > 0).or(standing.named);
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
        if Stage::of(point) != Some(self.armed) || standing.step == Step::Over {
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

/// The last invalidation that left the client, by key and version. A flight that ended with no acknowledgment stays
/// here with `live` false, since the owner can still take a frame of it. `held` is the count of INVALIDATEs that
/// the owner held as the flight began, and `seq` the journal's next record number as the last turn read it.
struct Sent {
    act: (u64, u64),
    live: bool,
    held: usize,
    seq: Option<u64>,
}

/// The last invalidation that the owner took, until an acknowledgment ends a flight of it. The pattern's sender
/// sends no act behind one with no acknowledgment, so one stands. `end` is the journal's end on the turn of the take,
/// and `None` where the record number is not known to have risen on it: the take appended nothing, or that turn or the
/// one ahead of it read no journal. Where it rose, the owner appended the removal's record in the call that took the
/// INVALIDATE, so the record lies below that end. An append for another cause on that turn would read as the
/// removal's. The pattern makes none: no object of it expires inside a cycle, a gated pool holds each of its keys, and
/// the sender sends nothing behind an unanswered act. A wrong `true` would fail a cycle over a hit that is right, and
/// would hide no wrong one.
struct Taken {
    act: (u64, u64),
    end: Option<u64>,
}

/// What the owner's turns showed of the tenure's last invalidation, for the record's evidence of its removal.
#[derive(Default)]
pub(super) struct Removals {
    sent: Option<Sent>,
    taken: Option<Taken>,
    acked: u64,
}

/// The pass of a tenure that was armed at `armed`, as the tenure's watch holds it on the owner's thread. Its drop
/// ends a hold of the lane's thread, as [`Pass::end`] does.
pub(super) struct Pass {
    gate: Arc<Gate>,
    removals: Removals,
    /// Whether the hold's one record was published, once that was tried.
    recorded: Option<bool>,
    /// The number of the ask that stood as the hold's record was written. An order up to it was given ahead of the
    /// hold that the record shows.
    overtaken: u64,
    /// The order that the owner took and whose answer is not published yet.
    order: Option<Order>,
}

impl Removals {
    /// Notes on each turn the invalidation that the owner took. An INVALIDATE leaves the client no earlier than the
    /// turn behind its start, so the count at the flight's first turn holds none of it.
    pub(super) fn note(&mut self, turn: &Turn<'_>) {
        let act = (turn.acts.flight)
            .filter(|request| request.op == Op::Invalidate)
            .map(|request| (request.key, request.version));
        // One act flies at a time, so a count that rose as a flight ended counts that flight's act.
        let acked = turn.acts.acked > std::mem::replace(&mut self.acked, turn.acts.acked);
        if let Some(sent) = (self.sent.as_mut()).filter(|sent| sent.live && act != Some(sent.act)) {
            sent.live = false;
            if acked {
                let ended = self.sent.take().map(|sent| sent.act);
                self.taken = (self.taken.take()).filter(|taken| Some(taken.act) != ended);
            }
        }
        if let Some(act) = act {
            match &mut self.sent {
                Some(sent) if sent.act == act => sent.live = true,
                sent => {
                    *sent = Some(Sent {
                        act,
                        live: true,
                        held: turn.held_invalidations,
                        seq: None,
                    });
                }
            }
        }
        let Some(sent) = &mut self.sent else {
            return;
        };
        let fresh = (self.taken.as_ref()).is_none_or(|taken| taken.act != sent.act);
        if !fresh {
            return;
        }
        let read = (turn.storage.with_suffix(|log| (log.next_seq(), end(log)))).ok();
        let ahead = std::mem::replace(&mut sent.seq, read.map(|(seq, _)| seq));
        if turn.held_invalidations > sent.held {
            let rose = |(seq, end)| ahead.is_some_and(|ahead| seq > ahead).then_some(end);
            self.taken = Some(Taken {
                act: sent.act,
                end: read.and_then(rose),
            });
        }
    }

    /// The key and the version of the last invalidation that left the client, until an acknowledgment ends a flight
    /// of it.
    pub(super) fn sent(&self) -> Option<(u64, u64)> {
        self.sent.as_ref().map(|sent| sent.act)
    }

    /// The last invalidation that the owner took, for a turn whose journal is persisted below `persisted`.
    pub(super) fn stated(&self, persisted: u64) -> Option<Removal> {
        self.taken.as_ref().map(|taken| Removal {
            key: taken.act.0,
            version: taken.act.1,
            persisted: taken.end.is_some_and(|end| end <= persisted),
        })
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        self.end();
    }
}

impl Pass {
    pub(super) fn new(armed: Stage) -> Self {
        assert!(Stage::HELD.contains(&armed), "no hold stands at {armed:?}");
        let gate = Gate {
            armed,
            standing: Mutex::default(),
            moved: Condvar::new(),
        };
        Self {
            gate: Arc::new(gate),
            removals: Removals::default(),
            recorded: None,
            overtaken: 0,
            order: None,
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
        let held = || self.gate.standing().step == Step::Held;
        (self.recorded.is_none() && held()).then_some(self.gate.armed)
    }

    /// Notes whether the hold's record was `published`, beside the number of the ask that stood ahead of its write.
    pub(super) fn record(&mut self, published: bool, standing: u64) {
        (self.recorded, self.overtaken) = (Some(published), standing);
    }

    /// Takes the order of ask `number` and returns `true`, or `false` for a start ahead of the tenure's first named
    /// checkpoint, which stands for a later turn. A start behind another one changes nothing, and neither does a
    /// release with no published record of the hold or one that stood as the owner began that record. An order that it
    /// takes has its effect in [`Pass::answered`].
    pub(super) fn ordered(&mut self, order: Order, number: u64) -> bool {
        let released = self.recorded == Some(true) && number > self.overtaken;
        self.order = match (order, self.gate.standing().step) {
            (Order::Start, Step::First) => return false,
            (Order::Start, Step::Waiting) => Some(order),
            (Order::Release, Step::Held) => released.then_some(order),
            _ => None,
        };
        true
    }

    /// Gives the order that the owner took its effect behind its `published` answer, so no record of the hold, or
    /// of the pass ahead of its start, stands beside a pass that moved on. Behind an answer that failed no pass
    /// starts, and a hold stands to the tenure's end. An end that came first lets no order have an effect.
    pub(super) fn answered(&mut self, published: bool) {
        let mut standing = self.gate.standing();
        match self.order.take().filter(|_| published && !standing.ended) {
            Some(Order::Start) => {
                (standing.step, standing.ahead) = (Step::Ordered, standing.named);
            }
            Some(Order::Release) => {
                standing.step = Step::Over;
                self.gate.moved.notify_all();
            }
            None => {}
        }
    }

    /// Notes what the turn shows of the tenure's last invalidation, as [`Removals::note`] does.
    pub(super) fn note_removal(&mut self, turn: &Turn<'_>) {
        self.removals.note(turn);
    }

    /// The record's member for a turn whose journal is persisted below `persisted`. At an instant of the lane it
    /// states the hold while the duties' read names no later checkpoint: one that they adopted shows a completion
    /// that no hold kept back.
    pub(super) fn stated(&self, persisted: u64) -> Passing {
        let standing = self.gate.standing();
        let ahead = standing.ahead.or(standing.named);
        let moved = standing.named.filter(|named| Some(*named) != ahead);
        let removal = self.removals.stated(persisted);
        let on_lane = standing.step == Step::Held && self.gate.armed.on_lane() && moved.is_none();
        let releases = self.order == Some(Order::Release);
        let point = standing.point.filter(|_| !releases);
        Passing {
            stage: match on_lane && !releases {
                true => Some(self.gate.armed),
                false => point.and_then(Stage::of),
            },
            unit: match point {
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
/// the one that the shard record named where the start's warm load took it, and null for a start that opened cold or
/// fresh. It states what the load was given and not which slot the load read.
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

    /// Refuses a second owner of start `ordinal` where an entry of any type stands at the record's name: one owner
    /// wrote it behind its first Publish.
    pub(super) fn unwritten(dir: &Path, ordinal: u64) -> Result<(), String> {
        let name = record_name(Self::KIND, ordinal);
        match std::fs::symlink_metadata(dir.join(&name)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(format!("an owner of start {ordinal} has run: {name}")),
        }
    }

    /// The record's name and its text for start `ordinal` of `(run, cycle)`.
    pub(super) fn of(
        (run, cycle, ordinal): (&str, u64, u64),
        checkpoint: Option<Named>,
    ) -> (String, String) {
        let record = Self {
            form: FORM,
            run: run.to_owned(),
            cycle,
            ordinal,
            checkpoint,
        };
        (record_name(Self::KIND, ordinal), line(&record))
    }
}
