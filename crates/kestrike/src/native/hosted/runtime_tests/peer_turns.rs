//! Each peer's flag of an active session and the count of the polling thread's turns, in the hosted client's counters.
//!
//! The cases run a polling thread over the simulated link and hold it at the gate between two turns, so each reads the handle behind a turn the fixture counted. What a case expects is the fixture's own: the READY frames the driver's transport handed in say which turn activated the session, and the passes the polling thread made at the gate say how many turns ended. No case submits a request.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use super::{Custody, Gate, PROMPT, link_config, link_start};
use crate::net::driver::Outcome;

/// The peer's flag reads active from the turn that takes the owner's activating READY, and not before. The owner takes no turn ahead of the link's start, so no reply of its stands on the link: the stalled thread's snapshot, behind turns that reported, holds one flag and it reads inactive, and so does the snapshot behind one turn more. Once the owner takes its turns, each stalled snapshot reads inactive while the transport has handed in no READY, behind the turn that took the owner's CHALLENGE among them, and active behind the turn whose receive handed in the READY, with no request submitted and none on the link. The snapshot saved ahead of the activation is the caller's own and still reads inactive. Behind the stop the flag reads as the last report left it.
///
/// A flag set at the link's start or by the first report reads active at the first stalled snapshot and fails there.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_peer_s_flag_reads_active_from_the_turn_that_takes_the_activating_ready_and_not_before() {
    let gate: Arc<Gate> = Arc::default();
    gate.silent.store(true, Ordering::SeqCst);
    let runtime = link_start(link_config(), None, &gate, Custody::Lent).expect("the link starts");
    let handle = runtime.handle();
    let _shut = gate.stall();
    let saved = handle.counters();
    assert!(saved.fetch.is_some(), "the premise: a turn has reported");
    assert_eq!(
        saved.peer_active,
        [false],
        "behind turns that no reply of the owner reached"
    );
    gate.step();
    assert_eq!(
        handle.counters().peer_active,
        [false],
        "behind one turn more with the owner silent"
    );
    gate.silent.store(false, Ordering::SeqCst);
    let (mut turns, began) = (0, Instant::now());
    while gate.readies.load(Ordering::SeqCst) == 0 {
        assert_eq!(
            handle.counters().peer_active,
            [false],
            "behind {turns} turns of the owner, with no READY handed in"
        );
        assert!(began.elapsed() < PROMPT, "the owner's READY comes in");
        gate.step();
        turns += 1;
    }
    let active = handle.counters();
    assert_eq!(
        active.peer_active,
        [true],
        "behind the turn whose receive handed in the owner's READY"
    );
    assert_eq!(
        (active.entries_in_use, gate.requests.load(Ordering::SeqCst)),
        (0, 0),
        "no request was submitted and none reached the link"
    );
    assert_eq!(
        saved.peer_active,
        [false],
        "a saved snapshot is the caller's own"
    );
    gate.open();
    assert_eq!(runtime.stop().outcome, Some(Outcome::Stopped));
    assert_eq!(
        handle.counters().peer_active,
        [true],
        "behind the stop the flag reads as the last report left it"
    );
}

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
    // The steps run through the turn that takes the owner's READY and one turn behind it.
    let (mut stepped, mut behind, began) = (0, 0, Instant::now());
    while behind < 2 {
        assert!(began.elapsed() < PROMPT, "the owner's READY comes in");
        gate.step();
        stepped += 1;
        behind += u64::from(gate.readies.load(Ordering::SeqCst) > 0);
        let turns = handle.counters().poll_turns;
        assert_eq!(
            (turns, passes()),
            (stalled + stepped, stalled + stepped),
            "step {stepped} added one turn, {behind} behind the activation's"
        );
    }
    assert_eq!(
        handle.counters().peer_active,
        [true],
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
