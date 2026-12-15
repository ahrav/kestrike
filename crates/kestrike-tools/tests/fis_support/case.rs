//! [`Case`], a lane's case whose end the test sets: at once, at a time on the plane's clock, a delay
//! after SIGTERM, or a delay after SIGKILL (zero unless the test sets one). A wait reads the signal
//! record first, then moves the clock to the end where it comes within the bound, else by the whole
//! bound. A signal is sent, and logged, only to a case that runs: SIGTERM ends it where the test set
//! a close after SIGTERM, unless an earlier end stands, and SIGKILL ends it with `-9` after its
//! delay, unless an earlier end stands, which no later end changes. Once SIGKILL is sent, no setter
//! and no SIGTERM changes the case's end. A kill waits for that end with no bound; a wait the record
//! interrupts leaves the end scheduled. A case the test loses at a time, as one the kernel reaped,
//! fails each look from then with `ECHILD` and is sent no signal. A case that runs may write to the log its start was given, as
//! a child writes to its standard output; a case that ended writes nothing.

use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{self, Write};
use std::rc::Rc;
use std::time::Duration;

use kestrike_tools::fis_controller::{self, Failure};
use kestrike_tools::host_stop::Record;

use super::clock::{Clock, nanoseconds};

#[derive(Clone, Copy, PartialEq)]
enum End {
    Open,
    Code(i32),
    Lost,
}

struct State {
    clock: Clock,
    end: Cell<End>,
    ends_at: Cell<Option<(u64, i32)>>,
    closes: Cell<Option<(u64, i32)>>,
    killed_after: Cell<u64>,
    killed: Cell<bool>,
    lost_at: Cell<Option<u64>>,
    waits: RefCell<Vec<Option<Duration>>>,
    failed_looks: RefCell<Vec<u64>>,
    signals: RefCell<Vec<&'static str>>,
    log: RefCell<Option<File>>,
    beside: RefCell<Option<Beside>>,
}

type Beside = Box<dyn FnMut(&Handle, bool) -> Option<u64>>;

impl State {
    fn exited(&self) -> Option<i32> {
        let now = self.clock.now();
        self.ends_at
            .get()
            .filter(|(at, _)| *at <= now)
            .map(|(_, code)| code)
    }

    fn reaped(&self) -> bool {
        self.lost_at.get().is_some_and(|at| at <= self.clock.now())
    }

    /// While `end` is `End::Open`, `look` gives `reaped()` precedence over `exited()`, even if the
    /// exit occurred first.
    fn look(&self) -> End {
        if self.end.get() == End::Open {
            if self.reaped() {
                self.end.set(End::Lost);
            } else if let Some(code) = self.exited() {
                self.end.set(End::Code(code));
            }
        }
        self.end.get()
    }

    fn runs(&self) -> bool {
        self.end.get() == End::Open && self.exited().is_none() && !self.reaped()
    }

    fn open(&self) -> bool {
        self.runs() && !self.killed.get()
    }

    /// Sets the end to `code` at `at` on the clock, unless an earlier end stands.
    fn end_by(&self, at: u64, code: i32) {
        let earlier = self.ends_at.get().filter(|(end, _)| *end <= at);
        self.ends_at.set(Some(earlier.unwrap_or((at, code))));
    }
}

/// The case a plane hands out.
pub(crate) struct Case {
    state: Rc<State>,
}

/// The test's hold on a case: it sets the end, writes the case's output and reads the signals sent.
/// Each setter first settles an end the clock has reached, and leaves a case that ended, or that
/// SIGKILL reached, as it is.
#[derive(Clone)]
pub(crate) struct Handle(Rc<State>);

impl Case {
    pub(crate) fn new(clock: Clock) -> (Self, Handle) {
        let state = Rc::new(State {
            clock,
            end: Cell::new(End::Open),
            ends_at: Cell::new(None),
            closes: Cell::new(None),
            killed_after: Cell::new(0),
            killed: Cell::new(false),
            lost_at: Cell::new(None),
            waits: RefCell::new(Vec::new()),
            failed_looks: RefCell::new(Vec::new()),
            signals: RefCell::new(Vec::new()),
            log: RefCell::new(None),
            beside: RefCell::new(None),
        });
        (
            Self {
                state: Rc::clone(&state),
            },
            Handle(state),
        )
    }

    pub(crate) fn clock(&self) -> &Clock {
        &self.state.clock
    }

    /// Takes the log its start was given.
    pub(crate) fn attach(&self, log: File) {
        *self.state.log.borrow_mut() = Some(log);
    }

    fn beside(&self, waiting: bool, until: Option<u64>) -> Option<u64> {
        if !self.state.open() {
            return None;
        }
        let handle = Handle(Rc::clone(&self.state));
        let mut beside = self.state.beside.borrow_mut();
        let beside = beside.as_mut()?;
        match until {
            Some(until) => self.state.clock.held(until, || beside(&handle, waiting)),
            None => beside(&handle, waiting),
        }
    }

    /// Waits for the case's end within `bound` (none for no bound), the record read first.
    ///
    /// A bounded wait holds the clock at its deadline while the hook runs, so a hook that moves the
    /// clock to the deadline and then ends the case makes the wait return `Ok(Some(code))`.
    fn wait_for(
        &self,
        record: &mut Record<'_>,
        bound: Option<Duration>,
    ) -> Result<Option<i32>, Failure> {
        self.state.waits.borrow_mut().push(bound);
        record.read()?;
        match self.state.look() {
            End::Lost => return Err(echild()),
            End::Code(code) => return Ok(Some(code)),
            End::Open => {}
        }
        let begun = self.state.clock.now();
        let deadline = bound
            .map(|bound| begun.saturating_add(u64::try_from(bound.as_nanos()).unwrap_or(u64::MAX)));
        loop {
            let due = self.beside(true, deadline);
            match self.state.look() {
                End::Lost => return Err(echild()),
                End::Code(code) => return Ok(Some(code)),
                End::Open => {}
            }
            let now = self.state.clock.now();
            let until = |at: u64| Duration::from_nanos(at.saturating_sub(now));
            let left = deadline.map(until);
            let spans = [
                self.state.ends_at.get().map(|(at, _)| at),
                self.state.lost_at.get(),
                due.filter(|due| *due > now),
            ];
            let next = spans.into_iter().flatten().map(until).min();
            let span = match (next, left) {
                (Some(next), Some(left)) => next.min(left),
                (Some(next), None) => next,
                (None, Some(left)) => left,
                (None, None) => panic!("a wait with no bound needs an end the case will reach"),
            };
            self.state.clock.pass(record, span)?;
            let bounded = left.is_some_and(|left| span >= left);
            if bounded && !span.is_zero() {
                self.beside(true, deadline);
            }
            match self.state.look() {
                End::Lost => return Err(echild()),
                End::Code(code) => return Ok(Some(code)),
                End::Open => {}
            }
            if bounded || self.state.beside.borrow().is_none() {
                return Ok(None);
            }
        }
    }
}

/// The error a look at a lost case gives, as a step's failure.
fn echild() -> Failure {
    Failure::System(fis_controller::SystemError::of(
        &io::Error::from_raw_os_error(libc::ECHILD),
        &[],
    ))
}

impl Handle {
    /// Ends the case now with `code`.
    pub(crate) fn end(&self, code: i32) {
        if self.0.open() {
            self.0.ends_at.set(Some((self.0.clock.now(), code)));
        }
    }

    /// Ends the case with `code` once the clock reaches `seconds`.
    pub(crate) fn end_at(&self, seconds: f64, code: i32) {
        if self.0.open() {
            self.0.ends_at.set(Some((nanoseconds(seconds), code)));
        }
    }

    /// Ends the case with `code` `seconds` after a SIGTERM reaches it.
    pub(crate) fn close_on_sigterm(&self, seconds: f64, code: i32) {
        if self.0.open() {
            self.0.closes.set(Some((nanoseconds(seconds), code)));
        }
    }

    /// Each look at or after `seconds` fails with `ECHILD`.
    pub(crate) fn lose_at(&self, seconds: f64) {
        if self.0.open() {
            self.0.lost_at.set(Some(nanoseconds(seconds)));
        }
    }

    /// Ends the case `seconds` after a SIGKILL reaches it.
    pub(crate) fn die_after_sigkill(&self, seconds: f64) {
        if self.0.open() {
            self.0.killed_after.set(nanoseconds(seconds));
        }
    }

    /// Writes `bytes` to the log the case's start was given.
    ///
    /// # Errors
    ///
    /// The write's error, or `EBADF` for a case never started or one that ended.
    pub(crate) fn output(&self, bytes: &[u8]) -> io::Result<()> {
        if !self.0.runs() {
            return Err(io::Error::from_raw_os_error(libc::EBADF));
        }
        match self.0.log.borrow_mut().as_mut() {
            Some(log) => log.write_all(bytes),
            None => Err(io::Error::from_raw_os_error(libc::EBADF)),
        }
    }

    /// `beside` sets the case's hook. The case calls the hook while it is open, with its handle and
    /// `true` from a wait or `false` from a look. The hook may move the clock and set the case's
    /// end. A wait uses the returned time to advance the clock, up to the wait's deadline.
    pub(crate) fn beside(&self, beside: impl FnMut(&Handle, bool) -> Option<u64> + 'static) {
        *self.0.beside.borrow_mut() = Some(Box::new(beside));
    }

    pub(crate) fn owners(&self) -> usize {
        Rc::strong_count(&self.0)
    }

    pub(crate) fn signals(&self) -> Vec<&'static str> {
        self.0.signals.borrow().clone()
    }

    pub(crate) fn waits(&self) -> Vec<Option<Duration>> {
        self.0.waits.borrow().clone()
    }

    pub(crate) fn failed_looks(&self) -> Vec<u64> {
        self.0.failed_looks.borrow().clone()
    }
}

impl fis_controller::Case for Case {
    fn ended(&mut self) -> io::Result<Option<i32>> {
        self.beside(false, None);
        match self.state.look() {
            End::Lost => {
                let now = self.state.clock.now();
                self.state.failed_looks.borrow_mut().push(now);
                Err(io::Error::from_raw_os_error(libc::ECHILD))
            }
            End::Code(code) => Ok(Some(code)),
            End::Open => Ok(None),
        }
    }

    fn wait(&mut self, record: &mut Record<'_>, bound: Duration) -> Result<Option<i32>, Failure> {
        self.wait_for(record, Some(bound))
    }

    /// While `end` is `End::Open`, `terminate` on a reaped case records `End::Lost` and returns
    /// `ESRCH`; once `end` is recorded, `terminate` returns `Ok(())` and leaves `signals` unchanged.
    fn terminate(&mut self) -> io::Result<()> {
        if self.state.end.get() != End::Open {
            return Ok(());
        }
        if self.state.reaped() {
            self.state.end.set(End::Lost);
            return Err(io::Error::from_raw_os_error(libc::ESRCH));
        }
        if self.state.exited().is_none() {
            self.state.signals.borrow_mut().push("SIGTERM");
            if !self.state.killed.get()
                && let Some((delay, code)) = self.state.closes.take()
            {
                let at = self.state.clock.now().saturating_add(delay);
                self.state.end_by(at, code);
            }
        }
        Ok(())
    }

    /// While `end` is `End::Open`, `kill` on a reaped case records `End::Lost` and returns `ESRCH`
    /// before it reads `record`.
    fn kill(&mut self, record: &mut Record<'_>) -> Result<i32, Failure> {
        if self.state.end.get() == End::Open && self.state.reaped() {
            self.state.end.set(End::Lost);
            return Err(Failure::System(fis_controller::SystemError::of(
                &io::Error::from_raw_os_error(libc::ESRCH),
                &[],
            )));
        }
        if self.state.end.get() == End::Open && self.state.exited().is_none() {
            self.state.signals.borrow_mut().push("SIGKILL");
            self.state.killed.set(true);
            let at = self
                .state
                .clock
                .now()
                .saturating_add(self.state.killed_after.get());
            self.state.end_by(at, -9);
        }
        let code = self.wait_for(record, None)?;
        Ok(code.expect("a wait with no bound ends at the case's end"))
    }
}
