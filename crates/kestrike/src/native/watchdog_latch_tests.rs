//! The worker's order of readings under the lock: an expiry the final checkpoint latched is contained ahead of a
//! drop, and a drop with no expiry ends the worker with no containment. Each case runs the worker's loop on the
//! test's thread over a state the case sets, so the readings come in one fixed order.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use super::{Shared, State, Supervisor, Timer, run};

/// Counts the containments the worker asks for.
#[derive(Default)]
pub(super) struct Counting(pub(super) AtomicUsize);

impl Supervisor for Counting {
    fn contain(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// A timer whose clock and wait fail the test: the worker decides these cases from its locked state alone.
struct Unread;

impl Timer for Unread {
    fn now(&self) -> Duration {
        panic!("the worker read the clock")
    }

    fn wait<'a>(
        &self,
        _state: MutexGuard<'a, State>,
        _wake: &Condvar,
        _timeout: Duration,
    ) -> MutexGuard<'a, State> {
        panic!("the worker entered a wait")
    }
}

/// Runs the worker to its end over a state with a deadline armed at reading zero, and returns its containments.
fn contained(done: bool, expired: bool) -> usize {
    let state = State {
        done,
        expired,
        armed: Some(Duration::ZERO),
        ..State::default()
    };
    let shared: Shared = Arc::new((Mutex::new(state), Condvar::new()));
    let supervisor = Counting::default();
    run(&shared, Duration::from_secs(10), &Unread, &supervisor);
    assert_eq!(
        shared.0.lock().unwrap().expired,
        expired,
        "the worker's end keeps the expiry it found"
    );
    supervisor.0.load(Ordering::SeqCst)
}

/// The final checkpoint latched the expiry and the drop reached the lock ahead of the worker, so the worker finds
/// both: it contains once and then ends. A worker that honored the drop first would end with the missed deadline
/// uncontained.
#[test]
fn a_worker_that_finds_a_latched_expiry_beside_a_drop_contains_before_it_ends() {
    assert_eq!(contained(true, true), 1);
    assert_eq!(contained(false, true), 1, "a latched expiry alone");
}

#[test]
fn a_worker_that_finds_a_drop_and_no_expiry_ends_with_no_containment() {
    assert_eq!(contained(true, false), 0);
}
