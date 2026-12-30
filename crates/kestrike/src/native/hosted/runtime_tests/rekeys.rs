//! A rekey through the handle of a running client: over the simulated link beside an owner that rekeys by its own call, and over the scripted stages with every owner dark, where a commit's error contains the runtime.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Instant;

use super::super::config::PrincipalKey;
use super::super::handle::{Handle, Refusal, Rekeyed, Taken};
use super::super::runtime::Plant;
use super::contained::on_the_notice;
use super::{
    Custody, FAR_US, Gate, KEY, Order, PROMPT, Scripted, dark_start, done, fetched, get, link_up,
    ordered, put, session_opens,
};
use crate::net::driver::Outcome;

/// The key the cases rekey to, which the link's owner takes by its own rekey.
pub(super) const NEW_KEY: [u8; 32] = [0x5D; 32];

/// A rekey of `handle` to [`NEW_KEY`] at `key_epoch`, by a deadline no case reaches.
fn rekey(handle: &Handle, key_epoch: u32) -> Rekeyed {
    let deadline_us = handle.now_us() + FAR_US;
    handle.rekey(key_epoch, PrincipalKey::from_bytes(NEW_KEY), deadline_us)
}

/// The key epoch in force and the count of decided rekeys.
fn counts(handle: &Handle) -> (u32, u64) {
    let counters = handle.counters();
    (counters.key_epoch, counters.rekeys_decided)
}

fn unclaimed(cause: Refusal) -> Rekeyed {
    Rekeyed::Refused {
        cause,
        live: None,
        decision: None,
    }
}

/// The handle's rekey from its first refusal to a stop. A get in flight refuses it `Busy` with the one live request, and the session then completes that get. With the owner rekeyed first, the rekey reads `Done`, the object put under the old key is read under the new one and a put is published. The epoch in force is then refused as itself, a deadline not after the call reads `Expired` and is counted nowhere, and a stopped runtime refuses `Stopped`. Each decision's number is the count the counters then show, beside the epoch in force.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_rekey_through_the_handle_is_refused_while_a_get_is_in_flight_and_then_moves_the_session() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    let object = [7; 300];
    assert_eq!(
        put(&handle, KEY, 1, &object, 0).outcome(),
        Outcome::Published
    );
    assert_eq!(counts(&handle), (1, 0), "the configuration's key epoch");
    // The fixture holds the premise. The owner takes no turn, and the polling thread waits at the shut gate while the get and then the rekey are asked, so the one turn it is let make takes the get to the driver and decides the rekey over it; behind that turn it waits again, and the get stands as that turn left it.
    gate.silent.store(true, Ordering::SeqCst);
    let shut = gate.stall();
    let ticket = get(&handle, KEY);
    let caller = {
        let handle = handle.clone();
        thread::spawn(move || rekey(&handle, 2))
    };
    // A second rekey whose deadline has come reads `Expired` while the place is free, and is refused once the caller's holds it.
    let began = Instant::now();
    let due = |handle: &Handle| handle.rekey(9, PrincipalKey::from_bytes(NEW_KEY), handle.now_us());
    while due(&handle) == Rekeyed::Expired {
        assert!(
            began.elapsed() < PROMPT,
            "the caller's rekey takes its place"
        );
        thread::yield_now();
    }
    gate.step();
    let busy = Rekeyed::Refused {
        cause: Refusal::Busy,
        live: Some(1),
        decision: Some(1),
    };
    assert_eq!(caller.join().expect("the caller returned"), busy);
    let pending = matches!(handle.take(ticket), Taken::Pending);
    assert!(pending, "premise: the get was live at the rekey's turn");
    assert_eq!(counts(&handle), (1, 1));
    gate.silent.store(false, Ordering::SeqCst);
    drop(shut);
    let read = done(handle.wait(ticket));
    assert_eq!(
        (read.outcome(), read.bytes()),
        (Outcome::Complete, &object[..])
    );
    drop(read);
    gate.passed(2);
    ordered(&gate, Order::Rekey(2));
    assert_eq!(rekey(&handle, 2), Rekeyed::Done { decision: 2 });
    assert_eq!(counts(&handle), (2, 2));
    session_opens(&handle, fetched);
    let read = fetched(&handle, KEY);
    assert_eq!(
        (read.outcome(), read.bytes()),
        (Outcome::Complete, &object[..])
    );
    drop(read);
    assert_eq!(
        put(&handle, KEY, 2, &object, 0).outcome(),
        Outcome::Published
    );
    gate.passed(2);
    assert_eq!(rekey(&handle, 2), Rekeyed::SameEpoch { decision: 3 });
    assert_eq!(counts(&handle), (2, 3));
    let late = PrincipalKey::from_bytes(NEW_KEY);
    assert_eq!(handle.rekey(3, late, handle.now_us()), Rekeyed::Expired);
    assert_eq!(
        counts(&handle),
        (2, 3),
        "an unclaimed rekey is counted nowhere"
    );
    let busy_calls = handle.counters().busy;
    let _report = runtime.stop();
    assert_eq!(rekey(&handle, 3), unclaimed(Refusal::Stopped));
    assert_eq!(
        (counts(&handle), handle.counters().busy),
        ((2, 3), busy_calls)
    );
}

/// THE DEADLINE IS THE CALLER'S: with the polling thread held between two turns, a rekey returns `Expired` at its deadline, and the turns behind it claim nothing: the key epoch and the count stand.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn with_the_polling_side_stalled_a_rekey_expires_at_its_deadline_and_never_starts() {
    let scene = Scripted::new();
    let runtime = dark_start(&scene, None);
    let handle = runtime.handle();
    let shut = scene.gate.stall();
    let deadline_us = handle.now_us() + 20_000;
    let key = PrincipalKey::from_bytes(NEW_KEY);
    assert_eq!(handle.rekey(2, key, deadline_us), Rekeyed::Expired);
    assert!(
        handle.now_us() >= deadline_us,
        "the rekey waited its deadline out"
    );
    drop(shut);
    scene.gate.passed(3);
    assert_eq!(counts(&handle), (1, 0));
    assert_eq!(rekey(&handle, 2), Rekeyed::Done { decision: 1 });
    assert_eq!(counts(&handle), (2, 1));
    let _report = runtime.stop();
}

/// AN ERROR INSIDE THE COMMIT CONTAINS THE RUNTIME: the planted commit answers as one its first client refused. The rekey's caller reads `Unknown` with its decision, which the counters never show; a request and a later rekey are each refused `Contained`; and the stop returns on the containment's notice.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_commit_that_fails_contains_the_runtime_and_a_later_rekey_is_refused_contained() {
    let scene = Scripted::new();
    let runtime = dark_start(&scene, None);
    let handle = runtime.handle();
    let shut = scene.gate.stall();
    *scene.gate.planted.lock().unwrap() = Some(Plant::RekeyTorn);
    drop(shut);
    let torn = rekey(&handle, 2);
    let later = rekey(&handle, 3);
    let refused = handle.get(KEY, 0, handle.now_us() + FAR_US);
    let counted = counts(&handle);
    // The stop is read ahead of the assertions: a contained runtime that drops in a failed assertion's unwind parks this thread.
    let report = runtime.stop();
    assert_eq!(torn, Rekeyed::Unknown { decision: 1 });
    assert_eq!(later, unclaimed(Refusal::Contained));
    assert_eq!(refused.unwrap_err().cause, Refusal::Contained);
    assert_eq!(counted, (1, 0), "the decision was never finished");
    assert_eq!(report, on_the_notice());
}
