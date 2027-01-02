//! The seam a phase takes: the call, the clocks with their sleep, the lane's case, the close of
//! the handle the run opened on that case's log and the resolution of the hardware manifest's
//! path. A phase reaches the system through one [`Seam`] value and its [`Case`], so a test passes
//! its own plane, clock and case. Each effect is one method of [`Seam`] with its own types, so an
//! effect is added as a method beside the others.

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::failure::Failure;
use super::judge::{Judged, Judgment};
use crate::fixtures::close;
use crate::hardware_host::{Clocks, Reservation};
use crate::host_stop::{Interrupted, Record};
use crate::json::Value;

/// The call, the clocks, the case's start, the close of the run's handle on the case's log and the
/// resolution of the hardware manifest's path.
pub trait Seam {
    type Clocks: Clocks;
    type Case: Case;

    /// Makes one AWS call within `limit` and returns its decoded reply, or none for a call that ended
    /// without one: a failed start, a nonzero exit, an output that is no JSON value, or the limit
    /// reached. `words` are every argument after the command, the service and the operation first
    /// and `--region <region> --output json` last, as the phase composes them; the seam holds the
    /// command and sets `AWS_MAX_ATTEMPTS=1` in the environment of a call whose words begin
    /// `fis start-experiment`. A reply of JSON `null` is no reply: a seam may return it, and
    /// [`call`](super::call) reads it as none; that function also reads the record before the seam
    /// is asked, so a stored signal starts no child. `limit` is the reply's timeout on the monotonic
    /// clock, at most 2,147,483,647 ms; the seam returns once a child it cut at the limit has been
    /// stopped and reaped.
    ///
    /// # Errors
    ///
    /// The signal an armed record raised during the call.
    fn call(
        &mut self,
        record: &mut Record<'_>,
        words: &[OsString],
        limit: Duration,
    ) -> Result<Option<Value>, Interrupted>;

    /// Returns `Ok(())` when the seam's AWS command splits into words. The default implementation
    /// always returns `Ok(())`.
    ///
    /// # Errors
    ///
    /// Returns the `Failure` from splitting the seam's AWS command into words.
    fn command(&self) -> Result<(), Failure> {
        Ok(())
    }

    /// `starts` decides what [`call`](super::call) returns when the call's limit exceeds
    /// 2,147,483,647 ms: `true` returns the limit's overflow, and `false` reads as no reply.
    /// [`Real`](super::Real) answers through [`Aws::starts`](super::Aws::starts), which starts the
    /// command with `words` and stops that child; its `false` also covers a child that started
    /// and that the seam could not stop, so `false` leaves open whether the command ran. The
    /// preconditions of [`Aws::starts`](super::Aws::starts) hold for a caller of [`Real`](super::Real).
    ///
    /// When the first status check in [`Aws::starts`](super::Aws::starts) reports a child status,
    /// including a traced stop, `Aws::starts` skips its kill and returns `true` if its wait
    /// succeeds or reports `ECHILD`; after a traced stop, the child remains unreaped.
    ///
    /// # Errors
    ///
    /// The host implementation returns `Err` if an armed record raises a signal.
    fn starts(
        &mut self,
        _record: &mut Record<'_>,
        _words: &[OsString],
    ) -> Result<bool, Interrupted> {
        Ok(true)
    }

    /// The clocks and the sleep.
    fn clocks(&mut self) -> &mut Self::Clocks;

    /// Starts the lane's case as `launch` describes it. A phase starts it through
    /// [`start`](super::start), which reads the signal record first, so a stored signal under an armed
    /// record starts no case.
    ///
    /// # Errors
    ///
    /// The error of the start.
    fn start(&mut self, launch: &Launch<'_>) -> io::Result<Self::Case>;

    /// Closes `log`, the handle the run opened on the case's log for writing, and returns what the
    /// close reports. The run calls `close_log` once for each log it opened, after its start of the
    /// case has returned, whatever that start gave: a case, an error, or the interruption of a
    /// stored signal that kept [`Seam::start`] from being called. A [`Launch`] lent the start this
    /// handle; the copies a started case holds and the handle a later phase opens to read the log
    /// are closed elsewhere.
    ///
    /// The seam takes the file by value and releases its descriptor once, on an error too. The
    /// default implementation calls `close(2)` on the descriptor once and returns that call's
    /// error. A seam that wraps another seam forwards `close_log` to it; a wrapper that keeps the
    /// default closes the file itself and never asks the seam it wraps.
    ///
    /// # Errors
    ///
    /// The error of the close.
    fn close_log(&mut self, log: File) -> io::Result<()> {
        close(log)
    }

    /// Resolves `path`, the hardware manifest's path in its pure spelling, to a path with its
    /// links, `.` and `..` resolved. The close-out asks once for each credited receipt, behind
    /// its own lookup of `path` and ahead of its look at the resolved path, which it holds to
    /// the entry that lookup found. The default implementation is `fs::canonicalize`. A seam
    /// that wraps another seam forwards `resolve` to it.
    ///
    /// # Errors
    ///
    /// The error of the resolution.
    fn resolve(&mut self, path: &Path) -> io::Result<PathBuf> {
        fs::canonicalize(path)
    }

    fn judge(
        &mut self,
        record: &mut Record<'_>,
        judgment: &Judgment<'_>,
    ) -> Result<Judged, Interrupted>;
}

/// What the case's start takes: its words, the variables added to the environment, the open log
/// that takes its standard output and standard error, and the host reservation it inherits, where
/// the controller holds one.
#[derive(Clone, Copy)]
pub struct Launch<'a> {
    pub words: &'a [OsString],
    /// The case's initial environment, which `environment` adds to.
    pub base: &'a [(OsString, OsString)],
    pub environment: &'a [(OsString, OsString)],
    pub log: &'a File,
    pub reservation: Option<&'a Reservation>,
}

/// `Launch` debug output represents `base` and `environment` by their lengths because environment
/// values can contain credentials.
impl fmt::Debug for Launch<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Launch")
            .field("words", &self.words)
            .field("base_variables", &self.base.len())
            .field("variables", &self.environment.len())
            .field("log", &self.log)
            .field("reservation", &self.reservation)
            .finish()
    }
}

/// The lane's started case. An exit code is Python's: the status a case exited with, or the negated
/// number of the signal that ended it.
///
/// The caller must keep the implementing value as the case's sole waiter for the case's lifetime,
/// and must keep `SIGCHLD` set to `SIG_DFL` or a signal handler, with `SA_NOCLDWAIT` cleared in
/// either case.
pub trait Case {
    /// The exit code of a case that ended, or none while it runs; the call does not block.
    ///
    /// # Errors
    ///
    /// The error of the check.
    fn ended(&mut self) -> io::Result<Option<i32>>;

    /// Reads the record, then waits up to `bound` for the case's end and returns its exit code, or
    /// none when the bound passed first; a case that ended returns its code at once after the read.
    ///
    /// # Errors
    ///
    /// The wait's system error, and the signal an armed record raised during it.
    fn wait(&mut self, record: &mut Record<'_>, bound: Duration) -> Result<Option<i32>, Failure>;

    /// Sends SIGTERM to a case that has not been reaped.
    ///
    /// # Errors
    ///
    /// The error of the signal.
    fn terminate(&mut self) -> io::Result<()>;

    /// Sends SIGKILL to a case that has not been reaped, then, the record read first, waits for its
    /// end with no bound and returns its exit code. A wait the record interrupts leaves SIGKILL sent,
    /// where the case ran, and the case unreaped: it may still run, and a later check or wait reads
    /// its end once it comes.
    ///
    /// # Errors
    ///
    /// The kill's or the wait's system error, and the signal an armed record raised during the wait.
    fn kill(&mut self, record: &mut Record<'_>) -> Result<i32, Failure>;
}
