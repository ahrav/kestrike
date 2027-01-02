//! [`Plane`], the seam of the cases: one clock and one part per effect, each part in a file of its
//! own with its own scripted answers, so the answers of one effect never wait on the order of
//! another's. The calls are [`Calls`] and the case starts [`Starts`], which also holds the close of
//! a launch's log with its scripted result and its count, since a launch makes that close for the
//! log it lent its start; the resolutions of the hardware manifest's path are a queue of scripted
//! results, and a resolution with none scripted is `fs::canonicalize`; an effect a later phase
//! adds is a part of its own, one field here and one method of the seam's impl.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kestrike_tools::fis_controller::{Judged, Judgment, Launch, Seam};
use kestrike_tools::host_stop::{Interrupted, Record};
use kestrike_tools::json::Value;

use super::calls::{Calls, Reply};
use super::case::Case;
use super::clock::Clock;
use super::judges::Judges;
use super::starts::{Started, Starts};

#[derive(Default)]
pub(crate) struct Plane {
    pub(crate) clock: Clock,
    pub(crate) calls: Calls,
    pub(crate) starts: Starts,
    pub(crate) judges: Judges,
    /// The results of the next resolutions, in order, and the paths the seam was asked to
    /// resolve.
    pub(crate) resolutions: VecDeque<io::Result<PathBuf>>,
    pub(crate) resolved: Vec<PathBuf>,
}

impl Plane {
    /// A plane on `clock` whose calls take `replies` in order.
    pub(crate) fn new(clock: Clock, replies: Vec<Reply>) -> Self {
        Self {
            clock,
            calls: Calls::new(replies),
            ..Self::default()
        }
    }

    /// Adds a case the next start of `expected` hands out.
    pub(crate) fn hold(&mut self, case: Case, expected: Started) {
        self.starts.hold(&self.clock, case, expected);
    }
}

impl Seam for Plane {
    type Clocks = Clock;
    type Case = Case;

    fn call(
        &mut self,
        record: &mut Record<'_>,
        words: &[OsString],
        limit: Duration,
    ) -> Result<Option<Value>, Interrupted> {
        self.calls.call(&self.clock, record, words, limit)
    }

    fn clocks(&mut self) -> &mut Clock {
        &mut self.clock
    }

    /// The start of [`Starts::start`], which then moves the clock by [`Starts::takes`].
    fn start(&mut self, launch: &Launch<'_>) -> io::Result<Case> {
        let case = self.starts.start(launch)?;
        self.clock.advance(self.starts.takes);
        Ok(case)
    }

    /// The close of [`Starts::close`], which takes no time on the clock.
    fn close_log(&mut self, log: File) -> io::Result<()> {
        self.starts.close(log)
    }

    /// The next scripted resolution, or `fs::canonicalize` of `path` where none is scripted.
    fn resolve(&mut self, path: &Path) -> io::Result<PathBuf> {
        self.resolved.push(path.to_path_buf());
        match self.resolutions.pop_front() {
            Some(scripted) => scripted,
            None => std::fs::canonicalize(path),
        }
    }

    fn judge(
        &mut self,
        record: &mut Record<'_>,
        judgment: &Judgment<'_>,
    ) -> Result<Judged, Interrupted> {
        self.judges.judge(record, judgment)
    }
}
