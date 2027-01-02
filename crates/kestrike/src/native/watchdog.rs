//! The teardown and recovery watchdogs and the supervisor they escalate to.
//!
//! A teardown step is a native call that can stall while the device still
//! reaches memory, and the device can keep reaching it after the process
//! exits. The stalled call stays in place and its memory stays held: at
//! expiry the watchdog asks the [`Supervisor`] to fence the endpoint and
//! reset the device or host, and marks itself expired so the teardown skips
//! every later step and keeps the memory held.
//!
//! Disarm and expiry are decided under the state's mutex, once. The worker
//! decides expiry when it finds the deadline passed on the timer's clock.
//! [`Watchdog::disarm`], the final checkpoint of the owner, reads the same
//! clock against the arm's reading under the lock: inside the deadline it
//! commits the worker to skip containment, and at or past the deadline it
//! latches the expiry and wakes the worker, which asks the supervisor to
//! contain before it honors a drop. [`Watchdog::due`], the owner's check
//! between two native stages, reads the same clock under the lock: at or
//! past the deadline it latches the expiry and wakes the worker, and a
//! deadline with time left keeps running. Each check and its decision share
//! one hold of the lock. An expiry is published under the lock before the
//! supervisor runs, so containment entry always sees the watchdog expired.
//! A drop that follows no checkpoint ends the deadline with no clock
//! reading, so an owner makes the final checkpoint at every exit of the
//! work its deadline bounds, an error's among them, as the bring-up's
//! release does behind each watched stage that refuses and, through the
//! drop of the value it holds its watchdog in, behind a stage that
//! unwinds. The loop's time
//! source and timed wait are one [`Timer`] bound when the worker starts.
//!
//! In-place recovery reuses one worker across its episodes through
//! [`Rearmable`]: the worker starts idle, each episode's arm stamps its start
//! instant under the lock and wakes the worker. For a running deadline whose
//! expiry is still unlatched, [`Rearmable::disarm`] checks the clock under
//! the same lock it holds to clear the stamp. [`Rearmable::due`] checks the running episode's
//! deadline under the lock: at or past the deadline it latches the expiry
//! and wakes the worker. The worker contains at most once; after an expiry it
//! ends and every later arm is refused. [`Reserved`] starts a one-shot
//! worker idle and is handed out only once that worker stands in its first
//! wait, and [`Reserved::begin`] stamps the deadline's start under
//! the lock and wakes the worker.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use kept_threads::forget_payload;

/// The process supervisor, which can fence this endpoint and reset its
/// devices or host. [`contain`](Self::contain) runs on the watchdog's thread
/// when a teardown missed its deadline, possibly while the owner thread is
/// still inside a stalled call, so `contain` works only with state shared
/// across threads. Dropping the watchdog waits until `contain` has returned or
/// unwound, so the owner thread stays parked until the supervisor has acted
/// on the request or its `contain` has panicked.
/// A `contain` that panics has contained nothing: the watchdog's worker ends
/// with the panic, and the watchdog's drop then joins a thread that has
/// unwound and returns with nothing contained; a port's stop passes the
/// panic to the stop's caller, and a port dropped on a thread that already
/// unwinds ends it in its drop. Such a drop asks at most once: through its stop,
/// or itself where its stop panicked ahead of its request.
pub trait Supervisor: Send + Sync {
    fn contain(&self);

    /// Whether the supervisor observed the containment it was asked for take
    /// effect; a supervisor that observes no such proof reports `false`.
    fn verified(&self) -> bool {
        false
    }

    fn leaves(&self) -> bool {
        false
    }

    fn shares(&self) -> bool {
        false
    }
}

#[derive(Debug, Default)]
pub struct Asked(AtomicU32);

impl Asked {
    pub fn requests(&self) -> u32 {
        self.0.load(Ordering::Acquire)
    }
}

impl Supervisor for Asked {
    fn contain(&self) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }

    fn shares(&self) -> bool {
        true
    }
}

/// The worker's time source and timed wait, shared by the owner and the
/// worker. `now` is a reading on the timer's own clock, and a deadline runs
/// from the reading its start took. The owner reads `now` to stamp a
/// deadline's start and, with the state lock held, at each of its checks,
/// between stages and at the final checkpoint. The worker calls both
/// methods with the state lock held; `wait` is the one point that releases
/// it.
pub(crate) trait Timer: Send + Sync + 'static {
    fn now(&self) -> Duration;

    /// Waits on `wake` for up to `timeout`, releasing `state` meanwhile and
    /// returning it relocked; a wake before the timeout returns early.
    fn wait<'a>(
        &self,
        state: MutexGuard<'a, State>,
        wake: &Condvar,
        timeout: Duration,
    ) -> MutexGuard<'a, State>;
}

// the production timer: elapsed since the worker's start, over `Condvar::wait_timeout`
struct Monotonic(Instant);

impl Timer for Monotonic {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }

    fn wait<'a>(
        &self,
        state: MutexGuard<'a, State>,
        wake: &Condvar,
        timeout: Duration,
    ) -> MutexGuard<'a, State> {
        wake.wait_timeout(state, timeout)
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }
}

/// The watchdog's locked state: `done` once the final checkpoint ended the
/// deadline or the watchdog dropped, `expired` once the worker or one of the
/// owner's checks decided expiry, `armed`, the instant on the timer's clock
/// the running deadline started, `None` while the worker idles, and
/// `standing` once the worker has come to its first wait.
#[derive(Default)]
pub(crate) struct State {
    done: bool,
    expired: bool,
    armed: Option<Duration>,
    standing: bool,
}

#[cfg(test)]
impl State {
    pub(crate) fn decided(&self) -> bool {
        self.expired || self.done
    }
}

/// The state and the condvar the owner uses to wake the worker, shared
/// between the [`Watchdog`] and its thread.
pub(crate) type Shared = Arc<(Mutex<State>, Condvar)>;

/// What [`Watchdog::disarm`] decided: `Ended` when it found the deadline
/// running and ended it, `Expired` when the deadline had passed, by the
/// worker's decision, by an earlier check of the owner between stages or by
/// the checkpoint's own reading of the clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Disarm {
    Ended,
    Expired,
}

/// A one-shot deadline over one teardown or one bounded run of native
/// calls. [`disarm`](Self::disarm) is its final checkpoint; dropping it ends
/// it.
pub struct Watchdog {
    shared: Shared,
    timer: Arc<dyn Timer>,
    deadline: Duration,
    thread: Option<JoinHandle<()>>,
}

impl Watchdog {
    /// Starts the deadline. At expiry, unless disarmed first, it marks
    /// itself expired and calls `supervisor`.
    ///
    /// # Errors
    ///
    /// The OS error when the watchdog thread cannot start.
    pub fn arm(deadline: Duration, supervisor: Arc<dyn Supervisor>) -> std::io::Result<Self> {
        Self::arm_with(deadline, supervisor, Monotonic(Instant::now()))
    }

    /// [`arm`](Self::arm) over `timer`, whose clock the deadline is measured
    /// on and whose wait the worker blocks in.
    ///
    /// # Errors
    ///
    /// The OS error when the watchdog thread cannot start.
    pub(crate) fn arm_with(
        deadline: Duration,
        supervisor: Arc<dyn Supervisor>,
        timer: impl Timer,
    ) -> std::io::Result<Self> {
        Self::start(
            "teardown-watchdog",
            deadline,
            supervisor,
            Arc::new(timer),
            true,
        )
    }

    /// Starts the worker of a deadline that [`Reserved::begin`] starts
    /// later, so the thread exists before the work the deadline bounds.
    ///
    /// THE RESERVATION RETURNS BEHIND THE WORKER'S FIRST WAIT: a thread asks
    /// for memory of its own where it starts, on the new thread and at a
    /// time that no call of its spawner chooses. So this waits, with no
    /// bound, until the worker has come to its first wait, which the worker
    /// notes under the state's lock ahead of that wait: by the return the
    /// thread's start lies behind, and the worker asks for nothing more
    /// until it is asked to contain. A worker that never comes to its wait
    /// holds the caller here, ahead of the work the deadline bounds.
    ///
    /// # Errors
    ///
    /// The OS error when the watchdog thread cannot start.
    pub(crate) fn reserve(
        deadline: Duration,
        supervisor: Arc<dyn Supervisor>,
    ) -> std::io::Result<Reserved> {
        Self::reserve_with(deadline, supervisor, Monotonic(Instant::now()))
    }

    /// # Errors
    ///
    /// The OS error when the watchdog thread cannot start.
    pub(crate) fn reserve_with(
        deadline: Duration,
        supervisor: Arc<dyn Supervisor>,
        timer: impl Timer,
    ) -> std::io::Result<Reserved> {
        let watchdog = Self::start(
            "teardown-watchdog",
            deadline,
            supervisor,
            Arc::new(timer),
            false,
        )?;
        let (lock, wake) = &*watchdog.shared;
        let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        while !state.standing {
            state = wake.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        drop(state);
        Ok(Reserved(watchdog))
    }

    /// Spawns the worker thread `name`. With `armed`, the deadline starts at
    /// the timer's current reading; otherwise the worker idles until a
    /// rearm or a begin.
    fn start(
        name: &str,
        deadline: Duration,
        supervisor: Arc<dyn Supervisor>,
        timer: Arc<dyn Timer>,
        armed: bool,
    ) -> std::io::Result<Self> {
        let state = State {
            armed: armed.then(|| timer.now()),
            ..State::default()
        };
        let shared: Shared = Arc::new((Mutex::new(state), Condvar::new()));
        let watched = Arc::clone(&shared);
        let clock = Arc::clone(&timer);
        let thread = thread::Builder::new()
            .name(name.into())
            .spawn(move || run(&watched, deadline, &*clock, &*supervisor))?;
        Ok(Self {
            shared,
            timer,
            deadline,
            thread: Some(thread),
        })
    }

    /// Whether expiry was decided: the worker found the deadline passed on
    /// its clock, or one of the owner's checks did, between stages or at the
    /// final checkpoint.
    pub fn expired(&self) -> bool {
        expired(&self.shared)
    }

    /// The final checkpoint of the deadline. With the state lock held it
    /// reads the timer's clock against the arm's reading and decides once.
    /// Inside the deadline it ends the deadline, so the worker skips
    /// containment, and returns `Ended`. At or past the deadline it latches
    /// the expiry, wakes the worker to contain and returns `Expired`, as it
    /// does for an expiry the worker decided. A later call returns the
    /// decision already made.
    pub(crate) fn disarm(&self) -> Disarm {
        let (lock, wake) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.expired && !state.done {
            if self.passed(&state) {
                state.expired = true;
            } else {
                state.done = true;
            }
        }
        let decided = if state.expired {
            Disarm::Expired
        } else {
            Disarm::Ended
        };
        drop(state);
        wake.notify_all();
        decided
    }

    /// `due` checks the deadline between two native stages. Under the state
    /// lock, `due` latches expiration when a running deadline reaches its
    /// bound, and wakes the worker; a deadline with time left keeps
    /// running. `due` returns `true` for an expiry that it, the worker or the
    /// final checkpoint decided, and `false` for a deadline with time left,
    /// for one that has not begun and for one that ended. The check gates
    /// the start of the next stage; a native call in flight runs to its
    /// return.
    pub(crate) fn due(&self) -> bool {
        let (lock, wake) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.expired && !state.done && self.passed(&state) {
            state.expired = true;
            wake.notify_all();
        }
        state.expired
    }

    fn passed(&self, state: &State) -> bool {
        state
            .armed
            .is_some_and(|at| remaining(&*self.timer, at, self.deadline).is_none())
    }

    /// The state the worker decides under, for a test's supervisor to read
    /// at containment entry, and a wake of the worker's wait.
    #[cfg(test)]
    pub(crate) fn shared(&self) -> Shared {
        Arc::clone(&self.shared)
    }

    #[cfg(test)]
    pub(crate) fn running(&self) -> bool {
        running(&self.shared)
    }

    /// The owner alone checks the deadline. While armed, each check sees one second remaining because the clock
    /// stays at zero.
    #[cfg(test)]
    pub(crate) fn standing() -> Self {
        struct Still;
        impl Timer for Still {
            fn now(&self) -> Duration {
                Duration::ZERO
            }

            fn wait<'a>(
                &self,
                state: MutexGuard<'a, State>,
                wake: &Condvar,
                _: Duration,
            ) -> MutexGuard<'a, State> {
                wake.wait(state).unwrap_or_else(PoisonError::into_inner)
            }
        }
        let state = State {
            armed: Some(Duration::ZERO),
            ..State::default()
        };
        Self {
            shared: Arc::new((Mutex::new(state), Condvar::new())),
            timer: Arc::new(Still),
            deadline: Duration::from_secs(1),
            thread: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn watched(&self) -> bool {
        self.thread.is_some()
    }
}

/// A watchdog worker that idles until [`begin`](Self::begin) starts its
/// deadline. Dropping it ends the worker.
pub(crate) struct Reserved(Watchdog);

impl Reserved {
    /// `begin` stamps the deadline's start under the state lock and wakes
    /// the existing worker.
    pub(crate) fn begin(self) -> Watchdog {
        let (lock, wake) = &*self.0.shared;
        let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        state.armed = Some(self.0.timer.now());
        // The notified worker can reacquire the state lock only after `begin` releases it.
        wake.notify_all();
        drop(state);
        self.0
    }

    #[cfg(test)]
    pub(crate) fn shared(&self) -> Shared {
        self.0.shared()
    }

    #[cfg(test)]
    pub(crate) fn deadline(&self) -> Duration {
        self.0.deadline
    }
}

#[cfg(test)]
pub(crate) fn running(shared: &Shared) -> bool {
    let state = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
    state.armed.is_some() && !state.done && !state.expired
}

#[cfg(test)]
pub(crate) fn armed(shared: &Shared) -> Option<Duration> {
    shared
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .armed
}

#[cfg(test)]
pub(crate) fn begun(shared: &Shared) -> bool {
    let state = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
    state.armed.is_some()
}

/// One watchdog worker that every recovery episode reuses by rearming its
/// deadline. It runs [`Watchdog`]'s worker loop and contains at most once.
/// Dropping it ends the worker, and a `contain` the worker entered has
/// returned or unwound before the drop returns.
pub(crate) struct Rearmable(Watchdog);

impl Rearmable {
    /// A worker of `deadline` over `supervisor` that idles until
    /// [`rearm`](Self::rearm) starts a deadline.
    ///
    /// # Errors
    ///
    /// The OS error when the watchdog thread cannot start.
    pub(crate) fn idle(
        deadline: Duration,
        supervisor: Arc<dyn Supervisor>,
    ) -> std::io::Result<Self> {
        let timer = Arc::new(Monotonic(Instant::now()));
        Watchdog::start("recovery-watchdog", deadline, supervisor, timer, false).map(Self)
    }

    #[cfg(test)]
    pub(crate) fn idle_with(
        deadline: Duration,
        supervisor: Arc<dyn Supervisor>,
        timer: impl Timer,
    ) -> std::io::Result<Self> {
        let timer = Arc::new(timer);
        Watchdog::start("recovery-watchdog", deadline, supervisor, timer, false).map(Self)
    }

    /// Starts a deadline at the timer's current reading, wakes the worker to
    /// time it, and returns `true`. After the worker, [`due`](Self::due) or
    /// [`disarm`](Self::disarm) latched expiry, `rearm` returns `false` and
    /// the state stays expired.
    ///
    /// # Panics
    ///
    /// - In debug builds, if a deadline is running: each rearm follows a
    ///   [`disarm`](Self::disarm).
    pub(crate) fn rearm(&self) -> bool {
        let (lock, wake) = &*self.0.shared;
        let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if state.expired {
            return false;
        }
        debug_assert!(state.armed.is_none(), "each rearm follows a disarm");
        state.armed = Some(self.0.timer.now());
        drop(state);
        wake.notify_all();
        true
    }

    /// `due` checks the running episode's deadline. Under the state lock it
    /// reads the timer's clock against the arm's reading. At or past the
    /// deadline it latches the expiry and wakes the worker, which contains.
    /// `due` returns `true` for an expiry that `due`, the worker, or an earlier
    /// [`disarm`](Self::disarm) latched, and
    /// `false` for a deadline with time left and for an idle worker. The
    /// owner calls it before and after each stage of an episode, so a stage
    /// that returned at or past the deadline is an expiry whichever thread
    /// reaches the lock first.
    pub(crate) fn due(&self) -> bool {
        self.0.due()
    }

    /// For a running deadline whose expiry is still unlatched, `disarm`
    /// checks the clock under the same lock it holds to clear the deadline
    /// stamp. At or past the deadline it latches the expiry and wakes the
    /// worker. `disarm` returns the expiry flag. With the flag set, `disarm`
    /// joins the worker where a worker handle remains, so
    /// `Supervisor::contain` has returned or unwound before `disarm` returns;
    /// a later `disarm` call finds the worker joined and returns the flag.
    /// The payload of a `contain` that unwound is forgotten and never dropped.
    /// With the flag clear, the worker idles until the next
    /// [`rearm`](Self::rearm).
    pub(crate) fn disarm(&mut self) -> bool {
        let expired = {
            let (lock, wake) = &*self.0.shared;
            let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
            if !state.expired && self.0.passed(&state) {
                state.expired = true;
                wake.notify_all();
            }
            state.armed = None;
            state.expired
        };
        if expired && let Some(thread) = self.0.thread.take() {
            forget_payload(thread.join());
        }
        expired
    }

    /// `expired` reads the expiry flag under the lock. The worker,
    /// [`due`](Self::due), or [`disarm`](Self::disarm) can latch expiry.
    #[cfg(test)]
    pub(crate) fn expired(&self) -> bool {
        self.0.expired()
    }

    #[cfg(test)]
    pub(crate) fn shared(&self) -> Shared {
        self.0.shared()
    }
}

/// Reads `expired` under the lock, so a read after the worker released the
/// lock to run the supervisor sees the expiry.
pub(crate) fn expired(shared: &Shared) -> bool {
    shared
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .expired
}

/// The time left of a deadline that started at `at` on `timer`'s clock, or
/// `None` once that clock reads the deadline or later. The worker and each
/// of the owner's checks decide expiry by this reading.
fn remaining(timer: &dyn Timer, at: Duration, deadline: Duration) -> Option<Duration> {
    let elapsed = timer.now().saturating_sub(at);
    deadline.checked_sub(elapsed).filter(|left| !left.is_zero())
}

/// The worker: waits under the lock until dropped or a running deadline
/// passes on `timer`'s clock, rechecking both after every wake, spurious
/// ones included. While idle it waits for the wake of the next arm or
/// begin. An expiry one of the owner's checks latched is read ahead of a drop, so the
/// worker contains it even when the drop reached the lock first. A drop seen
/// under the lock with no expiry ends the worker. An expiry is recorded
/// under the lock, then the lock is released and the supervisor runs once.
fn run(shared: &Shared, deadline: Duration, timer: &dyn Timer, supervisor: &dyn Supervisor) {
    let (lock, wake) = &**shared;
    let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if state.expired {
            break;
        }
        if state.done {
            return;
        }
        let timeout = match state.armed {
            // `Condvar::wait_timeout` treats a timeout beyond the clock's range as infinite.
            None => Duration::MAX,
            Some(at) => match remaining(timer, at, deadline) {
                Some(left) => left,
                None => break,
            },
        };
        if !state.standing {
            // The worker has come to its first wait: its thread's start lies behind, and the one who reserved it is told, who takes the lock again only once the wait below has let it go.
            state.standing = true;
            wake.notify_all();
        }
        state = timer.wait(state, wake, timeout);
    }
    state.expired = true;
    drop(state);
    supervisor.contain();
}

impl Drop for Watchdog {
    /// Dropping `Watchdog` ends the deadline under the lock with no clock
    /// reading, wakes the worker and joins it. A worker that decided expiry,
    /// or that finds an expiry one of the owner's checks latched, contains before
    /// it ends, so `contain` has returned or unwound before the drop
    /// returns. The payload of a panic that ended the worker is forgotten and
    /// never dropped: its destructor is the supervisor's own code, which could
    /// panic or block inside this drop.
    fn drop(&mut self) {
        let (lock, wake) = &*self.shared;
        lock.lock().unwrap_or_else(PoisonError::into_inner).done = true;
        wake.notify_all();
        if let Some(thread) = self.thread.take() {
            forget_payload(thread.join());
        }
    }
}

#[cfg(test)]
#[path = "watchdog_hold_tests.rs"]
mod hold_tests;

#[cfg(test)]
#[path = "watchdog_latch_tests.rs"]
mod latch_tests;

#[cfg(test)]
#[path = "watchdog_rearm_tests.rs"]
mod rearm_tests;
