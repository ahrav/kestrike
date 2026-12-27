//! The count of the polling thread's turns, in the hosted client's counters.
//!
//! The case runs a polling thread over the simulated link and holds it at the gate between two turns, so it reads the handle behind a turn the fixture counted. What it expects is the fixture's own: the passes the polling thread made at the gate say how many turns ended. The endpoint's row, read behind each step, says behind which turn the client holds an active session: the session and not a READY's frame, since a frame that answers an opening the session policy abandoned activates none. It submits no request.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use super::{Custody, Gate, PROMPT, link_config, link_start, one_row};
use crate::net::driver::Outcome;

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
    assert!(
        one_row(&handle).session.active.is_some(),
        "the premise: the steps ran across the session's activation"
    );
    gate.open();
    assert_eq!(runtime.stop().outcome, Some(Outcome::Stopped));
    let ended = kept.counters().poll_turns;
    assert!(ended >= stalled + stepped, "the count never falls");
    assert_eq!(
        ended,
        passes(),
        "behind the join: every turn that reported, and no pass beside them"
    );
    assert_eq!(kept.counters().poll_turns, ended, "and it stands");
}
