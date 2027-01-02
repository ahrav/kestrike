//! The count of the polling thread's turns, in the hosted client's counters, and the longest of those turns, which a snapshot states for the span that a snapshot opened.
//!
//! The cases of the count and of the gate run a polling thread over the simulated link and hold it at the gate between two turns, so each reads the handle behind a turn the fixture counted; the case of a turn's two readings runs the body on its own thread over the mock port, in the timer's scripted time. What it expects is the fixture's own: the passes the polling thread made at the gate say how many turns ended. The endpoint's row, read behind each step, says behind which turn the client holds an active session: the session and not a READY's frame, since a frame that answers an opening the session policy abandoned activates none. It submits no request.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use super::super::handle::{Handle, Shell};
use super::super::lock::SIMULATED_US;
use super::port_counts::{SIX, over_endpoints};
use super::{
    Custody, FAR_US, Gate, KEY, PROMPT, closed_then, handed, link_config, link_start, one_row,
    settled, stop_returned,
};
use crate::native::mock::{self, Counted};
use crate::net::driver::{Outcome, Refusal};

/// The count of turns is the polling thread's own: at each stalled pass it equals the passes the fixture counted at the gate, one behind each turn that ended. With no request submitted it stands above zero; a second read, through a clone and behind a pause, with no turn between, gives the same number; and each step adds exactly one, the step whose turn activates the session and the step behind it among them. Behind the stop and the thread's join a kept handle reads the fixture's last count, which holds every turn that reported and not the pass that found admission closed, and reads it again.
///
/// A count of requests reads zero here; a count of the calls of the counters, or of time, differs between the two reads with no turn between them; a count that a session's activation sets back falls at the activating step; and a count that the stop sets back, or that counts the pass that found admission closed, differs from the fixture's behind the join.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_count_of_turns_adds_one_a_turn_through_an_activation_and_stands_behind_the_stop() {
    let gate: Arc<Gate> = Arc::default();
    gate.silent.store(true, Ordering::SeqCst);
    let runtime = link_start(link_config(), None, &gate, Custody::Lent).expect("the link starts");
    let handle = runtime.handle();
    let kept = handle.clone();
    let _shut = gate.stall();
    let passes = || gate.passes.load(Ordering::SeqCst);
    let stalled = handle.counters().poll_turns;
    assert!(stalled > 0, "the turns ahead of the stall reported");
    assert_eq!(stalled, passes(), "one turn for each pass at the gate");
    thread::sleep(Duration::from_millis(2));
    assert_eq!(
        kept.counters().poll_turns,
        stalled,
        "neither a call of the counters nor a pause adds a turn"
    );
    gate.silent.store(false, Ordering::SeqCst);
    // The steps run through the first turn behind which the client holds an active session and one turn behind it. The session and not the frame: a READY that came in may answer an opening the session policy abandoned.
    let (mut stepped, mut behind, began) = (0, 0, Instant::now());
    while behind < 2 {
        assert!(
            began.elapsed() < PROMPT,
            "the client takes the owner's READY"
        );
        gate.step();
        stepped += 1;
        behind += u64::from(one_row(&handle).session.active.is_some());
        let turns = handle.counters().poll_turns;
        assert_eq!(
            (turns, passes()),
            (stalled + stepped, stalled + stepped),
            "step {stepped} added one turn, {behind} behind the activation's"
        );
    }
    gate.open();
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
    let ended = kept.counters().poll_turns;
    assert!(ended >= stalled + stepped, "the count never falls");
    assert_eq!(
        ended,
        passes(),
        "behind the join: every turn that reported, and no pass beside them"
    );
    assert_eq!(kept.counters().poll_turns, ended, "and it stands");
}

/// A TURN'S LENGTH ENDS AT ITS RETURN, over the serving loop, and ONE SNAPSHOT STATES THE COUNT AND THE LONGEST TURN FOR ONE RANGE. The gate stands behind a turn's return, where the loop makes the port's owed reclaim, its look at the port and the cases' hook, and the thread's wait stands behind the gate. With the session up, no request and an idle sleep of 100 milliseconds, the turn at the gate asks a wait of at least 50 milliseconds, which the case reads there as its premise.
///
/// The case opens a span with the thread held at the gate, where the snapshot states no longest turn: no span stood open, and none of this span's turns is counted. It then holds each of three turns 40 milliseconds at the gate, behind that turn's return, and lets the thread wait and turn again. The snapshot behind them counts three turns more and states their longest turn, which reads under the 40 milliseconds of one hold: a turn's length leaves the hold out, and neither the time behind a turn's return nor the wait ahead of the next turn is a part of it. A length that ended where the thread enters its wait reads the 40 milliseconds or more, and one that ran to the next turn's time the wait as well. The ceiling is the hold itself and no tighter, so that a host that keeps the thread off its processor for some milliseconds inside a turn fails no right runtime; the case of a turn's two readings holds the length from below.
///
/// A pass that finds admission closed is neither counted nor timed: the stop closes admission while the thread stands at the gate, the thread's next pass ends its loop, and the snapshot behind the stop states the count and the longest turn that the last snapshot ahead of it stated.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_turn_s_length_ends_at_its_return_and_holds_no_time_at_the_gate_and_no_wait() {
    const HELD: Duration = Duration::from_millis(40);
    let gate: Arc<Gate> = Arc::default();
    let runtime = settled(100_000, &gate);
    let handle = runtime.handle();
    let _shut = gate.stall();
    let (now_us, until_us) = gate.asked();
    assert!(
        until_us >= now_us + 50_000,
        "the premise: the turn at {now_us} asks to wait to {until_us}"
    );
    let opening = handle.counters_opening();
    assert_eq!(opening.poll_longest_us, None, "no span stood open");
    assert_eq!(
        handle.counters().poll_longest_us,
        None,
        "no turn is counted in the span"
    );
    for _ in 0..3 {
        thread::sleep(HELD);
        gate.step();
    }
    let held = handle.counters();
    assert_eq!(held.poll_turns, opening.poll_turns + 3);
    let longest_us = held.poll_longest_us;
    let longest_us = longest_us.expect("the span's turns returned ahead of the gate");
    assert!(
        u128::from(longest_us) < HELD.as_micros(),
        "time behind a turn's return stands in a turn's length: {longest_us}"
    );

    let stopper = handed(runtime, |runtime| runtime.stop());
    // The close refuses a get as it refuses a lend, while the polling thread still waits at the shut gate: the thread that asks for the close asks one get behind the refused lend, and the gate opens behind that get's refusal alone. On a runtime whose close holds, neither question starts a request.
    let refused = closed_then(&handle, "the stop closes admission", |asking| {
        let refused = asking.get(KEY, 0, asking.now_us() + FAR_US);
        refused.err().map(|refused| refused.cause)
    });
    let stopped = Some(Some(Refusal::Stopped));
    assert_eq!(refused, stopped, "the stop refuses a get as stopped");
    gate.open();
    assert_eq!(stop_returned(&gate, stopper).outcome, Outcome::Stopped);
    let ended = handle.counters();
    assert_eq!(
        (ended.poll_turns, ended.poll_longest_us),
        (held.poll_turns, held.poll_longest_us),
        "the pass that found admission closed is neither counted nor timed"
    );
}

/// A TURN'S LENGTH ENDS AT ITS RETURN, in the timer's own numbers: the body runs on the case's thread over the mock port, in the timer's scripted time, which moves 7 microseconds inside the one turn whose poll reads a reset of the port, 500 behind each turn's return, and nowhere else. A span opened behind the first turn counts three turns more, and its snapshot states a longest turn of exactly 7: the two readings of the one turn that the clock moved in, 7 apart, and nothing of the 500 behind any return.
///
/// A runtime that folded no length, or a zero for every turn, states none or 0; one whose length ran on to the turn's next drain, or began at the last turn's return, states 500 or more; and one that read the host's clock in the script's place states what the host took.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_turn_s_length_is_its_two_readings_apart_and_holds_nothing_behind_its_return() {
    let moved = |us: u64| SIMULATED_US.set(SIMULATED_US.get().map(|now_us| now_us + us));
    let armed = |script: &Counted, _: &Arc<Shell>| {
        script.at_reset.set(Some(Box::new(move || moved(7))));
    };
    let mut opened = None;
    let step = |script: &Counted, handle: &Handle, turn: u32| {
        moved(500);
        match (turn, opened) {
            (1, _) => {
                let opening = handle.counters_opening();
                assert_eq!(opening.poll_longest_us, None, "no span stood open");
                opened = Some(opening.poll_turns);
                script.reset.set(true);
            }
            (2, _) => assert!(
                !script.reset.get(),
                "the premise: the second turn's poll read the reset"
            ),
            (4, Some(opened)) => {
                let counters = handle.counters();
                assert_eq!(
                    (counters.poll_turns - opened, counters.poll_longest_us),
                    (3, Some(7))
                );
                return false;
            }
            _ => {}
        }
        true
    };
    SIMULATED_US.set(Some(1_000_000));
    over_endpoints(false, SIX, |_| {}, mock::watch(), armed, |_| {}, step);
    SIMULATED_US.set(None);
}
