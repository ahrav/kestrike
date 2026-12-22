//! ADOPT-ONCE: the owner adopts a terminal only under the tag of the attempt that dispatched it; a
//! terminal of an earlier attempt releases its charge and publishes nothing.
//!
//! One run starts a pool over `Helpers::start` for attempt 7, reserves a job's charge and a spare charge,
//! dispatches the job under the attempt's tag and leaves the spare undispatched. The faulted run then cancels
//! the pool before any poll; the control runs the same steps without the cancel. The owner then polls, one
//! tick a poll, until the pool is no longer busy, polls one tick more and tries one more reservation.
//!
//! The run comes in two pools. The threaded pool has one helper thread and waits at each poll for the running
//! job's terminal (`helpers::WAIT`, the default), so the terminal reaches the owner in the first poll. The parked
//! pool (`helpers::PARK`) runs the job at its dispatch and holds the terminal: the owner polls once while it is
//! held, and the test releases it to the owner only after the cancel.
//!
//! In the faulted run every poll returns nothing, the one terminal the owner receives releases the job's charge,
//! and the pool ends with no live job, no charge and no further reservation. In the control exactly one poll
//! adopts the job's output, the job's charge is released once, so the pool holds the spare alone, and the pool
//! still reserves.
//!
//! Each test reads what its run did into a value, lets the pool go, which joins its thread, and asserts
//! afterwards, so a failure ends in the test's own result line.

use super::super::test_recovery;
use super::RecoveryLimits;
use super::helpers::{Charge, Helpers, Output, PARK, Panicked};
use super::helpers_tests::job;

/// The attempt the pool starts for, and so the tag its dispatches stamp.
const ATTEMPT: u64 = 7;

/// Ticks the owner polls while the pool is busy. A threaded poll waits up to a minute for the terminal, so one
/// tick is enough on any machine that runs the helper thread within that minute.
const TICKS: usize = 4;

/// The dispatched job's charge.
fn dispatched() -> Charge {
    Charge::decode(4096)
}

/// The charge of the reservation the owner never dispatches.
fn spare() -> Charge {
    Charge::decode(1024)
}

#[unit_fixture]
fn both() -> Charge {
    Charge {
        input: dispatched().input + spare().input,
        output: dispatched().output + spare().output,
    }
}

/// What one poll returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Polled {
    Nothing,
    Freed,
    Panicked,
    /// An output no job of these tests produces.
    Foreign,
}

fn polled(helpers: &mut Helpers, received: &mut u32) -> Polled {
    let mut tick = 0;
    let output = helpers.poll(&mut tick);
    *received += tick;
    match output {
        None => Polled::Nothing,
        Some(Ok(Output::Freed)) => Polled::Freed,
        Some(Ok(_)) => Polled::Foreign,
        Some(Err(Panicked)) => Polled::Panicked,
    }
}

/// What one run did, in the order of its steps.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Run {
    /// Whether the pool holds its terminals for the test.
    parks: bool,
    /// Whether both reservations were taken and the job's dispatch was accepted.
    queued: bool,
    /// Whether a job ran, and the live jobs and charges, after the dispatch.
    at_dispatch: (bool, (u32, Charge)),
    /// The live jobs and charges after the cancel, or at the same point of a run without one.
    at_fault: (u32, Charge),
    /// A parked pool's poll while its terminal is held, with whether the job still runs after it.
    held_back: Option<(Polled, bool)>,
    /// Terminals a parked pool released to the owner.
    released: usize,
    /// What each tick's poll returned while the pool was busy.
    polls: Vec<Polled>,
    /// Terminals those polls received, adopted or stale.
    received: u32,
    /// Whether a job runs, and the live jobs and charges, once those polls ended.
    at_rest: (bool, (u32, Charge)),
    /// One more tick's poll and the terminals it received.
    idle: (Polled, u32),
    /// Whether the pool took one more reservation of the job's charge.
    reserves: bool,
}

fn run(park: bool, cancel: bool) -> Run {
    let limits = RecoveryLimits {
        helpers: 1,
        ..test_recovery()
    };
    PARK.with(|cell| cell.set(park));
    let started = Helpers::start(limits, ATTEMPT);
    PARK.with(|cell| cell.set(false));
    let mut helpers = started.expect("premise: the pool starts its helper thread");
    let parks = helpers.parked().is_some();
    let queued = helpers.reserve(dispatched())
        && helpers.reserve(spare())
        && helpers.dispatch(dispatched(), job());
    let at_dispatch = (helpers.busy(), helpers.held());
    if cancel {
        helpers.cancel();
    }
    let at_fault = helpers.held();
    let mut received = 0;
    let mut held_back = None;
    let mut released = 0;
    if parks {
        let early = polled(&mut helpers, &mut received);
        held_back = Some((early, helpers.busy()));
        if let Some((ran, landed)) = helpers.parked() {
            released = ran.len();
            landed.extend(ran.drain(..));
        }
    }
    let mut polls = Vec::new();
    while helpers.busy() && polls.len() < TICKS {
        polls.push(polled(&mut helpers, &mut received));
    }
    let at_rest = (helpers.busy(), helpers.held());
    let mut after = 0;
    let idle = (polled(&mut helpers, &mut after), after);
    let reserves = helpers.reserve(dispatched());
    drop(helpers);
    Run {
        parks,
        queued,
        at_dispatch,
        at_fault,
        held_back,
        released,
        polls,
        received,
        at_rest,
        idle,
        reserves,
    }
}

#[unit_fixture]
/// The steps both runs share up to the fault: the pool is of the kind asked for, the job is dispatched under two
/// reservations, and a parked pool hands the owner nothing while it holds the terminal.
fn premises(run: &Run, park: bool) {
    assert_eq!(
        run.parks, park,
        "premise: the pool parks its terminals only under PARK"
    );
    assert!(
        run.queued,
        "premise: the pool takes both reservations and the job's dispatch"
    );
    assert_eq!(
        run.at_dispatch,
        (true, (2, both())),
        "premise: after the dispatch one job runs and the pool holds the job's charge and the spare"
    );
    if park {
        assert_eq!(
            run.held_back,
            Some((Polled::Nothing, true)),
            "premise: a parked terminal reaches no poll before the test releases it, and its job stays running"
        );
        assert_eq!(
            run.released, 1,
            "premise: the parked pool ran the one job at its dispatch"
        );
    } else {
        assert_eq!(
            run.held_back, None,
            "premise: a threaded pool holds no terminal back"
        );
    }
}

#[unit_fixture]
/// The faulted run: the cancel comes after the dispatch and before every poll.
fn cancelled(park: bool) {
    let run = run(park, true);
    premises(&run, park);
    assert_eq!(
        run.at_fault,
        (1, dispatched()),
        "premise: the cancel releases the undispatched spare and the dispatched job keeps its charge"
    );
    assert_eq!(
        run.received, 1,
        "premise: the cancelled attempt's terminal reached the owner: {run:?}"
    );
    assert!(
        run.polls.iter().all(|poll| *poll == Polled::Nothing) && run.idle.0 == Polled::Nothing,
        "ADOPT-ONCE: a poll adopted a terminal of the cancelled attempt {ATTEMPT}: {run:?}"
    );
    assert_eq!(
        run.at_rest,
        (false, (0, Charge::default())),
        "ADOPT-ONCE: the stale terminal leaves a live job or a charge behind: {run:?}"
    );
    assert_eq!(
        run.idle.1, 0,
        "ADOPT-ONCE: a second terminal of the one job reached the owner: {run:?}"
    );
    assert!(
        !run.reserves,
        "ADOPT-ONCE: the cancelled pool took a reservation for the attempt it ended: {run:?}"
    );
}

#[unit_fixture]
/// The control: the same steps with no cancel.
fn adopted(park: bool) {
    let run = run(park, false);
    premises(&run, park);
    assert_eq!(
        run.at_fault,
        (2, both()),
        "premise: with no cancel the pool holds what it held after the dispatch"
    );
    assert_eq!(
        (run.polls.as_slice(), run.received),
        (&[Polled::Freed][..], 1),
        "ADOPT-ONCE: the attempt's own terminal is adopted by exactly one poll: {run:?}"
    );
    assert_eq!(
        run.at_rest,
        (false, (1, spare())),
        "ADOPT-ONCE: the adopted terminal releases the job's charge once and leaves the spare: {run:?}"
    );
    assert_eq!(
        run.idle,
        (Polled::Nothing, 0),
        "ADOPT-ONCE: the adopted terminal is adopted a second time: {run:?}"
    );
    assert!(
        run.reserves,
        "premise: a pool that was not cancelled still reserves: {run:?}"
    );
}

#[test]
fn a_terminal_of_a_cancelled_attempt_is_adopted_by_no_poll_and_releases_its_charge() {
    cancelled(false);
}

#[test]
fn a_parked_terminal_released_after_the_cancel_is_adopted_by_no_poll_and_releases_its_charge() {
    cancelled(true);
}

#[test]
fn a_terminal_polled_with_no_cancel_is_adopted_once_and_releases_its_charge_once() {
    adopted(false);
}

#[test]
fn a_parked_terminal_released_with_no_cancel_is_adopted_once_and_releases_its_charge_once() {
    adopted(true);
}
