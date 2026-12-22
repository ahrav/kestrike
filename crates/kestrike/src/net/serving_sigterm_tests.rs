//! A serving loop under SIGTERM, and the SIGTERM action its `Serving` leaves behind.
//!
//! One schedule, run in a child process of the test executable so no other `Serving` lives beside it: a
//! non-default SIGTERM action is planted as the inherited one (a three-argument handler installed with
//! `SA_SIGINFO | SA_RESTART` and SIGUSR1 alone in its mask); the composed endpoint of `net::composed_tests`
//! streams a GET through a mock port that withholds its transmit returns, so the device holds the GET's
//! chains; a loop turns the endpoint under `Serving::start` for as long as `Serving::keep` allows, at most
//! `BOUND` turns; the owner closes while the `Serving` lives, the device then returns its chains, and the
//! `Serving` is dropped. The first test raises SIGTERM inside turn `SIGNAL_TURN`; the counterpart raises nothing.
//!
//! The restored action is read through what `sigaction` reports after the drop: the handler, the flags and
//! the mask equal the reading taken after the action was planted and before `Serving::start`. That the loop stops at
//! its first check after the signal, and that the close stays blocked while the device holds the chains and
//! reports no blocker once they returned, are premises.
//!
//! Each test computes its observations while the fixtures live, drops the fixtures, puts the child's own
//! SIGTERM action back, then asserts.

use std::time::Duration;

use crate::storage::owner_fixture::storage;

use super::composed_tests::composed;
use super::owner::Blockers;
use super::owner_tests::{key, payload};
use super::serving::Serving;

/// The module path libtest prefixes to each test of this file; with the test's name it is the test's ID.
const MODULE: &str = "net::serving_sigterm_tests";

/// Far beyond the schedule's run time, so only a SIGTERM or the turn bound ends the loop.
const LIMIT: Duration = Duration::from_secs(600);

/// The turn inside which the first test raises SIGTERM; the device holds the GET's chains by then.
const SIGNAL_TURN: u64 = 8;

/// The turns the loop runs when no SIGTERM stops it.
const BOUND: u64 = 40;

/// The flags the planted action is installed with.
const PLANTED_FLAGS: libc::c_int = libc::SA_SIGINFO | libc::SA_RESTART;

/// A SIGTERM action as comparable parts.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Action {
    handler: libc::sighandler_t,
    flags: libc::c_int,
    /// The members of the action's mask among signals 1 through 64, the signal range of aarch64 and x86-64 Linux.
    mask: Vec<libc::c_int>,
}

impl Action {
    fn of(action: &libc::sigaction) -> Self {
        // SAFETY: reads membership in a mask `sigaction` filled.
        let mask = (1..=64)
            .filter(|&signal| unsafe { libc::sigismember(&action.sa_mask, signal) } == 1)
            .collect();
        Self {
            handler: action.sa_sigaction,
            flags: action.sa_flags,
            mask,
        }
    }
}

#[unit_fixture]
/// The action `sigaction` reports for SIGTERM, or `None` when the call fails.
fn sigterm_action() -> Option<libc::sigaction> {
    // SAFETY: a zeroed `sigaction` is a valid out-parameter, and a null new action reads the disposition
    // without changing it.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        (libc::sigaction(libc::SIGTERM, std::ptr::null(), &mut action) == 0).then_some(action)
    }
}

#[unit_fixture]
/// Stands in for a handler the process inherited; the schedule never delivers a signal to it.
extern "C" fn inherited_handler(_: libc::c_int, _: *mut libc::siginfo_t, _: *mut libc::c_void) {}

#[unit_fixture]
fn inherited_handler_address() -> libc::sighandler_t {
    inherited_handler as extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void)
        as libc::sighandler_t
}

/// What one run of the schedule showed.
#[derive(Debug)]
struct Observed {
    /// Whether `sigaction` accepted the planted action.
    planted: bool,
    /// SIGTERM's action once planted, before `Serving::start`.
    inherited: Option<Action>,
    /// SIGTERM's action while the `Serving` lived.
    held: Option<Action>,
    /// Header buffers the device held at the end of turn `SIGNAL_TURN`, before any signal.
    chains_at_signal_turn: u32,
    /// `Serving::requested()` at the end of turn `SIGNAL_TURN`, before any signal.
    requested_before: bool,
    /// Whether `raise` reported the SIGTERM delivered; `None` when the schedule raised none.
    raised: Option<bool>,
    /// `Serving::requested()` once the loop ended.
    requested_after: bool,
    /// The turns the loop ran.
    served: u64,
    /// What one more `Serving::keep` answered once the loop ended.
    keeps_after: bool,
    signalled: bool,
    /// Header buffers the device held four turns after the close.
    chains_after_close: u32,
    /// The owner's blockers four turns after the close, the device still holding the chains.
    blockers_held: Option<Blockers>,
    /// Header buffers out of the pool once the device returned its chains.
    chains_after_return: u32,
    /// The owner's blockers once the device returned its chains.
    blockers_returned: Option<Blockers>,
    /// SIGTERM's action after the `Serving` was dropped.
    restored: Option<Action>,
}

#[unit_fixture]
/// Runs the schedule, raising SIGTERM inside turn `signal_at` when it names one.
fn schedule(signal_at: Option<u64>) -> Observed {
    // SAFETY: installs a handler that does nothing, with a mask `sigemptyset` initialised; a zeroed
    // `sigaction` is a valid value to fill, and `original` receives the child's own action.
    let (planted, original) = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = inherited_handler_address();
        action.sa_flags = PLANTED_FLAGS;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaddset(&mut action.sa_mask, libc::SIGUSR1);
        let mut original: libc::sigaction = std::mem::zeroed();
        (
            libc::sigaction(libc::SIGTERM, &action, &mut original) == 0,
            original,
        )
    };
    let inherited = sigterm_action().as_ref().map(Action::of);

    let storage = storage(8);
    let object = payload(40_000, 5);
    let mut c = composed(&storage, &[(key(1), 0, &object)], |_| {});
    c.withhold_returns();
    let get = c.client.get(key(1), 0, 1 << 20, c.turn * 100, 30_000_000);

    let mut serving = Serving::start(LIMIT);
    let held = sigterm_action().as_ref().map(Action::of);
    let mut served = 0;
    let mut chains_at_signal_turn = 0;
    let mut requested_before = false;
    let mut raised = None;
    while served < BOUND && serving.keep() {
        c.turn();
        served += 1;
        if let Ok(id) = get {
            while c.client.take(id).is_some() {}
        }
        if served == SIGNAL_TURN {
            chains_at_signal_turn = c.chains_held();
            requested_before = Serving::requested();
        }
        if signal_at == Some(served) {
            // SAFETY: raises SIGTERM on this thread, whose handler `Serving::start` installed.
            raised = Some(unsafe { libc::raise(libc::SIGTERM) } == 0);
        }
    }
    let requested_after = Serving::requested();
    let keeps_after = serving.keep();
    let signalled = serving.signalled();

    let _ = c.owner.close(c.turn * 100);
    c.turns(4);
    let chains_after_close = c.chains_held();
    let blockers_held = c.owner.blockers();
    // The device returns one chain per turn.
    c.port().cleanup = (0, 1);
    for _ in 0..400 {
        c.turn();
        if let Ok(id) = get {
            while c.client.take(id).is_some() {}
        }
        if c.owner.blockers().is_none() {
            break;
        }
    }
    let chains_after_return = c.chains_held();
    let blockers_returned = c.owner.blockers();

    drop(serving);
    let restored = sigterm_action().as_ref().map(Action::of);
    // SAFETY: puts back the action `sigaction` reported for this process before the plant.
    unsafe { libc::sigaction(libc::SIGTERM, &original, std::ptr::null_mut()) };
    let admitted = get.is_ok();
    drop(c);
    drop(storage);
    assert!(admitted, "premise: the active session admits the GET");
    Observed {
        planted,
        inherited,
        held,
        chains_at_signal_turn,
        requested_before,
        raised,
        requested_after,
        served,
        keeps_after,
        signalled,
        chains_after_close,
        blockers_held,
        chains_after_return,
        blockers_returned,
        restored,
    }
}

#[unit_fixture]
/// Asserts the premises both schedules share: the planted action is the inherited one, the `Serving` took
/// SIGTERM for its own handler, and the close waited for the chains the device held and no longer.
fn assert_premises(seen: &Observed) {
    assert!(
        seen.planted,
        "premise: `sigaction` accepts the planted action: {seen:?}"
    );
    let inherited = seen
        .inherited
        .as_ref()
        .expect("premise: `sigaction` reports the planted action");
    assert_eq!(
        inherited.handler,
        inherited_handler_address(),
        "premise: the inherited action runs the planted handler: {seen:?}"
    );
    assert_eq!(
        inherited.flags & PLANTED_FLAGS,
        PLANTED_FLAGS,
        "premise: the inherited action carries SA_SIGINFO and SA_RESTART: {seen:?}"
    );
    assert_eq!(
        inherited.mask,
        [libc::SIGUSR1],
        "premise: the inherited action's mask holds SIGUSR1 alone: {seen:?}"
    );
    let held = seen
        .held
        .as_ref()
        .expect("premise: `sigaction` reports the action of the live Serving");
    assert_ne!(
        held.handler, inherited.handler,
        "premise: the live Serving installed its own handler: {seen:?}"
    );
    assert!(
        seen.chains_at_signal_turn > 0,
        "premise: the device holds the GET's chains at turn {SIGNAL_TURN}: {seen:?}"
    );
    assert!(
        !seen.requested_before,
        "premise: no close request stands before any SIGTERM: {seen:?}"
    );
    assert!(
        seen.chains_after_close > 0 && seen.blockers_held.is_some(),
        "premise: the close stays blocked while the device holds the GET's chains: {seen:?}"
    );
    assert_eq!(
        (seen.chains_after_return, seen.blockers_returned),
        (0, None),
        "premise: the close reports no blocker once every chain returned: {seen:?}"
    );
}

#[unit_fixture]
/// Asserts the restored action: after the drop SIGTERM's action is the inherited one, handler, flags and mask.
fn assert_inherited_action_restored(seen: &Observed) {
    let inherited = seen
        .inherited
        .as_ref()
        .expect("premise: `sigaction` reports the planted action");
    let restored = seen
        .restored
        .as_ref()
        .expect("premise: `sigaction` reports the action after the drop");
    assert_eq!(
        restored.handler, inherited.handler,
        "the drop restores the inherited SIGTERM handler: {seen:?}"
    );
    assert_eq!(
        restored.flags, inherited.flags,
        "the drop restores the inherited action's flags, SA_SIGINFO included: {seen:?}"
    );
    assert_eq!(
        restored.mask, inherited.mask,
        "the drop restores the inherited action's mask, SIGUSR1 alone: {seen:?}"
    );
}

/// A SIGTERM raised inside turn `SIGNAL_TURN` stops the loop at its next check, the close drains the GET
/// whose chains the device held, and the drop leaves SIGTERM with the planted handler, flags and mask.
#[test]
fn a_sigterm_stops_the_loop_at_its_next_check_and_the_drop_restores_the_inherited_action() {
    let id = format!(
        "{MODULE}::a_sigterm_stops_the_loop_at_its_next_check_and_the_drop_restores_the_inherited_action"
    );
    crate::exact_child::run(&id, Duration::from_secs(120), || {
        let seen = schedule(Some(SIGNAL_TURN));
        assert_premises(&seen);
        assert_eq!(
            seen.raised,
            Some(true),
            "premise: the SIGTERM was raised: {seen:?}"
        );
        assert!(
            seen.requested_after,
            "premise: the handler recorded the close request: {seen:?}"
        );
        assert_eq!(
            seen.served, SIGNAL_TURN,
            "premise: the loop stops at its first check after the signal: {seen:?}"
        );
        assert!(
            !seen.keeps_after && seen.signalled,
            "premise: the close request holds and the loop reports the SIGTERM as its end: {seen:?}"
        );
        assert_inherited_action_restored(&seen);
    });
}

/// The same schedule with no SIGTERM: the loop runs its `BOUND` turns with no close request, the close
/// drains the GET the same way, and the drop leaves SIGTERM with the planted handler, flags and mask.
#[test]
fn a_loop_no_sigterm_reached_runs_to_its_bound_and_the_drop_restores_the_inherited_action() {
    let id = format!(
        "{MODULE}::a_loop_no_sigterm_reached_runs_to_its_bound_and_the_drop_restores_the_inherited_action"
    );
    crate::exact_child::run(&id, Duration::from_secs(120), || {
        let seen = schedule(None);
        assert_premises(&seen);
        assert_eq!(
            (seen.raised, seen.requested_after),
            (None, false),
            "premise: no SIGTERM arrived, so no close request stands: {seen:?}"
        );
        assert_eq!(
            seen.served, BOUND,
            "premise: no check stops a loop no SIGTERM reached: {seen:?}"
        );
        assert!(
            seen.keeps_after && !seen.signalled,
            "premise: the loop would run on and reports no SIGTERM: {seen:?}"
        );
        assert_inherited_action_restored(&seen);
    });
}
