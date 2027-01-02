//! The watchdog's worker over a scripted timer whose clock the tests advance
//! and whose waits they wake, a bounded real-clock check through the
//! production binding, and a supervised child that stalls inside containment.

use std::ffi::OsStr;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use super::watchdog::{
    self, Disarm, Rearmable, Reserved, Shared, State, Supervisor, Timer, Watchdog,
};
use crate::exact_child::{self, ExactChild, Outcome};
use crate::storage::{Bomb, Dropped};

const DEADLINE: Duration = Duration::from_secs(10);
const SETTLE: Duration = Duration::from_millis(300);
const BOUND: Duration = Duration::from_secs(20);

/// `Script` and `StallClock` share `Hold` for worker waits.
///
/// THE HOLD WRITES NOTHING THAT GROWS: the list of the waits is made with its room, [`WAITS`], where the hold is made, and each wait is noted in that room, so a worker that enters a wait asks for no memory. A case that refuses every allocation of its process for a time, on every thread, can so run beside a worker whose wait falls into that time, its first wait among them.
pub(crate) struct Hold {
    pub(crate) waits: Mutex<Vec<Duration>>,
    pub(crate) waited: Condvar,
    /// The worker counts each return from `wake.wait` while holding the watchdog's lock.
    wakes: Mutex<u32>,
    crossed: Mutex<bool>,
}

/// The waits a [`Hold`] has room for.
const WAITS: usize = 1024;

impl Default for Hold {
    fn default() -> Self {
        Self {
            waits: Mutex::new(Vec::with_capacity(WAITS)),
            waited: Condvar::new(),
            wakes: Mutex::new(0),
            crossed: Mutex::new(false),
        }
    }
}

impl Hold {
    pub(crate) fn wait<'a>(
        &self,
        mut state: MutexGuard<'a, State>,
        wake: &Condvar,
        timeout: Duration,
    ) -> MutexGuard<'a, State> {
        let mut waits = self.waits.lock().unwrap();
        assert!(
            waits.len() < waits.capacity(),
            "the hold notes each wait in the room made with it"
        );
        waits.push(timeout);
        drop(waits);
        self.waited.notify_all();
        loop {
            state = wake.wait(state).unwrap_or_else(PoisonError::into_inner);
            *self.wakes.lock().unwrap() += 1;
            if state.decided() || !*self.crossed.lock().unwrap() {
                return state;
            }
        }
    }

    /// Holding the watchdog's lock lets the caller update the clock and hold atomically from the worker's
    /// perspective.
    pub(crate) fn set(&self, crossed: bool) {
        *self.crossed.lock().unwrap() = crossed;
    }

    pub(crate) fn held(&self) -> bool {
        *self.crossed.lock().unwrap()
    }

    /// `wake` runs `change` under the watchdog's lock, notifies the worker, and waits up to `BOUND` for
    /// `wakes` to change.
    pub(crate) fn wake(&self, shared: &Shared, change: impl FnOnce()) {
        let guard = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
        change();
        let before = *self.wakes.lock().unwrap();
        shared.1.notify_all();
        drop(guard);
        let notified = Instant::now();
        while *self.wakes.lock().unwrap() == before {
            assert!(
                notified.elapsed() < BOUND,
                "the worker returned from its wait"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }
}

/// A clock the test sets and an untimed wait the test wakes; every wait
/// records the timeout the worker asked for. While the hold from
/// [`Script::cross`] is active, the wait returns after a wake only if
/// `state.decided()` is true.
#[derive(Default)]
struct Script {
    now: Mutex<Duration>,
    hold: Hold,
    releasing: Mutex<Option<ThreadId>>,
    /// What the clock does behind its first reading, where a case scripts one ([`reserved_beginning`]).
    at_begin: Mutex<Option<AtBegin>>,
}

/// What a scripted clock does at its first reading, behind the value that reading returns. A worker that was reserved reads no clock while it idles, so the first reading is the stamp of [`Reserved::begin`], which the owner takes with the state lock held: the clock changes between the deadline's start and the owner's next look at it, with no call of the owner between the two.
pub(crate) enum AtBegin {
    /// The clock reaches this reading with the worker held in its wait, as under [`Scripted::cross`]: no expiry is published, and only a read of the clock finds the deadline. The worker stands in its idle wait by the begin, since its reservation returns behind that wait's entry ([`Watchdog::reserve_with`]), so the hold takes it there.
    Crosses(Duration),
    /// The clock takes this reading, and the worker, which the begin wakes, reads it. The begin and the owner's next look at the clock stand with no call between them, so the expiry is latched by whichever of the two reaches the watchdog's lock first, the worker or that look: a case that holds a published expiry waits for the publication behind the begin ([`Scripted::pass`]), as the scripted hand-back does.
    Passes(Duration),
    /// A case's act, which takes no lock of the watchdog that begins.
    Runs(Box<dyn FnOnce() + Send>),
}

impl Timer for Arc<Script> {
    fn now(&self) -> Duration {
        let mut releasing = self.releasing.lock().unwrap();
        if releasing.is_some_and(|owner| owner == thread::current().id()) {
            *releasing = None;
            self.hold.set(false);
        }
        drop(releasing);
        let now = *self.now.lock().unwrap();
        let at_begin = self.at_begin.lock().unwrap().take();
        match at_begin {
            Some(AtBegin::Crosses(reading)) => {
                self.hold.set(true);
                *self.now.lock().unwrap() = reading;
            }
            Some(AtBegin::Passes(reading)) => *self.now.lock().unwrap() = reading,
            Some(AtBegin::Runs(act)) => act(),
            None => {}
        }
        now
    }

    fn wait<'a>(
        &self,
        state: MutexGuard<'a, State>,
        wake: &Condvar,
        timeout: Duration,
    ) -> MutexGuard<'a, State> {
        self.hold.wait(state, wake, timeout)
    }
}

impl Script {
    /// Blocks until the worker has entered its `count`-th wait.
    fn until_waiting(&self, count: usize) -> Vec<Duration> {
        let waits = self.hold.waits.lock().unwrap();
        let (waits, timeout) = self
            .hold
            .waited
            .wait_timeout_while(waits, BOUND, |waits| waits.len() < count)
            .unwrap();
        assert!(!timeout.timed_out(), "the worker entered wait {count}");
        waits.clone()
    }

    /// Sets the clock to `now` and wakes the worker under the watchdog's
    /// lock, so the worker sees the new time on this wake. It clears the
    /// hold that [`cross`](Self::cross) set.
    fn advance_and_wake(&self, shared: &Shared, now: Duration) {
        let guard = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
        self.hold.set(false);
        *self.now.lock().unwrap() = now;
        shared.1.notify_all();
        drop(guard);
    }

    /// `cross` sets the clock to `now` and the hold under the watchdog's
    /// lock, wakes the worker and waits until the worker counted that wake.
    /// While the hold is active, the worker stays in `Timer::wait` until an
    /// expiry latches or the watchdog drops.
    fn cross(&self, shared: &Shared, now: Duration) {
        self.hold.wake(shared, || {
            self.hold.set(true);
            *self.now.lock().unwrap() = now;
        });
        assert!(
            !watchdog::expired(shared),
            "the woken worker published no expiry while the hold is active"
        );
    }

    /// `wake` notifies the worker as a spurious wake does: the clock, the hold and the watchdog's state
    /// keep their values.
    fn wake(&self, shared: &Shared) {
        self.hold.wake(shared, || {});
    }

    /// When `release` is `true`, the calling thread's next clock reading clears the hold. When it is
    /// `false`, `release_at_reading` cancels any pending release.
    fn release_at_reading(&self, release: bool) {
        *self.releasing.lock().unwrap() = release.then(|| thread::current().id());
    }

    /// Sets the clock without waking the worker.
    fn advance(&self, now: Duration) {
        *self.now.lock().unwrap() = now;
    }

    /// Blocks until the worker has entered a wait for a running deadline, whose timeout is shorter than an idle
    /// worker's `Duration::MAX`.
    fn until_timing(&self) {
        let waits = self.hold.waits.lock().unwrap();
        let idle = |waits: &mut Vec<Duration>| waits.iter().all(|wait| *wait == Duration::MAX);
        let (waits, timeout) = self
            .hold
            .waited
            .wait_timeout_while(waits, BOUND, idle)
            .unwrap();
        assert!(!timeout.timed_out(), "the worker timed a running deadline");
        drop(waits);
    }
}

/// A watchdog's shared state handed to its supervisor after the arm; the
/// supervisor waits for it, so a containment that starts before the hand
/// still reads the watchdog's own state.
#[derive(Default)]
struct Watched(Mutex<Option<Shared>>, Condvar);

impl Watched {
    fn set(&self, shared: Shared) {
        *self.0.lock().unwrap() = Some(shared);
        self.1.notify_all();
    }

    fn expired(&self) -> bool {
        let slot = self.0.lock().unwrap();
        let (slot, _) = self
            .1
            .wait_timeout_while(slot, BOUND, |slot| slot.is_none())
            .unwrap();
        let shared = slot
            .as_ref()
            .expect("the supervisor was handed its watchdog's state");
        watchdog::expired(shared)
    }
}

/// Records each containment: whether the watchdog read expired at entry and
/// whether it returned; a closed gate holds it inside containment.
struct Observer {
    watched: Watched,
    expired_at_entry: Mutex<Vec<bool>>,
    returned: AtomicBool,
    gate: Mutex<Option<Receiver<()>>>,
}

impl Observer {
    fn new(gate: Option<Receiver<()>>) -> Arc<Self> {
        Arc::new(Self {
            watched: Watched::default(),
            expired_at_entry: Mutex::new(Vec::new()),
            returned: AtomicBool::new(false),
            gate: Mutex::new(gate),
        })
    }

    fn watch(&self, watchdog: &Watchdog) {
        self.watched.set(watchdog.shared());
    }

    fn entries(&self) -> usize {
        self.expired_at_entry.lock().unwrap().len()
    }

    /// Blocks until containment has entered once.
    fn until_entered(&self) {
        let start = Instant::now();
        while self.entries() == 0 && start.elapsed() < BOUND {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(self.entries(), 1, "containment entered");
    }
}

impl Supervisor for Observer {
    fn contain(&self) {
        let expired = self.watched.expired();
        self.expired_at_entry.lock().unwrap().push(expired);
        if let Some(gate) = self.gate.lock().unwrap().take() {
            let _ = gate.recv_timeout(BOUND);
        }
        self.returned.store(true, Ordering::Release);
    }
}

fn armed(gate: Option<Receiver<()>>) -> (Watchdog, Arc<Script>, Arc<Observer>) {
    let script = Arc::new(Script::default());
    let observer = Observer::new(gate);
    let watchdog = Watchdog::arm_with(DEADLINE, observer.clone(), script.clone()).unwrap();
    observer.watch(&watchdog);
    (watchdog, script, observer)
}

/// `Scripted` lets a test advance the clock and inspect expiry after dropping the paired `Watchdog`.
pub(crate) struct Scripted {
    script: Arc<Script>,
    shared: Shared,
    deadline: Duration,
}

pub(crate) fn scripted(supervisor: Arc<dyn Supervisor>) -> (Watchdog, Scripted) {
    let script = Arc::new(Script::default());
    let watchdog = Watchdog::arm_with(DEADLINE, supervisor, script.clone()).unwrap();
    let shared = watchdog.shared();
    let scripted = Scripted {
        script,
        shared,
        deadline: DEADLINE,
    };
    (watchdog, scripted)
}

/// The worker starts idle. [`Reserved::begin`] measures `deadline` from the scripted clock's reading at the call.
///
/// THE WORKER STANDS IN ITS IDLE WAIT AHEAD OF THE BEGIN: the reservation returns only once the worker has come to its first wait ([`Watchdog::reserve_with`]), so the begin's wake finds it inside that wait. A clock that holds the worker there from its first reading on ([`AtBegin::Crosses`]) so holds it through the gate behind the begin: a worker that first ran behind the begin would read the new time and publish the expiry with no wait, and a gate that reads the published expiry alone would then pass for one that reads the clock.
pub(crate) fn reserved_for(
    deadline: Duration,
    supervisor: Arc<dyn Supervisor>,
) -> (Reserved, Scripted) {
    let script = Arc::new(Script::default());
    let reserved = Watchdog::reserve_with(deadline, supervisor, script.clone()).unwrap();
    let shared = reserved.shared();
    let scripted = Scripted {
        script,
        shared,
        deadline,
    };
    (reserved, scripted)
}

/// [`reserved_for`] over a clock that does `at_begin` behind its first reading, the stamp of [`Reserved::begin`].
pub(crate) fn reserved_beginning(
    deadline: Duration,
    supervisor: Arc<dyn Supervisor>,
    at_begin: AtBegin,
) -> (Reserved, Scripted) {
    let (reserved, scripted) = reserved_for(deadline, supervisor);
    *scripted.script.at_begin.lock().unwrap() = Some(at_begin);
    (reserved, scripted)
}

impl Scripted {
    pub(crate) fn running(&self) -> bool {
        watchdog::running(&self.shared)
    }

    pub(crate) fn begun(&self) -> bool {
        watchdog::begun(&self.shared)
    }

    /// Waits up to `BOUND` in real time until `settled` holds, and fails the test when it does not.
    fn until(&self, settled: impl Fn() -> bool, what: &str) {
        let start = Instant::now();
        while !settled() && start.elapsed() < BOUND {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(settled(), "{what} within {BOUND:?}");
    }

    /// `pass` waits up to `BOUND` in real time for the worker to record expiry on the scripted clock.
    pub(crate) fn pass(&self) -> bool {
        self.script
            .advance_and_wake(&self.shared, self.deadline + Duration::from_secs(1));
        self.until(
            || Arc::strong_count(&self.shared) <= 2 || watchdog::expired(&self.shared),
            "the worker recorded its expiry or ended",
        );
        watchdog::expired(&self.shared)
    }

    /// After the worker records its requested timeout, `cross` sets the scripted clock to the deadline.
    /// While the hold from [`Script::cross`] is active, the worker stays in `Timer::wait` until an expiry
    /// latches or the watchdog drops.
    pub(crate) fn cross(&self) {
        self.script.until_timing();
        self.script.cross(&self.shared, self.deadline);
    }

    /// Sets the scripted clock to `now` and wakes the worker, then waits up to `BOUND` in real time until the worker
    /// recorded expiry or entered a wait for the rest of the deadline from `now`. Returns whether it recorded
    /// expiry.
    pub(crate) fn wake_at(&self, now: Duration) -> bool {
        self.script.until_timing();
        self.script.advance_and_wake(&self.shared, now);
        let left = self.deadline.saturating_sub(now);
        self.until(
            || {
                watchdog::expired(&self.shared)
                    || self.script.hold.waits.lock().unwrap().last() == Some(&left)
            },
            "the worker recorded its expiry or waited for the rest of the deadline",
        );
        watchdog::expired(&self.shared)
    }
}

#[test]
fn a_drop_before_the_deadline_joins_the_worker_without_containment() {
    let (watchdog, script, observer) = armed(None);
    assert_eq!(script.until_waiting(1), [DEADLINE]);
    assert!(!watchdog.expired());
    drop(watchdog);
    assert_eq!(observer.entries(), 0);
    assert_eq!(*script.hold.waits.lock().unwrap(), [DEADLINE]);
}

#[test]
fn the_exact_deadline_expires_and_contains_once_with_expiry_visible_at_entry() {
    let (watchdog, script, observer) = armed(None);
    script.until_waiting(1);
    script.advance_and_wake(&watchdog.shared(), DEADLINE);
    observer.until_entered();
    assert!(watchdog.expired());
    assert_eq!(*observer.expired_at_entry.lock().unwrap(), [true]);
    for _ in 0..3 {
        script.advance_and_wake(&watchdog.shared(), DEADLINE * 2);
    }
    drop(watchdog);
    assert_eq!(observer.entries(), 1, "containment runs once");
    assert!(observer.returned.load(Ordering::Acquire));
}

#[test]
fn a_spurious_wake_and_a_partial_advance_each_wait_again_for_the_remaining_time() {
    let (watchdog, script, observer) = armed(None);
    script.until_waiting(1);
    script.advance_and_wake(&watchdog.shared(), Duration::ZERO);
    assert_eq!(script.until_waiting(2), [DEADLINE, DEADLINE]);
    script.advance_and_wake(&watchdog.shared(), Duration::from_secs(4));
    assert_eq!(
        script.until_waiting(3),
        [DEADLINE, DEADLINE, Duration::from_secs(6)]
    );
    assert_eq!(observer.entries(), 0);
    assert!(!watchdog.expired());
    script.advance_and_wake(&watchdog.shared(), Duration::from_secs(9));
    script.until_waiting(4);
    script.advance_and_wake(&watchdog.shared(), DEADLINE + Duration::from_secs(1));
    observer.until_entered();
    drop(watchdog);
    assert_eq!(observer.entries(), 1);
    assert_eq!(*observer.expired_at_entry.lock().unwrap(), [true]);
}

/// The clock passes the deadline, and a drop that follows no checkpoint
/// reaches the worker first: the drop reads no clock, so the locked decision
/// is the end of the deadline, the worker returns on it and the drop joins a
/// worker that made zero containment calls.
#[test]
fn a_drop_that_wins_the_locked_race_ends_the_deadline_with_no_clock_reading() {
    let (watchdog, script, observer) = armed(None);
    assert_eq!(script.until_waiting(1), [DEADLINE]);
    let shared = watchdog.shared();
    script.advance(DEADLINE * 2);
    drop(watchdog);
    assert_eq!(observer.entries(), 0);
    assert!(
        !watchdog::expired(&shared),
        "the expiry flag stays clear after the drop"
    );
    assert_eq!(
        *script.hold.waits.lock().unwrap(),
        [DEADLINE],
        "the worker's only wait is its first, for the full deadline"
    );
}

/// The expiry reaches the worker first and its containment is gated: the
/// drop blocks until the gate opens, then returns with the worker joined,
/// and the dropping thread reads containment as returned once its drop
/// returns.
#[test]
fn an_expiry_that_wins_the_locked_race_contains_and_blocks_the_drop_until_the_gate_opens() {
    let (open, gate) = mpsc::channel();
    let (watchdog, script, observer) = armed(Some(gate));
    assert_eq!(script.until_waiting(1), [DEADLINE]);
    assert!(!watchdog.expired());
    script.advance_and_wake(&watchdog.shared(), DEADLINE);
    observer.until_entered();
    assert!(
        watchdog.expired() && !observer.returned.load(Ordering::Acquire),
        "the owner reads the expiry while containment is held at its gate"
    );
    assert_eq!(*observer.expired_at_entry.lock().unwrap(), [true]);
    let (dropped, dropping) = mpsc::channel();
    let contained = observer.clone();
    thread::spawn(move || {
        drop(watchdog);
        dropped
            .send(contained.returned.load(Ordering::Acquire))
            .unwrap();
    });
    assert_eq!(
        dropping.recv_timeout(SETTLE),
        Err(RecvTimeoutError::Timeout),
        "the drop stays blocked while containment is gated"
    );
    assert!(!observer.returned.load(Ordering::Acquire));
    open.send(()).unwrap();
    assert_eq!(
        dropping.recv_timeout(BOUND),
        Ok(true),
        "containment has returned when the drop returns"
    );
    assert_eq!(observer.entries(), 1);
}

/// The clock stands one nanosecond short of the deadline at the final
/// checkpoint: the call ends the deadline, and a clock that passes it later
/// contains nothing. A second call returns the decision already made. Behind
/// an expiry the worker recorded, the call reports that expiry.
#[test]
fn a_disarm_call_ends_a_deadline_it_finds_running_and_reports_an_expiry_the_worker_recorded() {
    let (watchdog, script, observer) = armed(None);
    assert_eq!(script.until_waiting(1), [DEADLINE]);
    let shared = watchdog.shared();
    script.advance(DEADLINE - Duration::from_nanos(1));
    assert_eq!(watchdog.disarm(), Disarm::Ended);
    script.advance_and_wake(&shared, DEADLINE * 3);
    assert_eq!(
        watchdog.disarm(),
        Disarm::Ended,
        "a clock past the deadline leaves the ended deadline ended"
    );
    drop(watchdog);
    assert_eq!(observer.entries(), 0);
    assert!(!watchdog::expired(&shared));
    assert_eq!(*script.hold.waits.lock().unwrap(), [DEADLINE]);

    let (watchdog, script, observer) = armed(None);
    script.until_waiting(1);
    script.advance_and_wake(&watchdog.shared(), DEADLINE);
    observer.until_entered();
    assert_eq!(watchdog.disarm(), Disarm::Expired);
    assert!(watchdog.expired());
    drop(watchdog);
    assert_eq!(observer.entries(), 1);
    assert_eq!(*observer.expired_at_entry.lock().unwrap(), [true]);
}

/// The clock reaches the deadline, and the worker, woken at that reading, is
/// held in its first wait until an expiry latches. The final checkpoint reads
/// the clock, latches the expiry and wakes the worker, which contains once
/// with the expiry visible at entry. The worker's only wait is its first, so
/// the expiry is the checkpoint's decision.
#[test]
fn a_disarm_call_at_the_deadline_latches_the_expiry_and_the_worker_contains_once() {
    let (watchdog, script, observer) = armed(None);
    assert_eq!(script.until_waiting(1), [DEADLINE]);
    script.cross(&watchdog.shared(), DEADLINE);
    assert!(!watchdog.expired(), "the worker published no expiry");
    assert_eq!(watchdog.disarm(), Disarm::Expired);
    assert!(watchdog.expired(), "the checkpoint published the expiry");
    assert_eq!(
        watchdog.disarm(),
        Disarm::Expired,
        "a second call returns the decision already made"
    );
    drop(watchdog);
    assert_eq!(observer.entries(), 1, "the worker contained once");
    assert_eq!(*observer.expired_at_entry.lock().unwrap(), [true]);
    assert!(observer.returned.load(Ordering::Acquire));
    assert_eq!(
        *script.hold.waits.lock().unwrap(),
        [DEADLINE],
        "the worker entered no wait behind its first"
    );
}

#[test]
fn a_due_check_leaves_a_running_deadline_armed_and_latches_one_at_its_bound() {
    let (watchdog, script, observer) = armed(None);
    assert_eq!(script.until_waiting(1), [DEADLINE]);
    script.advance(DEADLINE - Duration::from_nanos(1));
    assert!(!watchdog.due(), "a deadline with time left is not due");
    assert!(watchdog.running(), "the check left the deadline running");
    assert_eq!(watchdog.disarm(), Disarm::Ended);
    drop(watchdog);
    assert_eq!(observer.entries(), 0);

    let (watchdog, script, observer) = armed(None);
    assert_eq!(script.until_waiting(1), [DEADLINE]);
    script.cross(&watchdog.shared(), DEADLINE);
    assert!(!watchdog.expired(), "the worker published no expiry");
    assert!(watchdog.due(), "the check latched the expiry");
    assert!(watchdog.expired(), "the check published the expiry");
    assert!(watchdog.due(), "a second check returns the latched expiry");
    assert_eq!(watchdog.disarm(), Disarm::Expired);
    drop(watchdog);
    assert_eq!(observer.entries(), 1, "the worker contained once");
    assert_eq!(*observer.expired_at_entry.lock().unwrap(), [true]);
    assert_eq!(
        *script.hold.waits.lock().unwrap(),
        [DEADLINE],
        "the worker entered no wait behind its first"
    );
}

#[test]
fn a_reserved_worker_idles_until_its_begin_and_times_a_full_deadline_from_that_reading() {
    let script = Arc::new(Script::default());
    let observer = Observer::new(None);
    let reserved = Watchdog::reserve_with(DEADLINE, observer.clone(), script.clone()).unwrap();
    observer.watched.set(reserved.shared());
    assert_eq!(script.until_waiting(1), [Duration::MAX]);
    script.advance_and_wake(&reserved.shared(), DEADLINE * 3);
    assert_eq!(script.until_waiting(2), [Duration::MAX; 2]);
    assert_eq!(observer.entries(), 0, "an idle worker contains nothing");
    let watchdog = reserved.begin();
    assert_eq!(script.until_waiting(3)[2], DEADLINE);
    let short = DEADLINE * 4 - Duration::from_nanos(1);
    script.advance_and_wake(&watchdog.shared(), short);
    assert_eq!(script.until_waiting(4)[3], Duration::from_nanos(1));
    assert_eq!(observer.entries(), 0);
    script.advance_and_wake(&watchdog.shared(), DEADLINE * 4);
    observer.until_entered();
    assert_eq!(watchdog.disarm(), Disarm::Expired);
    drop(watchdog);
    assert_eq!(observer.entries(), 1);
    assert_eq!(*observer.expired_at_entry.lock().unwrap(), [true]);

    let script = Arc::new(Script::default());
    let observer = Observer::new(None);
    let reserved = Watchdog::reserve_with(DEADLINE, observer.clone(), script.clone()).unwrap();
    script.until_waiting(1);
    script.advance(DEADLINE * 2);
    drop(reserved);
    assert_eq!(
        observer.entries(),
        0,
        "a worker dropped idle contains nothing"
    );
}

/// A scripted timer whose worker is slow on its way into its first wait: the first call of `wait` pauses ahead of the wait it then makes and notes, as a thread that the host runs late comes late to its wait.
#[derive(Default)]
struct Late {
    hold: Hold,
    came: AtomicBool,
}

/// How long a [`Late`] timer's worker pauses ahead of its first wait.
const LATE: Duration = Duration::from_millis(300);

impl Timer for Arc<Late> {
    fn now(&self) -> Duration {
        Duration::ZERO
    }

    fn wait<'a>(
        &self,
        state: MutexGuard<'a, State>,
        wake: &Condvar,
        timeout: Duration,
    ) -> MutexGuard<'a, State> {
        if !self.came.swap(true, Ordering::SeqCst) {
            thread::sleep(LATE);
        }
        self.hold.wait(state, wake, timeout)
    }
}

/// THE RESERVATION RETURNS BEHIND THE WORKER'S FIRST WAIT: over a timer whose worker pauses ahead of its first wait, the reservation returns with that wait entered and noted, read at once behind the return, with no wait of the case's own. A thread asks for memory of its own where it starts, so a start that takes its reservation ahead of its probe has that thread's start behind it by the return.
///
/// The case rejects a reservation that returns behind its spawn: the worker then still stands in its pause, or has not run, and no wait is noted.
#[test]
fn a_reservation_returns_only_behind_its_worker_s_first_wait() {
    let late = Arc::new(Late::default());
    let observer = Observer::new(None);
    let reserved = Watchdog::reserve_with(DEADLINE, observer.clone(), late.clone()).unwrap();
    assert_eq!(
        *late.hold.waits.lock().unwrap(),
        [Duration::MAX],
        "the worker stands in its idle wait where its reservation returns"
    );
    drop(reserved);
    assert_eq!(
        observer.entries(),
        0,
        "a worker dropped idle contains nothing"
    );
}

#[test]
fn a_checkpoint_measures_a_deadline_from_a_begin_at_a_later_clock_reading() {
    for (short, decided, checked) in [
        (Duration::from_nanos(1), Disarm::Ended, true),
        (Duration::ZERO, Disarm::Expired, true),
        (Duration::from_nanos(1), Disarm::Ended, false),
        (Duration::ZERO, Disarm::Expired, false),
    ] {
        let script = Arc::new(Script::default());
        let observer = Observer::new(None);
        let reserved = Watchdog::reserve_with(DEADLINE, observer.clone(), script.clone()).unwrap();
        observer.watched.set(reserved.shared());
        script.until_waiting(1);
        script.advance(DEADLINE * 3);
        let watchdog = reserved.begin();
        script.until_timing();
        assert!(
            !watchdog.due(),
            "a deadline begun at three bounds on the clock has its whole bound left"
        );
        script.cross(&watchdog.shared(), DEADLINE * 4 - short);
        if checked {
            let due = decided == Disarm::Expired;
            assert_eq!(watchdog.due(), due, "{short:?}");
            assert_eq!(watchdog.expired(), due, "{short:?}: the check's own latch");
        }
        assert_eq!(watchdog.disarm(), decided, "{short:?} {checked}");
        drop(watchdog);
        let contained = usize::from(decided == Disarm::Expired);
        assert_eq!(observer.entries(), contained, "{short:?} {checked}");
    }
}

#[test]
fn a_disarm_call_racing_the_worker_s_expiry_ends_uncontained_or_reports_the_containment() {
    for round in 0..64 {
        let (watchdog, script, observer) = armed(None);
        script.until_waiting(1);
        let shared = watchdog.shared();
        let outcome = thread::scope(|scope| {
            let wake = scope.spawn(|| script.advance_and_wake(&shared, DEADLINE));
            let outcome = watchdog.disarm();
            wake.join().unwrap();
            outcome
        });
        drop(watchdog);
        let contained = usize::from(outcome == Disarm::Expired);
        assert_eq!(observer.entries(), contained, "round {round}: {outcome:?}");
        assert_eq!(
            watchdog::expired(&shared),
            outcome == Disarm::Expired,
            "round {round}"
        );
    }
}

fn idle() -> (Rearmable, Arc<Script>, Arc<Observer>) {
    let script = Arc::new(Script::default());
    let observer = Observer::new(None);
    let watchdog = Rearmable::idle_with(DEADLINE, observer.clone(), script.clone()).unwrap();
    observer.watched.set(watchdog.shared());
    (watchdog, script, observer)
}

#[test]
fn an_idle_worker_never_contains_and_a_rearm_times_a_full_deadline_from_its_own_reading() {
    let (mut watchdog, script, observer) = idle();
    assert_eq!(script.until_waiting(1), [Duration::MAX]);
    script.advance_and_wake(&watchdog.shared(), DEADLINE * 3);
    assert_eq!(script.until_waiting(2), [Duration::MAX; 2]);
    assert!(watchdog.rearm());
    assert_eq!(script.until_waiting(3)[2], DEADLINE);
    script.advance_and_wake(&watchdog.shared(), DEADLINE * 3 + Duration::from_secs(9));
    assert_eq!(script.until_waiting(4)[3], Duration::from_secs(1));
    assert_eq!(observer.entries(), 0);
    script.advance_and_wake(&watchdog.shared(), DEADLINE * 4);
    observer.until_entered();
    assert!(watchdog.disarm(), "the disarm reports the expiry");
    assert!(observer.returned.load(Ordering::Acquire));
    assert_eq!(*observer.expired_at_entry.lock().unwrap(), [true]);
    assert!(!watchdog.rearm(), "an expired worker refuses a rearm");
    drop(watchdog);
    assert_eq!(observer.entries(), 1);
}

#[test]
fn a_disarm_before_the_deadline_returns_the_worker_to_idle_for_the_next_rearm() {
    let (mut watchdog, script, observer) = idle();
    script.until_waiting(1);
    assert!(watchdog.rearm());
    assert_eq!(script.until_waiting(2)[1], DEADLINE);
    assert!(!watchdog.disarm());
    script.advance_and_wake(&watchdog.shared(), DEADLINE * 2);
    assert_eq!(script.until_waiting(3)[2], Duration::MAX);
    assert_eq!(observer.entries(), 0);
    assert!(watchdog.rearm());
    assert_eq!(script.until_waiting(4)[3], DEADLINE);
    drop(watchdog);
    assert_eq!(observer.entries(), 0);
}

#[test]
fn a_disarm_reads_a_deadline_reached_since_the_last_due_check_and_contains_once() {
    let short = DEADLINE - Duration::from_nanos(1);
    for (reading, expired) in [(short, false), (DEADLINE, true)] {
        let (mut watchdog, script, observer) = idle();
        script.until_waiting(1);
        assert!(watchdog.rearm(), "{reading:?}");
        assert_eq!(script.until_waiting(2)[1], DEADLINE, "{reading:?}");
        assert!(!watchdog.due(), "{reading:?}: the check finds time left");
        script.wake(&watchdog.shared());
        assert_eq!(script.until_waiting(3)[2], DEADLINE, "{reading:?}");
        script.cross(&watchdog.shared(), reading);
        assert_eq!(watchdog.disarm(), expired, "{reading:?}");
        assert_eq!(watchdog.expired(), expired, "{reading:?}");
        assert_eq!(observer.entries(), usize::from(expired), "{reading:?}");
        assert_eq!(
            *observer.expired_at_entry.lock().unwrap(),
            vec![true; usize::from(expired)],
            "{reading:?}: the expiry is published at containment entry"
        );
        assert_eq!(watchdog.rearm(), !expired, "{reading:?}: the next arm");
        drop(watchdog);
        assert_eq!(observer.entries(), usize::from(expired), "{reading:?}");
        let waits = script.hold.waits.lock().unwrap().clone();
        assert_eq!(waits[0], Duration::MAX, "{reading:?}");
        assert!(
            waits.len() >= 3 && waits[1..].iter().all(|wait| *wait == DEADLINE),
            "{reading:?}: each wait behind the arm asked the whole deadline, and the hold kept the \
             worker in its wait from the crossing on: {waits:?}"
        );
    }
}

/// `Rearmable::disarm` returns `true` for a latched expiry only after `Supervisor::contain` returns.
#[test]
fn a_disarm_of_a_latched_expiry_returns_behind_the_containment_s_return() {
    for by_due in [false, true] {
        let (open, gate) = mpsc::channel();
        let script = Arc::new(Script::default());
        let observer = Observer::new(Some(gate));
        let mut watchdog =
            Rearmable::idle_with(DEADLINE, observer.clone(), script.clone()).unwrap();
        observer.watched.set(watchdog.shared());
        script.until_waiting(1);
        assert!(watchdog.rearm());
        assert_eq!(script.until_waiting(2)[1], DEADLINE);
        script.cross(&watchdog.shared(), DEADLINE);
        if by_due {
            assert!(watchdog.due(), "the check latches the expiry");
        }
        let (done, returned) = mpsc::channel();
        let contained = observer.clone();
        let owner = thread::spawn(move || {
            let expired = watchdog.disarm();
            done.send(contained.returned.load(Ordering::Acquire))
                .unwrap();
            (expired, watchdog)
        });
        observer.until_entered();
        assert_eq!(
            returned.recv_timeout(SETTLE),
            Err(RecvTimeoutError::Timeout),
            "due {by_due}: the disarm stays in its join while the containment runs"
        );
        assert!(!observer.returned.load(Ordering::Acquire));
        open.send(()).unwrap();
        assert_eq!(
            returned.recv_timeout(BOUND),
            Ok(true),
            "due {by_due}: the containment had returned when the disarm returned"
        );
        let (expired, watchdog) = owner.join().unwrap();
        assert!(expired, "due {by_due}: the disarm reports the expiry");
        drop(watchdog);
        assert_eq!(observer.entries(), 1, "due {by_due}");
    }
}

#[test]
fn the_monotonic_timer_expires_a_short_deadline_and_a_drop_ends_a_long_one_within_bounds() {
    let observer = Observer::new(None);
    let watchdog = Watchdog::arm(Duration::from_millis(20), observer.clone()).unwrap();
    observer.watch(&watchdog);
    let start = Instant::now();
    while !watchdog.expired() && start.elapsed() < BOUND {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(watchdog.expired(), "the real clock reached the deadline");
    drop(watchdog);
    assert_eq!(observer.entries(), 1);
    assert_eq!(*observer.expired_at_entry.lock().unwrap(), [true]);
    assert!(observer.returned.load(Ordering::Acquire));

    let observer = Observer::new(None);
    let watchdog = Watchdog::arm(Duration::from_secs(600), observer.clone()).unwrap();
    observer.watch(&watchdog);
    let start = Instant::now();
    drop(watchdog);
    assert!(
        start.elapsed() < BOUND,
        "the drop joins the worker promptly"
    );
    assert_eq!(observer.entries(), 0);
}

#[test]
fn the_monotonic_timer_idles_past_its_deadline_and_expires_a_rearmed_one() {
    let deadline = Duration::from_millis(20);
    let observer = Observer::new(None);
    let mut watchdog = Rearmable::idle(deadline, observer.clone()).unwrap();
    observer.watched.set(watchdog.shared());
    thread::sleep(deadline * 3);
    assert!(!watchdog.expired(), "an idle worker never expires");
    assert!(watchdog.rearm());
    let start = Instant::now();
    while !watchdog.expired() && start.elapsed() < BOUND {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        watchdog.expired(),
        "the real clock reached the rearmed deadline"
    );
    assert!(watchdog.disarm());
    assert_eq!(observer.entries(), 1);
    assert_eq!(*observer.expired_at_entry.lock().unwrap(), [true]);
    assert!(observer.returned.load(Ordering::Acquire));
}

/// A supervisor whose containment unwinds. It counts each request. With a record, the panic's payload is a
/// [`Bomb`] over that record, whose destructor writes there and panics.
#[derive(Default)]
struct Unwinding(Mutex<u32>, Option<Dropped>);

impl Supervisor for Unwinding {
    fn contain(&self) {
        *self.0.lock().unwrap() += 1;
        if let Some(dropped) = &self.1 {
            std::panic::panic_any(Bomb(Arc::clone(dropped)));
        }
        panic!("containment unwinds");
    }
}

/// A disarm behind a containment that unwound reports the expiry, and it runs no destructor of that panic's
/// payload: under a payload whose destructor panics, the disarm still returns and the payload's record stays
/// empty.
///
/// The second row rejects a disarm that drops the payload at its join, which unwinds with the destructor's
/// panic and leaves `bomb` in the record.
#[test]
fn a_containment_that_unwinds_still_lets_the_disarm_report_the_expiry() {
    for dropped in [None, Some(Dropped::default())] {
        let script = Arc::new(Script::default());
        let supervisor = Arc::new(Unwinding(Mutex::new(0), dropped.clone()));
        let mut watchdog =
            Rearmable::idle_with(DEADLINE, supervisor.clone(), script.clone()).unwrap();
        script.until_waiting(1);
        assert!(watchdog.rearm());
        script.until_waiting(2);
        script.advance_and_wake(&watchdog.shared(), DEADLINE);
        let start = Instant::now();
        while !watchdog.expired() && start.elapsed() < BOUND {
            thread::sleep(Duration::from_millis(5));
        }
        let disarmed = catch_unwind(AssertUnwindSafe(|| watchdog.disarm())).ok();
        let ran = dropped.map_or_else(Vec::new, |dropped| dropped.lock().unwrap().clone());
        assert_eq!(
            (disarmed, ran),
            (Some(true), Vec::new()),
            "the disarm reports the expiry and runs no destructor of the payload"
        );
        assert_eq!(*supervisor.0.lock().unwrap(), 1);
        assert!(!watchdog.rearm(), "an expired worker refuses a rearm");
        drop(watchdog);
    }
}

/// A dropped watchdog forgets the payload of a panic that ended its worker: under a supervisor whose
/// containment unwinds with a payload whose destructor panics, the drop returns in a body that returns, and
/// in a body that unwinds the body's own panic reaches its catch with its own payload. Neither drop runs the
/// payload's destructor, so each record stays empty. A deadline of zero is passed at every reading of the
/// clock, so the final checkpoint reads the expiry and the worker contains whichever thread comes first.
///
/// The case runs in a child, since a drop that drops the payload on a thread that unwinds aborts the process:
/// that drop fails the case at the child's end. The first row rejects a drop that forgets the payload only on
/// a thread that unwinds, and both rows reject a drop that drops it inside a catch, which leaves `bomb` in
/// the record.
#[test]
fn a_dropped_watchdog_forgets_the_payload_of_a_panic_that_ended_its_worker() {
    const ID: &str = "native::watchdog_tests::a_dropped_watchdog_forgets_the_payload_of_a_panic_that_ended_its_worker";
    const WORDS: &str = "the case's body unwinds with its watchdog";
    crate::exact_child::run(ID, Duration::from_secs(60), || {
        let row = |unwinds: bool| {
            let ends = if unwinds { "panics" } else { "returns" };
            eprintln!("row: the watchdog's drop in a body that {ends}");
            let dropped = Dropped::default();
            let supervisor = Arc::new(Unwinding(Mutex::new(0), Some(dropped.clone())));
            let watchdog = Watchdog::arm(Duration::ZERO, supervisor.clone()).unwrap();
            assert_eq!(watchdog.disarm(), Disarm::Expired);
            let body = move || {
                let _owned = watchdog;
                if unwinds {
                    std::panic::panic_any(WORDS);
                }
            };
            let ended = catch_unwind(AssertUnwindSafe(body)).err();
            let ended =
                ended.map(|panic| *panic.downcast_ref::<&str>().unwrap_or(&"another payload"));
            let asked = *supervisor.0.lock().unwrap();
            (ended, asked, dropped.lock().unwrap().clone())
        };
        assert_eq!(
            [row(false), row(true)],
            [(None, 1, Vec::new()), (Some(WORDS), 1, Vec::new())],
            "each row: the panic its body ended with, the supervisor's requests, the destructors that ran"
        );
    });
}

const STALL_CHILD: &str = "native::watchdog_tests::a_stall_child";
const STALL_SCENARIO: &str = "KESTRIKE_WATCHDOG_STALL";
const ENTERED: &str = "contained with expiry visible";
const WITNESSES: usize = 3;
const BLOCKED: &str = "drop blocked";

/// Holds its caller inside containment for the rest of the process after
/// reporting entry with the expiry it saw.
struct Stalling {
    watched: Watched,
    parked: Sender<()>,
}

/// `STRAY` bounds a stall child's lifetime if its parent is killed.
const STRAY: Duration = Duration::from_secs(600);

fn stall_until_killed() -> ! {
    let start = Instant::now();
    while start.elapsed() < STRAY {
        thread::park_timeout(STRAY);
    }
    std::process::exit(4)
}

impl Supervisor for Stalling {
    fn contain(&self) {
        let expired = self.watched.expired();
        exact_child::report(if expired {
            ENTERED
        } else {
            "contained before expiry"
        });
        self.parked.send(()).unwrap();
        loop {
            thread::park();
        }
    }
}

#[test]
fn a_stall_child() {
    if !exact_child::is_child(STALL_CHILD) {
        return;
    }
    exact_child::report(&exact_child::entered(STALL_CHILD));
    let (parked, entered) = mpsc::channel();
    let supervisor = Arc::new(Stalling {
        watched: Watched::default(),
        parked,
    });
    let watchdog = Watchdog::arm(Duration::from_millis(20), supervisor.clone()).unwrap();
    supervisor.watched.set(watchdog.shared());
    entered.recv_timeout(BOUND).unwrap();
    if std::env::var_os(STALL_SCENARIO).is_some_and(|scenario| scenario == "exit-after-entry") {
        std::process::exit(0);
    }
    let (dropped, dropping) = mpsc::channel();
    thread::spawn(move || {
        drop(watchdog);
        dropped.send(()).unwrap();
    });
    if dropping.recv_timeout(SETTLE) == Err(RecvTimeoutError::Timeout) {
        exact_child::report(BLOCKED);
    } else {
        exact_child::report("drop returned");
    }
    stall_until_killed()
}

/// The stall child's run as the parent saw it: its reports in order and
/// how the supervisor ended it.
#[derive(Debug)]
struct Stall {
    reports: Vec<String>,
    outcome: Outcome,
}

fn stall(scenario: &[(&str, &str)]) -> Stall {
    let scenario: Vec<_> = (scenario.iter())
        .map(|&(key, value)| (key, OsStr::new(value)))
        .collect();
    let mut child = ExactChild::spawn(STALL_CHILD, &scenario).unwrap();
    let until = Instant::now() + BOUND;
    let mut reports = Vec::new();
    for _ in 0..WITNESSES {
        let Some(report) = child.next_report(until) else {
            break;
        };
        reports.push(report);
    }
    let outcome = child.finish(Instant::now() + SETTLE);
    Stall { reports, outcome }
}

/// The parent requires three reports in order: the child's entry report,
/// containment entered with expiry visible, and the blocked drop; then a
/// stall the deadline ended.
fn witnessed(stall: &Stall) -> Result<(), String> {
    let expected: [String; WITNESSES] = [
        exact_child::entered(STALL_CHILD),
        ENTERED.into(),
        BLOCKED.into(),
    ];
    if stall.reports != expected {
        return Err(format!("witnesses {:?}", stall.reports));
    }
    match &stall.outcome {
        Outcome::Stalled { .. } => Ok(()),
        other => Err(format!("ended {other:?}")),
    }
}

#[test]
fn a_stalled_containment_is_witnessed_with_a_blocked_drop_then_killed() {
    let stall = stall(&[]);
    assert_eq!(witnessed(&stall), Ok(()), "{stall:?}");
}

#[test]
fn a_child_that_exits_after_entry_lacks_the_blocked_drop_witness_and_fails() {
    let stall = stall(&[(STALL_SCENARIO, "exit-after-entry")]);
    let refused = witnessed(&stall).unwrap_err();
    assert!(refused.starts_with("witnesses"), "{refused}: {stall:?}");
    assert!(matches!(stall.outcome, Outcome::Failed { .. }), "{stall:?}");
}

mod replay;
