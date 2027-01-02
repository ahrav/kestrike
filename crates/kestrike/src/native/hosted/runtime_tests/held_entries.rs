//! An ended get keeps its entry of the completion table until the transport takes its CANCEL. Four gets whose first GET frame the link took, under an owner that takes no turn, end over a transport that takes no frame: two by the engine's wait, one by a cancel, one at its deadline. With every ticket read or cancelled and every completion dropped, the table counts the four entries in use and refuses a further get `Busy`. Once the transport takes one frame a turn, the count reads four less the CANCEL frames the link took, down to zero.
//!
//! The case rejects an engine that retires a decided get while its CANCEL is still due: it frees the entry ahead of the CANCEL of a get that may have reached its owner.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Instant;

use super::{Custody, FAR_US, Gate, PROMPT, done, link_config, link_up_over, stop_returned};
use crate::native::hosted::handle::Handle;
use crate::net::driver::{Outcome, Refusal};

/// The case's gets, which fill the table's entries and the session's request slots: two that the engine's wait ends, one that a cancel ends and one that its deadline ends.
const GETS: u64 = 4;

/// The wait of the get that its deadline ends, in microseconds. It is shorter than the engine's own wait for a get that draws no answer, which the link's client ends 693 ms behind its first GET frame: 30 resends from 3 ms, doubled three times, and one wait behind the last (`3 + 6 + 12 + 28 × 24`).
const DEADLINE_US: u64 = 300_000;

/// The gets whose first GET frame the transport took, over the client's life, as the last finished turn left the count.
fn first_frames_taken(handle: &Handle) -> u64 {
    let fetch = handle.counters().fetch.expect("a turn has finished");
    fetch.first_sends.iter().sum()
}

/// The gets the client ended with a CANCEL to send, over the client's life: those its wait ended and those a cancel ended, as the last finished turn left the two counts.
fn ended_by_the_client(handle: &Handle) -> u64 {
    let fetch = handle.counters().fetch.expect("a turn has finished");
    fetch.outcomes.timed_out + fetch.outcomes.cancelled
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_get_its_wait_a_cancel_or_its_deadline_ended_keeps_its_entry_until_the_transport_takes_its_cancel()
 {
    let gate: Arc<Gate> = Arc::default();
    let mut config = link_config();
    config.entries = GETS as u32;
    let runtime = link_up_over(config, None, &gate, Custody::Lent);
    let handle = runtime.handle();
    let began = Instant::now();
    while handle.counters().entries_in_use > 0 {
        assert!(
            began.elapsed() < PROMPT,
            "the gets that opened the session retire"
        );
        thread::yield_now();
    }
    // The owner takes no turn from here, so it answers no get of the case and no CANCEL.
    gate.silent.store(true, Ordering::SeqCst);
    let shut = gate.stall();
    let taken = first_frames_taken(&handle);
    let ended = ended_by_the_client(&handle);
    let cancels = gate.cancels.load(Ordering::SeqCst);
    let far_us = handle.now_us() + FAR_US;
    let get = |key: u8, deadline_us: u64| {
        let submitted = handle.get([key; 32], 0, deadline_us);
        submitted.expect("an entry is free").ticket
    };
    let by_wait = [get(0xA1, far_us), get(0xA2, far_us)];
    let by_cancel = get(0xA3, far_us);
    let by_deadline = get(0xA4, handle.now_us() + DEADLINE_US);
    let mut turns = 0;
    while first_frames_taken(&handle) - taken < GETS {
        assert!(turns < 8, "the link takes each get's first GET frame");
        gate.step();
        turns += 1;
    }
    // Each get may have reached its owner. From here the transport takes no frame.
    gate.takes_none.store(true, Ordering::SeqCst);
    assert!(handle.cancel(by_cancel), "the cancel ends its get");
    drop(shut);
    let by_deadline = done(handle.wait(by_deadline));
    assert_eq!(by_deadline.outcome(), Outcome::Expired);
    drop(by_deadline);
    for by_wait in by_wait {
        let by_wait = done(handle.wait(by_wait));
        assert_eq!(
            by_wait.outcome(),
            Outcome::Failed,
            "the engine's wait ends a get that draws no answer"
        );
    }
    // The service holds no ticket, no completion and no loan, and each ended get still holds its entry: no turn frees one while its CANCEL is due.
    let shut = gate.stall();
    assert_eq!(
        ended_by_the_client(&handle) - ended,
        GETS,
        "the fetch counters count each get as one its wait or a cancel ended"
    );
    for turn in 0..8 {
        assert_eq!(
            (
                handle.counters().entries_in_use,
                gate.cancels.load(Ordering::SeqCst) - cancels
            ),
            (GETS, 0),
            "an entry left the count ahead of its get's CANCEL, at turn {turn}"
        );
        gate.step();
    }
    let refused = handle.get([0xA5; 32], 0, far_us);
    assert_eq!(refused.expect_err("no entry is free").cause, Refusal::Busy);
    // The transport takes one frame a turn: each CANCEL the link takes frees one entry in that turn.
    gate.one_header.store(true, Ordering::SeqCst);
    gate.takes_none.store(false, Ordering::SeqCst);
    let mut turns = 0;
    loop {
        gate.step();
        let left = gate.cancels.load(Ordering::SeqCst) - cancels;
        assert_eq!(
            Some(handle.counters().entries_in_use),
            GETS.checked_sub(left),
            "the count is the gets less the {left} CANCEL frames the link took"
        );
        if left == GETS {
            break;
        }
        turns += 1;
        assert!(turns < 64, "the link takes each get's CANCEL");
    }
    assert!(handle.lend().is_ok(), "an entry is free again");
    drop(shut);
    let stopper = thread::spawn(move || runtime.stop());
    let report = stop_returned(&gate, stopper);
    assert_eq!(report.outcome, Outcome::Stopped);
}
