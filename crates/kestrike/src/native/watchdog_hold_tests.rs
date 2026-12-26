//! `Rearmable::disarm` reads the clock and clears the deadline's stamp in one hold of the watchdog's lock.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use super::latch_tests::Counting;
use super::{Rearmable, Shared, State, Timer};

const ROUNDS: usize = 16;
/// `QUEUE` gives the notified worker time to contend for the watchdog's lock during the clock read.
const QUEUE: Duration = Duration::from_millis(2);
const BOUND: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Probe {
    shared: OnceLock<Shared>,
    owner: Mutex<Option<ThreadId>>,
    read: AtomicBool,
    timing: AtomicBool,
    taken: AtomicBool,
}

impl Timer for Arc<Probe> {
    fn now(&self) -> Duration {
        let mut owner = self.owner.lock().unwrap();
        if owner.is_some_and(|owner| owner == thread::current().id()) {
            *owner = None;
            let shared = self
                .shared
                .get()
                .expect("the case handed the clock its watchdog");
            shared.1.notify_all();
            thread::sleep(QUEUE);
            self.read.store(true, Ordering::SeqCst);
        }
        Duration::ZERO
    }

    fn wait<'a>(
        &self,
        state: MutexGuard<'a, State>,
        wake: &Condvar,
        timeout: Duration,
    ) -> MutexGuard<'a, State> {
        if timeout != Duration::MAX {
            self.timing.store(true, Ordering::SeqCst);
        }
        wake.wait(state).unwrap_or_else(PoisonError::into_inner)
    }
}

struct Stop<'a>(&'a AtomicBool);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn probe(shared: &Shared, clock: &Probe, started: &AtomicBool, stop: &AtomicBool) -> (bool, bool) {
    let (mut taken, mut stamped) = (false, false);
    let mut spins = 0_u32;
    let begun = Instant::now();
    started.store(true, Ordering::SeqCst);
    while !stop.load(Ordering::SeqCst) {
        spins = spins.wrapping_add(1);
        if spins.is_multiple_of(4096) && begun.elapsed() >= BOUND {
            break;
        }
        if let Ok(state) = shared.0.try_lock()
            && clock.read.load(Ordering::SeqCst)
        {
            stamped |= state.armed.is_some();
            taken = true;
            clock.taken.store(true, Ordering::SeqCst);
        }
        std::hint::spin_loop();
    }
    (taken, stamped)
}

/// A thread that takes the lock after the disarm's clock reading finds the stamp cleared. The case
/// detects a second hold only when that thread takes the lock between the two holds.
#[test]
fn a_disarm_holds_the_lock_from_its_reading_of_the_clock_to_its_clear_of_the_stamp() {
    for round in 0..ROUNDS {
        let clock = Arc::new(Probe::default());
        let supervisor = Arc::new(Counting::default());
        let deadline = Duration::from_secs(3600);
        let mut watchdog =
            Rearmable::idle_with(deadline, supervisor.clone(), clock.clone()).unwrap();
        let shared = watchdog.shared();
        assert!(clock.shared.set(shared.clone()).is_ok());
        assert!(watchdog.rearm(), "round {round}");
        let armed = Instant::now();
        while !clock.timing.load(Ordering::SeqCst) {
            assert!(
                armed.elapsed() < BOUND,
                "round {round}: the worker timed the deadline"
            );
            thread::yield_now();
        }
        let (started, stop) = (AtomicBool::new(false), AtomicBool::new(false));
        let (taken, stamped) = thread::scope(|scope| {
            let prober = scope.spawn(|| probe(&shared, &clock, &started, &stop));
            let stopping = Stop(&stop);
            while !started.load(Ordering::SeqCst) {
                thread::yield_now();
            }
            *clock.owner.lock().unwrap() = Some(thread::current().id());
            let expired = watchdog.disarm();
            let disarmed = Instant::now();
            while !clock.taken.load(Ordering::SeqCst) && disarmed.elapsed() < BOUND {
                thread::yield_now();
            }
            drop(stopping);
            assert!(!expired, "round {round}: the reading finds time left");
            prober.join().unwrap()
        });
        assert!(
            clock.read.load(Ordering::SeqCst),
            "round {round}: the disarm read the clock"
        );
        assert!(
            taken,
            "round {round}: the second thread took the lock behind the disarm's reading"
        );
        assert!(
            !stamped,
            "round {round}: the lock was free between the disarm's reading and its clear of the stamp"
        );
        drop(watchdog);
        assert_eq!(supervisor.0.load(Ordering::SeqCst), 0, "round {round}");
    }
}
