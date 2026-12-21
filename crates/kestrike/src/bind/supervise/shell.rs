//! The supervisor's shell: the loop of the parent process that runs the supervisor core of one volume. It
//! gives the core the events it reads, the clock's readings, each child's end and a stop request, and carries
//! out each output the core answers with: it starts the next incarnation as its child, forwards a stop to
//! the running child and exits. It writes the two record files of its state directory as it goes.
//!
//! Invariants owned by this module:
//!
//! - CORE-DECIDES: every start, every backoff and the exit are outputs of `host::supervise::Core`, which this
//!   loop steps and does not change. The shell decides when to read its clock and its child, and nothing of
//!   the policy.
//! - ONE-END-A-START: each start the core asks for is answered with one end, built by the keeper's
//!   constructor in one function (`Shell::end`) with the incarnation that start carried. The end of a child
//!   comes from the wait through that child's own descriptor. A start that made no child is answered at
//!   once, under the label the start carried, so the volume's last exit label stands for the start behind
//!   it.
//! - REAPED-BEFORE-NEXT: a child's end reaches the core only behind the wait that returned its status, which
//!   reaps it. The core starts nothing before that end, so no start of this shell finds an earlier child of
//!   it in the process table.
//! - DESCRIPTOR-ONLY: the shell signals a child through its process descriptor and by no process ID, and the
//!   one signal it sends is `SIGTERM`, for the core's forwarded stop. It sends no `SIGKILL`: a child that
//!   does not end on its stop request is ended by its unit's stop timeout. A forward the kernel refuses,
//!   other than for a child that has already ended, is sent again at each turn of the loop until the wait
//!   reads the child's end. The core is told nothing of a refused forward: it waits for the end that names
//!   the child, which is the one event that moves it.
//! - FAILURE-ENDS-THE-SHELL: a child the shell holds no descriptor of, a refused `poll` and a refused wait
//!   each end the supervision with an error, and the shell signals nothing on that way out. A child that
//!   still stands then takes the signal its launch asked the kernel for at its starter's end, and the unit's
//!   control group ends what remains ahead of the unit's next start.
//! - LAST-END: where the caller's table reads a child's exit code as the volume's last end under this
//!   supervisor, the shell gives the core that end as every other and then asks it to stop, once no
//!   hand-over is pending, so no child starts behind it.
//! - STATUSES-OF-THE-RUNNING-CHILD: a frame of the child's status pipe counts where it reads as a status
//!   (`frames`) that names the incarnation the child was started as. The shell publishes that status to the
//!   volume's cell, writes the record's `status` line for the child's first status and for each change of
//!   its phase, gives the core the status and keeps it as the child's newest. A refused frame and a
//!   frame of another incarnation are dropped with a line on the error stream. A publication the cell
//!   refuses is dropped: the child's next status replaces it.
//! - HAND-OVER-BY-THE-KEEPER: a child that exited leaves its newest status with its end, as the final status
//!   the core's hand-over publishes; a child a signal ended leaves none, so no hand-over opens and the cell
//!   keeps the status it held. For each publish the core asks for, the shell publishes the status the
//!   keeper hands out for that incarnation, unchanged, and answers with what the cell said; it compares no
//!   status with an exit label. So behind an end whose label and whose final status differ, an owner whose
//!   last status says held and whose exit names a fault among them, the cell reads the final status until
//!   the next child's first status replaces it, and that status carries the end's label.

use std::ffi::OsString;
use std::fmt;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::super::descriptor;
use super::super::walk::leader_start_tick;
use super::child::{Child, Launch, launch};
use super::record::{Record, Waited};
use crate::failover::records::VolumeId;
use crate::failover::report::Ended;
use crate::host::agent::RESTART_GRACE_US;
use crate::host::incarnation::OPEN;
use crate::host::link::{Incarnation, Status, StatusCell};
use crate::host::supervise::{
    BACKOFF_CAP_US, BACKOFF_US, Core, Event, Output, PUBLISH_TRIES, Policy, State, Terms,
    Unpublished,
};
use crate::storage::{BootClock, ServingClock};

/// The bound the shell's policy states on the time an incarnation runs behind its last status, 42 s. A
/// working value until a run on hardware records the time.
pub const RUN_BEHIND_US: u64 = 42_000_000;
/// The bound the shell's policy states on a start up to its first status, 10 s. A working value until a run
/// on hardware records the time.
pub const START_US: u64 = 10_000_000;

/// The shell's restart policy: the core's backoff, cap and publish tries with the two bounds above, which
/// sum to the restart grace. The compiler evaluates it, so terms the core refuses fail the build.
pub const POLICY: Policy = {
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: RUN_BEHIND_US,
        start_us: START_US,
        tries: PUBLISH_TRIES,
    };
    assert!(RUN_BEHIND_US + BACKOFF_CAP_US + START_US == RESTART_GRACE_US);
    match Policy::new(terms, None) {
        Ok(policy) => policy,
        Err(_) => panic!("the supervisor's terms are refused"),
    }
};

/// The longest the loop sleeps in one `poll`, so it reads the stop flag at least this often.
const TURN: Duration = Duration::from_millis(50);
/// The pause behind a descriptor that reads ended while the wait reports no exit, as a traced child's does.
const PAUSE: Duration = Duration::from_millis(1);
/// The reads of a child's standard output, and of its status pipe, in one turn of the loop.
const READS: usize = 4;
/// The reads of a child's standard output behind its end, and of its status pipe once its descriptor reads
/// ended, which take what the child left in each pipe.
const DRAIN: usize = 64;
/// The text every line of the shell on its error stream begins with.
const SAID: &str = "kestrike-owner: supervise: ";

/// What the caller's table makes of a child's exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exited {
    /// The exit label the code names, and `None` for a code that names none.
    pub label: Option<Ended>,
    /// Whether the shell starts no child behind this end (LAST-END).
    pub last: bool,
}

/// The child the shell starts for each incarnation.
pub struct Program<'p> {
    pub path: &'p Path,
    /// The words of the command line, behind the program's name, of the child the shell starts as an
    /// incarnation, with the exit label of the volume's last end and the number of the descriptor the child
    /// writes its statuses to.
    pub words: &'p dyn Fn(Incarnation, Option<Ended>, RawFd) -> Vec<OsString>,
    /// What an exit code of a child names, where that child's start carried the given label.
    pub exited: &'p dyn Fn(i32, Option<Ended>) -> Exited,
}

/// What one supervision runs over.
pub struct Supervision<'s> {
    /// The state directory, which holds the two record files.
    pub state: &'s Path,
    /// The volume the directory's owner serves, which every line of the record names.
    pub volume: VolumeId,
    pub program: Program<'s>,
    pub policy: Policy,
    /// The volume's status cell, which takes each status of the running child and each hand-over.
    pub cell: &'s StatusCell,
    /// The stop request, which the loop reads at least once a turn.
    pub stop: &'s AtomicBool,
    /// The stream that takes the shell's own lines. A line it refuses is dropped.
    pub err: &'s mut dyn Write,
}

/// How a supervision ended with every child reaped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// A stop request ended it.
    Requested,
    /// A child's exit with this code, which the caller's table reads as the volume's last end under this
    /// supervisor, ended it (LAST-END).
    Last(i32),
}

/// Why a supervision ended short (FAILURE-ENDS-THE-SHELL).
#[derive(Debug)]
pub enum Failed {
    /// Another process holds the lock of the supervisor's record: a supervisor of the same state directory.
    Supervised,
    /// The supervisor's record did not open.
    Record(io::Error),
    /// A launch made the child `pid` and no descriptor of it, so the shell cannot read its end.
    Partial { pid: u32, error: io::Error },
    /// The loop's `poll` was refused.
    Poll(io::Error),
    /// The wait through a child's descriptor was refused, so the shell cannot read its end.
    Wait(io::Error),
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Supervised => {
                f.write_str("refused: another supervisor holds this state directory's record")
            }
            Self::Record(error) => write!(f, "the supervisor's record: {error}"),
            Self::Partial { pid, error } => write!(
                f,
                "the child {pid} started and its process descriptor did not open, so its end cannot be read: \
                 {error}"
            ),
            Self::Poll(error) => write!(f, "the poll of the child: {error}"),
            Self::Wait(error) => write!(f, "the wait for the child's end: {error}"),
        }
    }
}

impl std::error::Error for Failed {}

/// A defect a control plants in the shell of the calling thread.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Plant {
    /// Gives the core a child's end once its descriptor reads ended, ahead of the wait that reaps it.
    StartsUnreaped,
    /// Exits on the core's forwarded stop, ahead of the child's end.
    ExitsAheadOfTheEnd,
}

#[cfg(test)]
thread_local! {
    pub(super) static PLANT: std::cell::Cell<Option<Plant>> = const { std::cell::Cell::new(None) };
    /// The descriptors of the children a planted shell left unreaped, for its control to reap.
    pub(super) static LEFT: std::cell::RefCell<Vec<std::os::fd::OwnedFd>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Runs the supervision of one volume to its end: a stop request carried out, or the volume's last end
/// under this supervisor, each with every child reaped.
///
/// # Errors
///
/// [`Failed`], with what the shell could not do. A child may stand behind every error but the first two.
pub fn supervise(supervision: Supervision<'_>) -> Result<Stopped, Failed> {
    let Supervision {
        state,
        volume,
        program,
        policy,
        cell,
        stop,
        err,
    } = supervision;
    let record = Record::open(state, volume).map_err(|error| match error.kind() {
        io::ErrorKind::WouldBlock => Failed::Supervised,
        _ => Failed::Record(error),
    })?;
    let shell = Shell {
        core: Core::new(policy, None),
        keeper: Unpublished::new(),
        record,
        program,
        cell,
        err,
        clock: BootClock::default(),
        read_us: 0,
        child: None,
        wake: None,
        forward: false,
        last: None,
    };
    shell.run(stop)
}

struct Shell<'s> {
    core: Core,
    keeper: Unpublished,
    record: Record,
    program: Program<'s>,
    cell: &'s StatusCell,
    err: &'s mut dyn Write,
    clock: BootClock,
    /// The clock's last reading, which a refused read repeats.
    read_us: u64,
    /// The child that runs.
    child: Option<Child>,
    /// The time of the tick the core asked for.
    wake: Option<u64>,
    /// Whether the core's forwarded stop has yet to reach the child.
    forward: bool,
    /// The exit code of the volume's last end under this supervisor, once a child ended with one.
    last: Option<i32>,
}

impl Shell<'_> {
    fn run(mut self, stop: &AtomicBool) -> Result<Stopped, Failed> {
        let mut asked = false;
        let mut output = None;
        loop {
            while let Some(carried) = output.take() {
                output = match carried {
                    Output::Start { incarnation, ended } => self.start(incarnation, ended)?,
                    // HAND-OVER-BY-THE-KEEPER: the keeper says which status the publish carries, and a
                    // publish it names none for is a refused try.
                    Output::Publish { incarnation } => {
                        let kept = self.keeper.status(incarnation);
                        let accepted = kept.is_some_and(|status| self.cell.publish(*status));
                        self.core.step(Event::Published {
                            incarnation,
                            accepted,
                        })
                    }
                    Output::Wake { at_us } => {
                        self.wake = Some(at_us);
                        None
                    }
                    Output::Forward => {
                        self.forward = true;
                        self.forwarded();
                        #[cfg(test)]
                        if PLANT.get() == Some(Plant::ExitsAheadOfTheEnd) {
                            let left = self.child.take().map(|child| child.descriptor);
                            LEFT.with_borrow_mut(|kept| kept.extend(left));
                            return Ok(Stopped::Requested);
                        }
                        None
                    }
                    Output::Exit => {
                        return Ok(self.last.map_or(Stopped::Requested, Stopped::Last));
                    }
                };
            }
            // LAST-END: behind the volume's last end the core gets its stop request once it stands in the
            // backoff, which is behind the close of any hand-over.
            let closing = self.last.is_some() && matches!(self.core.state(), State::Backoff { .. });
            if !asked && (closing || stop.load(Ordering::Acquire)) {
                asked = true;
                output = self.core.step(Event::Stop);
                continue;
            }
            output = match self.child.take() {
                Some(child) => self.attend(child)?,
                None => self.rest()?,
            };
        }
    }

    /// The boot clock's reading in microseconds; a read the clock refuses repeats the last one.
    fn now_us(&mut self) -> u64 {
        self.read_us = self.clock.now_us().unwrap_or(self.read_us);
        self.read_us
    }

    /// Prints `line` on the shell's error stream.
    fn say(&mut self, line: impl fmt::Display) {
        let _ = writeln!(self.err, "{SAID}{line}");
    }

    /// Reports a line of the record that was not written whole.
    fn noted(&mut self, written: io::Result<()>, kind: &str) {
        if let Err(error) = written {
            self.say(format_args!(
                "the record's {kind} line was not written whole: {error}"
            ));
        }
    }

    /// Gives the core the end of the child it started as `incarnation`, read at `now_us` under `label`, with
    /// the final status `unpublished` that child left (ONE-END-A-START, HAND-OVER-BY-THE-KEEPER).
    fn end(
        &mut self,
        incarnation: Incarnation,
        now_us: u64,
        label: Option<Ended>,
        unpublished: Option<Box<Status>>,
    ) -> Option<Output> {
        self.keeper
            .end(&mut self.core, incarnation, now_us, label, unpublished)
    }

    /// Carries out the core's start of `incarnation` behind the label `ended`: launches the child and writes
    /// the record's `start` line, or answers a launch that made no child with that start's end
    /// (ONE-END-A-START).
    ///
    /// # Errors
    ///
    /// [`Failed::Partial`] for a launch that made a child and no descriptor of it.
    fn start(
        &mut self,
        incarnation: Incarnation,
        ended: Option<Ended>,
    ) -> Result<Option<Output>, Failed> {
        let words = |status: RawFd| (self.program.words)(incarnation, ended, status);
        match launch(self.program.path, &words, incarnation, ended) {
            Launch::Started(child) => {
                let at_us = self.now_us();
                let started = leader_start_tick(Path::new("/proc"), child.pid);
                let mut command = vec![self.program.path.as_os_str().to_owned()];
                command.extend(child.words.iter().cloned());
                let written =
                    (self.record).started(incarnation, at_us, (child.pid, started), &command);
                self.noted(written, "start");
                self.child = Some(child);
                Ok(None)
            }
            Launch::None(error) => {
                self.say(format_args!(
                    "incarnation {} did not start, and no child stands: {error}",
                    incarnation.get()
                ));
                let now_us = self.now_us();
                Ok(self.end(incarnation, now_us, ended, None))
            }
            Launch::Partial { pid, error } => Err(Failed::Partial { pid, error }),
        }
    }

    /// Sends the running child the core's forwarded stop through its descriptor (DESCRIPTOR-ONLY). A child
    /// that has already ended needs none; any other refusal leaves the forward owed.
    fn forwarded(&mut self) {
        let Some(child) = &self.child else {
            return;
        };
        match descriptor::signal(&child.descriptor, libc::SIGTERM) {
            Ok(()) => self.forward = false,
            Err(ended) if ended.raw_os_error() == Some(libc::ESRCH) => self.forward = false,
            Err(error) => self.say(format_args!(
                "the stop request did not reach the child and is sent again: {error}"
            )),
        }
    }

    /// One turn with no child: the tick the core asked for once its time has come, or the first tick of an
    /// idle core, and otherwise a sleep to that time, a turn at most.
    fn rest(&mut self) -> Result<Option<Output>, Failed> {
        let now_us = self.now_us();
        let due = match self.wake {
            Some(at_us) => now_us >= at_us,
            None => matches!(self.core.state(), State::Idle),
        };
        if due {
            self.wake = None;
            if let Some(output) = self.core.step(Event::Tick { now_us }) {
                return Ok(Some(output));
            }
        }
        let left = self.wake.map_or(TURN, |at_us| {
            Duration::from_micros(at_us.saturating_sub(now_us)).min(TURN)
        });
        descriptor::poll::<0>([], left).map_err(Failed::Poll)?;
        Ok(None)
    }

    /// One turn with `child` running: a forward that is still owed, a `poll` of its descriptor, its standard
    /// output and its status pipe for a turn at most, its lines and its frames, and its end once the wait
    /// through its descriptor returns its status (REAPED-BEFORE-NEXT). A child whose descriptor reads ended
    /// writes no further frame, so every frame it left is taken ahead of the wait.
    fn attend(&mut self, mut child: Child) -> Result<Option<Output>, Failed> {
        let polled = descriptor::poll(
            [
                (Some(child.descriptor.as_raw_fd()), libc::POLLIN),
                (child.out.as_ref().map(AsRawFd::as_raw_fd), libc::POLLIN),
                (child.statuses(), libc::POLLIN),
            ],
            TURN,
        );
        let [ended, _, _] = polled.map_err(Failed::Poll)?;
        self.heard(&mut child, READS);
        let frames = if ended { DRAIN } else { READS };
        if let Some(output) = self.framed(&mut child, frames) {
            self.child = Some(child);
            return Ok(Some(output));
        }
        #[cfg(test)]
        if ended && PLANT.get() == Some(Plant::StartsUnreaped) {
            let now_us = self.now_us();
            LEFT.with_borrow_mut(|kept| kept.push(child.descriptor));
            return Ok(self.end(child.incarnation, now_us, None, None));
        }
        let status = match ended {
            true => descriptor::wait(&child.descriptor, false).map_err(Failed::Wait)?,
            false => None,
        };
        let Some(status) = status else {
            if ended {
                descriptor::poll::<0>([], PAUSE).map_err(Failed::Poll)?;
            }
            self.child = Some(child);
            if self.forward {
                self.forwarded();
            }
            return Ok(None);
        };
        self.heard(&mut child, DRAIN);
        Ok(self.ended(child, status))
    }

    /// Takes up to `reads` frames of `child`'s status pipe (STATUSES-OF-THE-RUNNING-CHILD), and returns the
    /// first output the core answers a status with, ahead of the frames behind it.
    fn framed(&mut self, child: &mut Child, reads: usize) -> Option<Output> {
        let running = child.incarnation;
        for _ in 0..reads {
            let status = match child.frame()? {
                Ok(status) if status.incarnation == running => status,
                Ok(other) => {
                    self.say(format_args!(
                        "a status of incarnation {} is dropped: the child runs as incarnation {}",
                        other.incarnation.get(),
                        running.get()
                    ));
                    continue;
                }
                Err(refused) => {
                    self.say(format_args!(
                        "a frame of incarnation {}'s status pipe is refused and dropped: {refused:?}",
                        running.get()
                    ));
                    continue;
                }
            };
            // The cell takes the status ahead of the record's line, so a reader that finds the line knows the
            // publication was tried.
            let _ = self.cell.publish(*status);
            if child.newest.as_ref().map(|newest| newest.phase) != Some(status.phase) {
                let at_us = self.now_us();
                let withdrawal = status.entry.as_ref().and_then(|entry| entry.withdrawal);
                let written = (self.record).status(running, at_us, status.phase, withdrawal);
                self.noted(written, "status");
            }
            let output = self.core.step(Event::status(&status));
            child.newest = Some(status);
            if output.is_some() {
                return output;
            }
        }
        None
    }

    /// Takes the lines `child` has written to its standard output: an open line replaces the open file, and
    /// any other line goes into the record as it stands.
    fn heard(&mut self, child: &mut Child, reads: usize) {
        let incarnation = child.incarnation;
        child.lines(reads, |line| {
            if line.starts_with(OPEN.as_bytes()) {
                let written = self.record.opened(line);
                self.noted(written, "open");
            } else {
                let at_us = self.now_us();
                let written = self.record.line(incarnation, at_us, line);
                self.noted(written, "line");
            }
        });
    }

    /// Reads the end `status` of `child`, which the wait through its descriptor returned, writes the
    /// record's `end` line and gives the core the end. An exit code names the label the caller's table
    /// gives it and leaves the child's newest status as its final one; a death by signal names no label and
    /// leaves no status (HAND-OVER-BY-THE-KEEPER).
    fn ended(&mut self, mut child: Child, status: ExitStatus) -> Option<Output> {
        let now_us = self.now_us();
        let (waited, label, unpublished) = match status.code() {
            Some(code) => {
                let exited = (self.program.exited)(code, child.carried);
                if exited.last {
                    self.last = Some(code);
                }
                (Waited::Exit(code), exited.label, child.newest.take())
            }
            None => {
                let signal = status.signal().unwrap_or_default();
                (Waited::Signal(signal), None, None)
            }
        };
        let written = self.record.ended(child.incarnation, now_us, waited, label);
        self.noted(written, "end");
        self.forward = false;
        self.end(child.incarnation, now_us, label, unpublished)
    }
}
