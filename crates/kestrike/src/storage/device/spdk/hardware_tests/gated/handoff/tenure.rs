//! The handoff's part of the first host's tenure: it takes the command's ask, has the standby named, states the boundary
//! and delivers the sealed request to the owner's own inbox.
//!
//! Invariants:
//!
//! - ARMED-ONLY: [`TENURE`] holds nothing unless [`arming`] installed a tenure on the owner's thread. Each seam then reads
//!   that thread-local and goes on: a serving turn once, and the duties' build and the serving's close once a tenure.
//! - SLOT-FREE: from the tenure's first Publish until its planned exit runs, no elective pass starts. The Publish of the
//!   exit's drain so finds a checkpoint slot free, where an elective pass could have taken the last one.
//! - VIEWED-FIRST: the request leaves behind the end of a view that the duties submitted behind the designation. That view
//!   can have ended with an error, so its end does not show that the duties saw the standby. The duties read a view of
//!   their own behind a request and admit no transfer to a standby that it does not enroll: that request ends with no
//!   transfer and the cycle with no result.
//! - STATED-FIRST: the request leaves behind the owner's record of its boundary. An owner whose record did not publish
//!   sends none.
//! - EXPIRES: a request leaves ahead of the ask's own end. Behind that end the command that asked has given up, and a `fill`
//!   can have added a row. The standby can stay named then, and the owner serves on.
//! - ONE-OWNER: one tenure of the armed thread takes the handoff. A second owner that is set up on the thread while the
//!   tenure stands armed ends in a panic where its duties are built.
//! - NO-REENTRY: a turn borrows the slot to its end. So the closure that builds the turn's view, and each callback that the
//!   store, the publication or the inbox can run on the thread meanwhile, may neither borrow the slot through a seam of this
//!   module nor drop the [`Arming`]: a second borrow and that drop each panic inside the turn.

use std::cell::RefCell;
use std::num::NonZeroU32;
use std::sync::Arc;

use super::super::super::cell::commands::told;
use super::super::super::cell::exercise::record_name;
use super::super::super::cell::inputs::Base;
use super::super::super::cell::measure::{clock_us, inside};
use super::super::super::cell::owner::FORM;
use super::super::super::cell::state;
use super::super::instants::{ASK_PERIOD_US, line, recorded};
use super::super::reading::launched;
use super::super::successor;
use super::acts::{Acts, standby};
use super::faults::{Faults, Taken, planted};
use super::records::{ASK, Ask, HANDOFF, Handoff, Of};
use crate::bind::OwnerLock;
use crate::failover::planned::{Deadline, Kind, PlannedRequest, RequestKey, Sequence, encode};
use crate::failover::records::{NamedCheckpoint, ShardRecord, StatedLimits};
use crate::failover::report::ExitOperation;
use crate::host::duties::Composes;
use crate::host::lane::{LANE_HOOK, PASS_HOOK, Point};
use crate::host::link::{Inbound, Request};
use crate::host::{Inputs, Link};
use crate::net;
use crate::storage::NextStart;
use crate::storage::next_start_fixture::Composition;
use crate::storage::store::Key;

/// The host key that the exercise's requests are sealed under. The owner's process seals and opens them itself.
const HOST_KEY: [u8; 32] = [0x68; 32];

/// What one serving turn of the owner shows the handoff.
pub(crate) struct Turn<'t> {
    /// The turn's reading of the turn clock, in microseconds.
    pub(crate) now_us: u64,
    /// The views that the duties submitted.
    pub(crate) views: u64,
    /// Whether a planned exit of the duties runs.
    pub(crate) exits: bool,
    /// Where the owner's transfer stands.
    pub(crate) transfer: Option<net::Handoff>,
    /// The session of the accepted open.
    pub(crate) session: Option<u64>,
    pub(crate) lock: &'t OwnerLock,
    pub(crate) inputs: &'t Inputs,
    pub(crate) link: &'t Link,
}

enum Step {
    /// No ask of this tenure was found.
    Waits,
    Names(Ask, Acts),
    /// The standby was designated while the duties had submitted this many views.
    Named(Ask, Acts, u64),
    Sends(Ask, Acts, Request),
    Over,
}

/// The tenure of the start `ordinal` of `base`'s cycle.
pub(super) struct Tenure {
    base: Base,
    ordinal: u64,
    step: Step,
    looked_us: u64,
    views: u64,
    exits: bool,
    landed: bool,
    /// Whether an owner took the request intake.
    owned: bool,
    faults: Arc<Faults>,
    limits: StatedLimits,
}

thread_local! {
    static TENURE: RefCell<Option<Tenure>> = const { RefCell::new(None) };
}

/// Takes the thread's tenure and its two hooks away at its drop, and tells there why the fault's record did not publish. The
/// lane has ended by then, which took its own hook from the thread as it started.
#[must_use = "the thread's tenure is removed when this guard drops"]
pub(super) struct Arming(std::marker::PhantomData<*const ()>);

impl Drop for Arming {
    fn drop(&mut self) {
        let tenure = TENURE.take();
        PASS_HOOK.set(None);
        LANE_HOOK.set(None);
        if let Some(why) = tenure.and_then(|tenure| tenure.faults.unpublished()) {
            told(format_args!("{why}"));
        }
    }
}

/// `arming` has the owner that runs on the calling thread take a handoff's ask.
///
/// # Panics
///
/// If the thread holds a tenure or another hook of the pass or of the lane, which then stand as they stood.
pub(super) fn arming(base: &Base, ordinal: u64, limits: StatedLimits) -> Arming {
    let hooked = PASS_HOOK.get().is_some() || LANE_HOOK.get().is_some();
    let free = armed(|_| ()).is_none() && !hooked;
    assert!(
        free,
        "a second handoff, or another hook of the pass or of the lane"
    );
    TENURE.set(Some(Tenure {
        base: base.clone(),
        ordinal,
        step: Step::Waits,
        looked_us: 0,
        views: 0,
        exits: false,
        landed: false,
        owned: false,
        faults: planted(base),
        limits,
    }));
    PASS_HOOK.set(Some(&holds));
    Arming(std::marker::PhantomData)
}

fn armed<T>(read: impl FnOnce(&Tenure) -> T) -> Option<T> {
    TENURE.with_borrow(|tenure| tenure.as_ref().map(read))
}

/// The hook of the pass (SLOT-FREE).
fn holds(point: Option<Point>, named: Option<NamedCheckpoint>) -> bool {
    let published = named.is_some_and(|named| named.units > 0);
    point == Some(Point::Idle) && published && armed(|tenure| !tenure.exits) == Some(true)
}

/// The request intake of an armed tenure's duties. The request's own deadline bounds the exit.
///
/// # Panics
///
/// If an owner of the armed thread took it before (ONE-OWNER).
pub(crate) fn requests() -> Option<(RequestKey, Deadline)> {
    let cap = Deadline::new(u64::MAX).expect("a nonzero cap");
    TENURE.with_borrow_mut(|tenure| {
        let tenure = tenure.as_mut()?;
        let owned = std::mem::replace(&mut tenure.owned, true);
        assert!(!owned, "a second owner on the thread of an armed handoff");
        Some((RequestKey::derive(&HOST_KEY), cap))
    })
}

struct Next(Composition);

impl Composes for Next {
    fn next_start(&mut self) -> NextStart<'_> {
        self.0.start()
    }
}

/// The composition that the duties ask for beside a request intake. They read it for a planned restart, and the one
/// request that a handoff sends is a transfer.
pub(crate) fn next_start() -> Option<Box<dyn Composes>> {
    armed(|_| Box::new(Next(Composition::fixture((4, 9), 1 << 25))) as Box<dyn Composes>)
}

/// Whether the tenure ended by the transfer that it was asked for: the store acknowledged it, or the lane reached its store
/// write, behind the exit's own drain. The serving then closed with no stop request ahead of it.
pub(crate) fn withdrew() -> bool {
    armed(|tenure| tenure.landed || tenure.faults.reached()) == Some(true)
}

/// The armed tenure's ordinal and the views that its duties had submitted at its last turn, which the cases read.
pub(super) fn standing() -> Option<(u64, u64)> {
    armed(|tenure| (tenure.ordinal, tenure.views))
}

/// `turned` is the handoff's part of a serving turn, behind the duties' own.
pub(crate) fn turned<'t>(turn: impl FnOnce() -> Turn<'t>) {
    TENURE.with_borrow_mut(|tenure| {
        if let Some(tenure) = tenure {
            tenure.turned(&turn());
        }
    });
}

impl Tenure {
    fn turned(&mut self, turn: &Turn<'_>) {
        (self.views, self.exits) = (turn.views, turn.exits);
        self.landed |= turn.transfer == Some(net::Handoff::Committed);
        let late = |ask: &Ask| !inside(clock_us(), ask.ends_us);
        self.step = match std::mem::replace(&mut self.step, Step::Over) {
            Step::Names(ask, acts) | Step::Named(ask, acts, _) | Step::Sends(ask, acts, _)
                if late(&ask) =>
            {
                self.refused(&ask, &acts, "the ask's end has passed".to_owned())
            }
            Step::Waits => self.look(turn),
            Step::Names(ask, mut acts) => match acts.turned(turn.lock) {
                Ok(false) => Step::Names(ask, acts),
                Ok(true) => Step::Named(ask, acts, turn.views),
                Err(why) => self.refused(&ask, &acts, why),
            },
            // One view is outstanding at a time, so the second one submitted behind the designation follows the end of
            // the first.
            Step::Named(ask, acts, at) if turn.views < at.saturating_add(2) => {
                Step::Named(ask, acts, at)
            }
            Step::Named(ask, acts, _) => match self.sealed(&ask, &acts, turn) {
                Ok(request) => Step::Sends(ask, acts, request),
                Err(why) => self.refused(&ask, &acts, why),
            },
            Step::Sends(ask, acts, request) => {
                match turn.link.inbox.deliver(Inbound::Request(request)) {
                    true => Step::Over,
                    false => Step::Sends(ask, acts, request),
                }
            }
            Step::Over => Step::Over,
        };
    }

    /// `look` reads the state directory for an ask, at most once in [`ASK_PERIOD_US`]. An ask of another launch or
    /// session is none, and neither is an entry that does not read: the command that waits for the answer tells it.
    fn look(&mut self, turn: &Turn<'_>) -> Step {
        let due = turn.now_us.saturating_sub(self.looked_us) >= ASK_PERIOD_US;
        let Some(session) = turn.session.filter(|_| due) else {
            return Step::Waits;
        };
        self.looked_us = turn.now_us;
        let (base, ordinal) = (&self.base, self.ordinal);
        let ask = recorded::<Ask>(&base.state, ASK, ordinal, base)
            .ok()
            .flatten();
        let own = |ask: &Ask| Some(&ask.of) == Of::own(base, ordinal, session).as_ref();
        let Some(ask) = ask.filter(own) else {
            return Step::Waits;
        };
        match standby(turn.inputs.holder().volume.as_str(), &ask.standby) {
            Some(standby) => Step::Names(ask, Acts::of(standby, self.limits, turn.inputs.bounds())),
            None => Step::Waits,
        }
    }

    /// `sealed` publishes the owner's record of `ask` and returns the request that the record stands ahead of, sealed for
    /// the tenure that the shard record names.
    fn sealed(&self, ask: &Ask, acts: &Acts, turn: &Turn<'_>) -> Result<Request, String> {
        let (mut client, shard) = crate::soak::store::reconciler_client(turn.lock)?;
        let read = client.read::<ShardRecord>(Key::Shard(shard));
        let record = *read.map_err(|error| format!("{error:?}"))?.value();
        if record.standby != Some(successor::host()) {
            return Err("the shard record names no standby behind its designation".to_owned());
        }
        self.publish(ask, acts, None)?;
        if let Some(transfer) = ask.transfer {
            let of = ask.of.clone();
            self.faults.give(Taken { of, transfer });
        }
        let request = PlannedRequest {
            kind: Kind::Transfer {
                target: successor::host(),
            },
            operation: ExitOperation::new([1; 16]).expect("a nonzero operation"),
            sequence: Sequence::of(1, 1),
            shard,
            generation: record.generation,
            attempts: record.attempts,
            owner: record.owner,
            deadline_us: NonZeroU32::new(ask.limit_us).ok_or("a limit of 0 us")?,
        };
        let sealed = encode(&request, &RequestKey::derive(&HOST_KEY));
        Request::new(&sealed).ok_or_else(|| "the request passes the inbox's length".to_owned())
    }

    fn publish(&self, ask: &Ask, acts: &Acts, refused: Option<String>) -> Result<(), String> {
        let record = Handoff {
            of: ask.of.clone(),
            standby: ask.standby.clone(),
            boundary: ask.boundary.clone(),
            tries: acts.tries(),
            refused,
            left: None,
        };
        let name = record_name(HANDOFF, self.ordinal);
        state::publish(&self.base.state, &name, line(&record).as_bytes())
            .map_err(|error| format!("{name}: {:?}", error.kind()))
    }

    /// The owner sends no request and serves on.
    fn refused(&self, ask: &Ask, acts: &Acts, why: String) -> Step {
        told(format_args!("the handoff: {why}"));
        if let Err(unpublished) = self.publish(ask, acts, Some(why)) {
            told(format_args!("{unpublished}"));
        }
        Step::Over
    }
}

impl Of {
    /// `own` names the start `ordinal` of `base`'s cycle under `session`, or `None` where its start record does not read.
    pub(super) fn own(base: &Base, ordinal: u64, session: u64) -> Option<Self> {
        Some(Self::of_record(
            base,
            ordinal,
            (launched(&base.state, ordinal)?, session),
        ))
    }

    /// [`Of::own`] of the start whose record has the SHA-256 `started`.
    pub(super) fn of_record(base: &Base, ordinal: u64, (started, session): (String, u64)) -> Self {
        Self {
            form: FORM,
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal,
            started,
            session,
        }
    }
}
