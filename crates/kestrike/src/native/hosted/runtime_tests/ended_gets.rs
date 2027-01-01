//! Gets that ended while the driver's transport took no frame, over the simulated link: what each leaves in the table.
//!
//! A get that reached no owner leaves nothing: no GET frame of it stands with the transport, so the engine owes no CANCEL for it and lets its request go in the turn that ends it. A get of which a GET frame stands with the transport keeps its request, and with it its entry, while its CANCEL is due: until a send of the transport took that CANCEL, or a send call failed that it led. Each case turns the polling thread by the gate's steps, so its turns are counted and none runs between two of its readings.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use super::super::lock::SIMULATED_US;
use super::{Custody, Gate, PROMPT, done, get, link_up, stop_returned};
use crate::native::hosted::handle::Handle;
use crate::net::driver::Outcome;

/// The keys of the first case's gets, one byte each, in rising order.
const KEYS: [u8; 3] = [0x91, 0x92, 0x93];

/// The gets of the first case.
const GETS: u64 = KEYS.len() as u64;

/// The wait of each of them, in microseconds of the case's scripted clock.
const WAIT_US: u64 = 50_000;

/// What the engine counted and what the link took of the driver's sends: the gets the engine's wait ended, the gets whose first GET frame the transport took, the request datagrams and the CANCEL frames.
fn seen(gate: &Gate, handle: &Handle) -> (u64, u64, usize, u64) {
    let fetch = handle.counters().fetch.expect("a turn left its report");
    (
        fetch.outcomes.timed_out,
        fetch.first_sends.iter().sum(),
        gate.requests.load(Ordering::SeqCst),
        gate.cancels.load(Ordering::SeqCst),
    )
}

/// Sets the clock of the case's own thread and, from its next pass on, of the polling thread to `now_us`.
fn script(gate: &Gate, now_us: u64) {
    SIMULATED_US.set(Some(now_us));
    gate.clock.store(now_us, Ordering::SeqCst);
}

/// A GET THAT REACHED NO OWNER LEAVES NO ENTRY IN USE: with the session open the transport stops taking frames, and three gets are submitted. The engine admits each and offers its GET frame, which the transport refuses in every turn, so no frame of them leaves. The one turn behind their deadline ends each by the engine's wait and lets its request go, and once each completion is taken and dropped the table counts no entry in use, with no further turn and the transport still taking none: the link took no request and no CANCEL from the first submit on. The transport then takes frames again, and neither the turns behind that nor the stop's close send a GET or a CANCEL of the three.
///
/// The case rejects an engine that queues a CANCEL for a get none of whose GET frames is left handed over: each was handed to a send, refused and put back. That CANCEL cannot leave while the transport takes no frame, so each such get keeps its request and the table counts three entries in use. It also rejects a driver that leaves the retirement of such a get to the turn behind the one that ends it: the count is read behind that one turn, so a polling thread that stalled there would keep the entries.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn gets_that_reached_no_owner_and_end_by_their_wait_leave_no_entry_in_use() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    // The turns behind the session's first answer retire it, so every entry is free.
    gate.passed(8);
    let shut = gate.stall();
    assert_eq!(handle.counters().entries_in_use, 0, "premise");
    let (timed_out, first_sends, requests, cancels) = seen(&gate, &handle);
    gate.blocked.store(true, Ordering::SeqCst);
    // From here to the last reading the clock is the case's on both threads, so no delay of the host stands between the gets' admission and their deadline: it stands still through the turns that admit the gets and offer their GET frames, and steps past the deadline for the turn that ends them. It starts at a reading of the timer, which the polling thread, held at the gate, has not passed.
    let start_us = handle.now_us() + 1;
    script(&gate, start_us);
    let deadline_us = start_us + WAIT_US;
    let tickets = KEYS.map(|key| {
        let submitted = handle.get([key; 32], 0, deadline_us);
        submitted.expect("the table takes the get").ticket
    });
    // The turn behind the submits starts the gets with the driver, and each later one offers their GET frames again.
    for _ in 0..4 {
        gate.step();
    }
    let mut offered = gate.blocked_gets.lock().unwrap().clone();
    offered.sort_unstable();
    offered.dedup();
    assert_eq!(
        offered,
        KEYS.map(|key| [key; 32]),
        "premise: the transport was offered a GET frame of each of the three gets and took none"
    );
    assert_eq!(handle.counters().entries_in_use, GETS);
    script(&gate, deadline_us + 1);
    // The one turn behind the deadline ends each get and lets its request go: no further turn stands between that turn and the readings below.
    gate.step();
    for ticket in tickets {
        assert_eq!(done(handle.take(ticket)).outcome(), Outcome::Expired);
    }
    assert_eq!(
        seen(&gate, &handle),
        (timed_out + GETS, first_sends, requests, cancels),
        "the engine's wait ended each get, and no GET and no CANCEL of them left"
    );
    assert_eq!(
        handle.counters().entries_in_use,
        0,
        "a get that reached no owner keeps no entry behind the turn that ends it, while the transport takes no frame"
    );
    // The transport takes frames again, with the gate still shut and no further request: a CANCEL the engine kept for one of the three would leave in these turns.
    gate.blocked.store(false, Ordering::SeqCst);
    for _ in 0..4 {
        gate.step();
    }
    assert_eq!(
        seen(&gate, &handle),
        (timed_out + GETS, first_sends, requests, cancels),
        "no GET and no CANCEL of them leaves once the transport takes frames again"
    );
    // The script ends once the timer itself has passed the script's last reading, so neither thread's clock steps back. This wait decides no outcome, and the host's own clock bounds it.
    SIMULATED_US.set(None);
    let began = Instant::now();
    while handle.now_us() <= deadline_us + 1 {
        assert!(
            began.elapsed() < PROMPT,
            "the runtime's timer passes the script's last reading"
        );
        thread::sleep(Duration::from_millis(1));
    }
    gate.clock.store(u64::MAX, Ordering::SeqCst);
    drop(shut);
    let report = stop_returned(&gate, thread::spawn(move || runtime.stop()));
    assert_eq!(report.outcome, Outcome::Stopped);
    assert_eq!(
        (
            gate.requests.load(Ordering::SeqCst),
            gate.cancels.load(Ordering::SeqCst)
        ),
        (requests, cancels),
        "and the stop's close sends none for them"
    );
}

/// A GET THAT REACHED ITS OWNER KEEPS ITS ENTRY WHILE ITS CANCEL IS DUE: the link takes a get's GET frame, the transport then stops taking frames, and the get's caller cancels it. Through eight turns the table counts the get's entry in use and the link takes no CANCEL. The transport takes frames again, and within the turns of a cancel's own way the entry is free and the link took one CANCEL.
///
/// The case rejects an engine that lets a get go, with its CANCEL unsent, of which a GET frame left: the entry would be free while the transport still takes no frame, and its owner would be told nothing.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_get_that_reached_its_owner_keeps_its_entry_until_the_transport_took_its_cancel() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    gate.passed(8);
    let shut = gate.stall();
    // The owner takes no turn, so nothing but the cancel ends the get.
    gate.silent.store(true, Ordering::SeqCst);
    let (_, first_sends, _, cancels) = seen(&gate, &handle);
    let ticket = get(&handle, [0x94; 32]);
    // The turn behind the submit starts the get with the driver, and the next sends it.
    gate.step();
    gate.step();
    assert_eq!(seen(&gate, &handle).1, first_sends + 1, "the GET left");
    gate.blocked.store(true, Ordering::SeqCst);
    assert!(handle.cancel(ticket), "this call cancelled the get");
    for _ in 0..8 {
        gate.step();
    }
    assert!(
        gate.blocked_sends.load(Ordering::SeqCst) > 0,
        "the transport was offered the CANCEL and took none"
    );
    assert_eq!(
        (handle.counters().entries_in_use, seen(&gate, &handle).3),
        (1, cancels),
        "the cancelled get keeps its entry while its CANCEL has not left"
    );
    gate.blocked.store(false, Ordering::SeqCst);
    let mut turns = 0;
    while handle.counters().entries_in_use > 0 {
        assert!(turns < 16, "the entry is free once the CANCEL left");
        gate.step();
        turns += 1;
    }
    assert_eq!(seen(&gate, &handle).3, cancels + 1, "one CANCEL left");
    gate.silent.store(false, Ordering::SeqCst);
    drop(shut);
    let report = stop_returned(&gate, thread::spawn(move || runtime.stop()));
    assert_eq!(report.outcome, Outcome::Stopped);
}
