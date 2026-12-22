//! "A poisoned gate admits nobody: nothing here repairs tables a holder may have left
//! half-written. [...] Proof of holding a gate. Dropping it releases the gate, poisoned when the drop
//! unwinds from a panic that began after the gate was taken."
//!
//! A holder thread takes a `Gate` with `try_lock` while it is not unwinding, the test sees
//! the gate held, and the holder then ends its hold with the guard alive: by a panic in the first test, by
//! a plain return in the second. The test joins the holder and then asks the gate three questions:
//! `try_lock`, `lock` and `is_poisoned`. After the panic the gate must refuse with `Poisoned`, the wait must
//! return `None` and `is_poisoned` must be true. After the plain return the gate must be open again. The
//! third test holds the other half of the sentence: a hold taken by a thread that already unwinds, so the
//! panic began before the gate was taken, releases the gate open.
//!
//! Each test observes into a plain value, joins the holder, and asserts once. The holder
//! owns nothing but its guard, so no drop takes the gate a second time.

use std::sync::mpsc;

use super::gate::{Gate, GateError};

/// How the holder ends its hold.
#[derive(Clone, Copy)]
enum End {
    /// The holder panics with the guard alive.
    Panic,
    /// The holder returns and the guard drops with no panic in flight.
    Return,
}

/// What the test saw of one hold and of the gate after it.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// The holder took the gate with `try_lock`.
    holder_took: bool,
    /// `std::thread::panicking()` in the holder at the take.
    holder_unwinding_at_take: bool,
    /// What `try_lock` answered the test while the holder held the gate.
    try_during_hold: Option<GateError>,
    /// The holder's thread ended by a panic.
    holder_panicked: bool,
    /// What `try_lock` answered after the holder ended; `None` is an admitted taker.
    try_after: Option<GateError>,
    /// What `lock` answered after the holder ended: `Some(true)` is an admitted taker, `Some(false)`
    /// a refused wait, and `None` a wait not made because `try_after` found the gate held.
    wait_admitted: Option<bool>,
    /// `is_poisoned` after the holder ended.
    poisoned: bool,
}

#[unit_fixture]
/// What `try_lock` answers now. An admitted taker releases at once, so the next question meets the
/// gate as this one found it.
fn try_once(gate: &Gate) -> Option<GateError> {
    match gate.try_lock() {
        Ok(guard) => {
            guard.release();
            None
        }
        Err(refusal) => Some(refusal),
    }
}

#[unit_fixture]
/// One holder takes `gate`, the test tries it during the hold, the holder ends as `end` says, and the
/// test asks the gate its three questions.
fn hold_and_end(end: End) -> Seen {
    let gate = Gate::open();
    let (took_tx, took_rx) = mpsc::channel::<(bool, bool)>();
    let (go_tx, go_rx) = mpsc::channel::<()>();

    let (took, try_during_hold, holder_panicked) = std::thread::scope(|scope| {
        let held = &gate;
        let holder = scope.spawn(move || {
            let unwinding = std::thread::panicking();
            let guard = held.try_lock();
            let _ = took_tx.send((guard.is_ok(), unwinding));
            let _ = go_rx.recv();
            match end {
                End::Panic => panic!("the holder panics under its hold"),
                End::Return => drop(guard),
            }
        });
        let took = took_rx.recv().unwrap_or((false, false));
        let try_during_hold = try_once(&gate);
        let _ = go_tx.send(());
        (took, try_during_hold, holder.join().is_err())
    });

    let try_after = try_once(&gate);
    // A wait on a held gate never ends, so the wait is made only where the try did not find the
    // gate held; a gate left held then fails the test's assertion.
    let wait_admitted = (try_after != Some(GateError::Contended)).then(|| match gate.lock() {
        Some(guard) => {
            guard.release();
            true
        }
        None => false,
    });
    let poisoned = gate.is_poisoned();

    Seen {
        holder_took: took.0,
        holder_unwinding_at_take: took.1,
        try_during_hold,
        holder_panicked,
        try_after,
        wait_admitted,
        poisoned,
    }
}

#[test]
fn a_holder_that_panics_under_its_hold_leaves_the_gate_poisoned() {
    let seen = hold_and_end(End::Panic);

    assert_eq!(
        seen,
        Seen {
            holder_took: true,
            holder_unwinding_at_take: false,
            try_during_hold: Some(GateError::Contended),
            holder_panicked: true,
            try_after: Some(GateError::Poisoned),
            wait_admitted: Some(false),
            poisoned: true,
        },
        "a gate whose holder panicked after the take admits nobody",
    );
}

#[test]
fn a_hold_that_ends_without_a_panic_leaves_the_gate_open() {
    let seen = hold_and_end(End::Return);

    assert_eq!(
        seen,
        Seen {
            holder_took: true,
            holder_unwinding_at_take: false,
            try_during_hold: Some(GateError::Contended),
            holder_panicked: false,
            try_after: None,
            wait_admitted: Some(true),
            poisoned: false,
        },
        "a hold that ends with no panic in flight releases the gate open",
    );
}

/// Takes the gate when it drops and ends that hold at once, reporting what it saw at the take.
struct TakesOnDrop<'a> {
    gate: &'a Gate,
    report: mpsc::Sender<(bool, bool)>,
}

impl Drop for TakesOnDrop<'_> {
    fn drop(&mut self) {
        let unwinding = std::thread::panicking();
        let guard = self.gate.try_lock();
        let _ = self.report.send((guard.is_ok(), unwinding));
        drop(guard);
    }
}

#[test]
fn a_hold_taken_by_a_thread_that_already_unwinds_leaves_the_gate_open() {
    let gate = Gate::open();
    let (report, taken) = mpsc::channel::<(bool, bool)>();

    let holder_panicked = std::thread::scope(|scope| {
        let holder = scope.spawn(|| {
            let _taker = TakesOnDrop {
                gate: &gate,
                report,
            };
            panic!("the panic begins before the gate is taken");
        });
        holder.join().is_err()
    });
    let took = taken.recv().unwrap_or((false, false));
    let try_after = try_once(&gate);
    let poisoned = gate.is_poisoned();

    assert_eq!(
        (holder_panicked, took, try_after, poisoned),
        (true, (true, true), None, false),
        "a panic that began before the take poisons nothing",
    );
}
