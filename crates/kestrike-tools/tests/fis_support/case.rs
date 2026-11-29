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

struct State {
    clock: Clock,
    code: Cell<Option<i32>>,
    ends_at: Cell<Option<(u64, i32)>>,
    closes: Cell<Option<(u64, i32)>>,
    killed_after: Cell<u64>,
    killed: Cell<bool>,
    lost_at: Cell<Option<u64>>,
    gone: Cell<bool>,
    waits: RefCell<Vec<Option<Duration>>>,
    failed_looks: RefCell<Vec<u64>>,
    signals: RefCell<Vec<&'static str>>,
    log: RefCell<Option<File>>,
    beside: RefCell<Option<Beside>>,
}

type Beside = Box<dyn FnMut(&Handle, bool) -> Option<u64>>;

impl State {
    /// The case's code, once it ended; an end set for a time the clock reached takes effect here.
    fn settled(&self) -> Option<i32> {
        if self.gone.get() {
            return None;
        }
        let now = self.clock.now();
        let lost = self.lost_at.get().filter(|at| *at <= now);
        if self.code.get().is_none()
            && let Some((_, code)) = self
                .ends_at
                .get()
                .filter(|(at, _)| *at <= now && lost.is_none_or(|lost| *at <= lost))
        {
            self.code.set(Some(code));
        }
        if self.code.get().is_none() && lost.is_some() {
            self.gone.set(true);
        }
        self.code.get()
    }

    /// Whether the case is lost: it had not ended when the clock reached the time the test set for
    /// its loss.
    fn lost(&self) -> bool {
        self.settled();
        self.gone.get()
    }

    /// Whether a setter may change the case's end: it has not ended and SIGKILL has not reached it.
    fn open(&self) -> bool {
        self.settled().is_none() && !self.gone.get() && !self.killed.get()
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
            code: Cell::new(None),
            ends_at: Cell::new(None),
            closes: Cell::new(None),
            killed_after: Cell::new(0),
            killed: Cell::new(false),
            lost_at: Cell::new(None),
            gone: Cell::new(false),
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

    fn beside(&self, waiting: bool) -> Option<u64> {
        if !self.state.open() {
            return None;
        }
        let handle = Handle(Rc::clone(&self.state));
        let mut beside = self.state.beside.borrow_mut();
        beside.as_mut().and_then(|beside| beside(&handle, waiting))
    }

    /// Waits for the case's end within `bound` (none for no bound), the record read first.
    fn wait_for(
        &self,
        record: &mut Record<'_>,
        bound: Option<Duration>,
    ) -> Result<Option<i32>, Failure> {
        self.state.waits.borrow_mut().push(bound);
        record.read()?;
        if self.state.lost() {
            return Err(echild());
        }
        let begun = self.state.clock.now();
        loop {
            let due = self.beside(true);
            if self.state.lost() {
                return Err(echild());
            }
            if let Some(code) = self.state.settled() {
                return Ok(Some(code));
            }
            let now = self.state.clock.now();
            let left = bound.map(|bound| bound.saturating_sub(Duration::from_nanos(now - begun)));
            let spans = [
                self.state.ends_at.get().map(|(at, _)| at),
                self.state.lost_at.get().filter(|at| *at > now),
                due.filter(|due| *due > now),
            ];
            let next = spans
                .into_iter()
                .flatten()
                .map(|at| Duration::from_nanos(at.saturating_sub(now)))
                .min();
            let span = match (next, left) {
                (Some(next), Some(left)) => next.min(left),
                (Some(next), None) => next,
                (None, Some(left)) => left,
                (None, None) => panic!("a wait with no bound needs an end the case will reach"),
            };
            self.state.clock.pass(record, span)?;
            if self.state.lost() {
                return Err(echild());
            }
            let bounded = left.is_some_and(|left| span >= left);
            if bounded && !span.is_zero() {
                self.state.clock.still(|| self.beside(true));
            }
            if self.state.lost() {
                return Err(echild());
            }
            if bounded || self.state.beside.borrow().is_none() {
                return Ok(self.state.settled());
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
            self.0.code.set(Some(code));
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

    /// Loses the case once the clock reaches `seconds`, as one the kernel reaped: each later look
    /// fails with `ECHILD`, a wait and a kill return that error behind the record's read, and no
    /// signal is sent.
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
        if self.0.settled().is_some() || self.0.gone.get() {
            return Err(io::Error::from_raw_os_error(libc::EBADF));
        }
        match self.0.log.borrow_mut().as_mut() {
            Some(log) => log.write_all(bytes),
            None => Err(io::Error::from_raw_os_error(libc::EBADF)),
        }
    }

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
        if !self.state.lost() {
            self.beside(false);
        }
        if self.state.lost() {
            let now = self.state.clock.now();
            self.state.failed_looks.borrow_mut().push(now);
            return Err(io::Error::from_raw_os_error(libc::ECHILD));
        }
        Ok(self.state.settled())
    }

    fn wait(&mut self, record: &mut Record<'_>, bound: Duration) -> Result<Option<i32>, Failure> {
        self.wait_for(record, Some(bound))
    }

    fn terminate(&mut self) -> io::Result<()> {
        if self.state.settled().is_none() && !self.state.lost() {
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

    fn kill(&mut self, record: &mut Record<'_>) -> Result<i32, Failure> {
        if self.state.settled().is_none() && !self.state.lost() {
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
