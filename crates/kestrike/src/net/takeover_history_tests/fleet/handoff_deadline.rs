//! A thread-local case sets the deadline of each request of the planned handoff's deploy phase, in rounds. After
//! the gate halts on the handoff's second resume, the case delivers follow-up requests under that deadline to the
//! outgoing owner.
//!
//! - UNARMED: with `CASE` unset, [`deadline_us`] returns [`DEADLINE_US`], [`settled`] returns true and
//!   `Fleet::hand_again` returns at once.
//! - OWN-RUNS: Entries that use the scenario's own deadline require `CASE` to be unset ([`refuse_armed`]).
//! - BEHIND-THE-HALT: `Fleet::hand_again` schedules the first follow-up request [`FIRST_ROUNDS`] rounds after the
//!   round in which a deploy phase's outcome first reads `Halted` with `ResumedTwice`.

use std::cell::Cell;
use std::num::NonZeroU32;

use crate::failover::planned::{Kind, PlannedRequest, RequestKey, Sequence, encode};
use crate::failover::report::ExitOperation;
use crate::failover::rollout::{Reason, State};
use crate::failover::zone_loop::sources::{Delivery, RequestSink};

use super::super::ROUND_US;
use super::Fleet;
use super::hosts::{HANDED, host_key};
use super::waves::DEADLINE_US;

/// `FIRST_ROUNDS` is the delay between `Fleet::hand_again` observing the `ResumedTwice` halt and the first
/// follow-up request.
const FIRST_ROUNDS: u64 = 20;
/// `AGAIN_ROUNDS` is the interval between two follow-up requests.
const AGAIN_ROUNDS: u64 = 60;
/// `SETTLE_ROUNDS` is the time a run continues after its last follow-up request.
const SETTLE_ROUNDS: u64 = 80;
/// `STARTED_S` is the issuer start of the follow-up requests' sequences.
const STARTED_S: u32 = 1_000;

#[derive(Debug, Clone, Copy)]
struct Case {
    deadline_us: NonZeroU32,
    /// `again` counts the follow-up requests scheduled after a `ResumedTwice` halt.
    again: u32,
    /// `handed` counts the follow-up requests delivered.
    handed: u32,
    /// `due` holds the next follow-up round. `Fleet::hand_again` first sets it when it observes the `ResumedTwice`
    /// halt.
    due: Option<u64>,
}

thread_local! {
    static CASE: Cell<Option<Case>> = const { Cell::new(None) };
}

#[must_use = "the deadline case disarms when the guard drops"]
pub(crate) struct Armed(std::marker::PhantomData<*const ()>);

impl Armed {
    /// Arms a case on the calling thread. The case applies a deadline of `rounds` rounds to each deploy request
    /// and to `again` follow-up requests after a `ResumedTwice` halt.
    ///
    /// # Panics
    ///
    /// `Armed::deadline` panics if the calling thread already has an armed case, `rounds` is zero, or the deadline
    /// exceeds `u32::MAX` microseconds.
    pub(crate) fn deadline(rounds: u32, again: u32) -> Self {
        assert!(CASE.get().is_none(), "a deadline case is armed already");
        let us = u64::from(rounds).checked_mul(ROUND_US);
        let deadline_us = us
            .and_then(|us| u32::try_from(us).ok())
            .and_then(NonZeroU32::new)
            .expect("a deadline of one round or more that a request's field holds");
        CASE.set(Some(Case {
            deadline_us,
            again,
            handed: 0,
            due: None,
        }));
        Self(std::marker::PhantomData)
    }
}

impl Drop for Armed {
    fn drop(&mut self) {
        CASE.set(None);
    }
}

pub(crate) fn refuse_armed(entry: &str) {
    assert!(
        CASE.get().is_none(),
        "a deadline case is armed, and {entry} stands for a run under the scenario's own deadline"
    );
}

/// Returns the deadline, in microseconds, that each request of the planned handoff's deploy phase carries.
pub(super) fn deadline_us() -> u32 {
    CASE.get()
        .map_or(DEADLINE_US, |case| case.deadline_us.get())
}

/// Returns true when the run may settle under the armed case: before a round reads the halt, or once every
/// follow-up request is delivered and [`SETTLE_ROUNDS`] rounds have passed since the last.
pub(super) fn settled(fleet: &Fleet<'_>) -> bool {
    let Some(case) = CASE.get() else {
        return true;
    };
    let since = fleet.round - fleet.host_start;
    match case.due {
        None => true,
        Some(due) => {
            let last = due.saturating_sub(AGAIN_ROUNDS);
            case.handed >= case.again && since >= last.saturating_add(SETTLE_ROUNDS)
        }
    }
}

impl Fleet<'_> {
    /// Delivers the armed case's next follow-up request to the handed cell's owner once it is due: a transfer to
    /// the standby its record names, bound to the record's tenure, under the case's deadline. The request waits
    /// for a round whose record names a standby.
    pub(super) fn hand_again(&mut self) {
        let Some(mut case) = CASE.get() else {
            return;
        };
        if case.handed >= case.again || self.hosts.is_empty() {
            return;
        }
        let since = self.round - self.host_start;
        let due = match case.due {
            Some(due) => due,
            None if self.halted_twice() => {
                let due = since.saturating_add(FIRST_ROUNDS);
                case.due = Some(due);
                CASE.set(Some(case));
                due
            }
            None => return,
        };
        let record = self.record_now(HANDED);
        let (Some(target), true) = (record.standby, since >= due) else {
            return;
        };
        let mut id = [0xD1; 16];
        id[15] = u8::try_from(case.handed + 1).expect("fewer than 256 follow-up requests");
        let request = PlannedRequest {
            kind: Kind::Transfer { target },
            operation: ExitOperation::new(id).expect("a nonzero operation"),
            sequence: Sequence::of(STARTED_S, case.handed + 1),
            shard: record.shard,
            generation: record.generation,
            attempts: record.attempts,
            owner: record.owner,
            deadline_us: case.deadline_us,
        };
        let key = RequestKey::derive(&host_key(record.owner));
        let mut sink = self.sink().expect("a handoff scenario's sink");
        let delivery = sink.deliver(record.owner, &encode(&request, &key));
        assert_eq!(
            delivery,
            Delivery::Delivered,
            "a follow-up request reaches the handed cell's owner"
        );
        case.handed += 1;
        case.due = Some(since.saturating_add(AGAIN_ROUNDS));
        CASE.set(Some(case));
    }

    /// Returns true when a deploy phase's last outcome pairs `Halted` with `ResumedTwice`.
    fn halted_twice(&self) -> bool {
        self.reconcilers.iter().any(|actor| {
            let outcome = (actor.zone_loop.as_ref()).and_then(|zone_loop| zone_loop.deployed());
            outcome.is_some_and(|outcome| {
                outcome.state == State::Halted && outcome.reason == Some(Reason::ResumedTwice)
            })
        })
    }
}
