//! A tool [`SysfsKernel`](super::host::SysfsKernel) started, and the
//! envelope its run stays inside on Linux.
//!
//! [`Running::feed`] gives the tool its input: it writes what the tool's
//! input pipe takes at once, and closes the pipe when that is all of it,
//! so the tool acts on its input from then on. [`Running::run`] writes the
//! rest of the input while it drains the tool's standard output and error,
//! all on one thread through `poll(2)` over nonblocking pipes, so the run
//! returns within its bounds even when the tool leaves its input unread or
//! fills either pipe. A tool that fills an output pipe between its feed and
//! its run waits there until the run drains it. Each captured stream holds
//! at most its byte bound, and the run reaches its total deadline 30
//! seconds after spawn. A run that prints several listings in one process
//! may be given a standard-output bound of its own in the place of the
//! envelope's ([`Running::within`]), and a run that repeats a listing run
//! the first run's deadline in the place of its own
//! ([`Running::ending_by`]). A read of standard output that fails
//! with an error no retry clears ends the run with that error, since the
//! bytes read ahead of it are no complete output: the run first sends the
//! tool its kill, where a signal reaches it, and awaits its reap for up to
//! the cleanup bound. A failed read of standard
//! error closes that stream and the run goes on. A run that ends with
//! status 0 succeeds whatever its standard error holds, unless it is a
//! listing run ([`Running::listing`]), which standard error judges as
//! well: a listing run that ends with status 0 fails where the read of its
//! standard error failed, and where it captured any byte there. `ip`
//! prints on its standard error, ahead of an exit with status 0, that the
//! kernel flagged a listing as interrupted, that a dump ended early and
//! that a reply reached it cut short, and a listing beside any text there
//! may lack an entry. The kernel flags no listing of routes, of rules or
//! of proxy neighbor entries, so a read of one is a settled listing run
//! ([`Kernel::start_settled_listing`](super::host::Kernel::start_settled_listing)),
//! which runs the program again until two runs that count, with no run
//! that counts between them, agree and hold
//! each line or element of the runs before them; every run counts but one
//! that a census of its caller's moved across. A tool past either bound is killed, then awaited for
//! its reap for up to the cleanup bound, so a refused run returns within
//! the deadline plus that bound and the time of what the runner does
//! behind either in calls that do not block: behind the deadline, the
//! capture's last pass over the tool's output pipes, which takes each
//! stream's byte bound at the most, and, where that pass left every pipe
//! closed, two waits for the exit at the most, the first of the run's wait
//! for the exit and the one behind that wait's reading of the clock;
//! behind the cleanup bound, one more wait. The refusal is a [`Stopped`] that records
//! the tool's PID, the bound it passed and whether the reap completed.
//!
//! The runner treats the PID file descriptor it opened for the tool's PID
//! as confirmed once a wait by PID after the open finds a running child at
//! that PID. A wait finds a running child at a PID where `waitid` for that
//! PID returns without an exit report. A stopped child gives that result,
//! an exited child whose tracer still holds its status gives it, and the
//! kernel counts a process that the runner's process traces as its child
//! for the wait. If the tool held its PID from the spawn to that wait, the
//! descriptor names the tool.
//! The runner owns the value `pidfd_open` returns only once `/proc` shows
//! it as a process descriptor of that PID's process; 0 and a value that
//! fails that check read as a refused open and stay as they are. A seccomp
//! filter's error answer can return 0 for `pidfd_open`, and a runner that
//! owned it would poll, signal through and close the process's standard
//! input. The check reads the value's `fdinfo` beneath `/proc` through
//! `openat2`, which sets the module's kernel floor at Linux 5.6; on an
//! earlier kernel, and where `/proc` numbers another PID namespace than
//! the runner's, every open reads as refused. A
//! wait that returns the tool's status settles the tool as reaped. A wait
//! that fails with `ECHILD`, or an open or a signal by PID that fails with
//! `ESRCH`, settles it as released, as the kernel releases every exited
//! child of a process that ignores `SIGCHLD`. The runner's signals and
//! waits for a tool end once it is settled. The runner sends an unsettled
//! tool `SIGKILL` through the confirmed descriptor. Where the open of the
//! descriptor or the signal through it fails with an error other than
//! `ESRCH`, the runner signals by PID only where the wait immediately
//! before that signal returns without an exit report. The runner repeats
//! the open at each point that needs the descriptor, and signals by PID
//! where the open fails again with such an error and the wait by PID after
//! that open finds a running child at the tool's PID. Where the signal
//! through the descriptor fails with such an error, the runner waits once
//! through that descriptor, and signals by PID where that wait finds the
//! descriptor's process running.
//!
//! The capture of a tool's output ends for the deadline only behind one
//! last pass over the two output pipes, made behind a reading of the clock
//! that found the deadline reached: the runner's thread can be held
//! between a turn's drains and that reading until the deadline has passed,
//! and a tool whose last bytes and whose streams' ends stand unread in the
//! pipes can have ended inside its bound. The pass makes no `poll`, whose
//! timeout is a millisecond at the least, and writes no input, so no tool
//! is given the end of its input just ahead of its kill. It reads both
//! open output pipes in turns until a turn takes no byte from either, or
//! to a stream's byte bound, and what it finds is honored as at every other
//! turn: a failed read of standard output ends the run with its error, a
//! failed read of standard error closes that stream, and a stream past its
//! byte bound stops the run for that bound. Where every pipe is then
//! closed, the run goes on to its wait for the exit; where one is open,
//! the input's among them, the tool is stopped for the deadline.
//!
//! The run's wait for a tool's exit and the stop's wait for its reap each
//! sleep in `poll(2)` on the confirmed descriptor, which the kernel reports
//! readable once the tool has exited, so each ends at the exit or at its
//! bound, or with the error of a `poll` that fails: of the `poll` on the
//! descriptor, and of the pause between two waits for a tool whose
//! descriptor reads as exited while a wait still finds it, as a traced
//! tool's does while its tracer holds its status. Each of the runner's
//! waits for an exit that ends at a bound, in `poll` and without it, gives
//! the tool up only where one more wait, which does not block and stands
//! behind a reading of the clock that found the bound reached, found the
//! tool still running: the runner's thread can be held between a wait and
//! that reading until the bound has passed, and a tool that ended in the
//! hold can have ended inside its bound. Each wait for a tool with a confirmed descriptor goes through it
//! (`waitid` with `P_PIDFD`, which needs Linux 5.4), and only an exit or a
//! death report settles the tool. The drop's
//! reap of a killed tool blocks in `waitid` until the exit, for a caller
//! that drops a runner it did not run: a run that returns, with whatever
//! answer, has reaped its tool or given it up inside its bounds, and
//! leaves no tool to that drop. The drop of a listing run awaits the reap
//! of the tool it killed for up to the cleanup bound in the place of that
//! wait, as a run that fails does, and then leaves the tool unreaped: a
//! listing run writes nothing on the host, and its caller may hold a lock
//! that others wait for. The capture of an ENI's
//! network state finishes each program it has fed and leaves no fed
//! program to that drop but one, the first run of its IPv6 program where
//! the route census's reading at that run's feed failed: the finish
//! returns the reading's error and drops the fed run. A capture that refuses ahead of its feed leaves
//! each of its listing runs to theirs. Behind a failed
//! read of standard output, a failed `poll` or `fcntl` of the capture and
//! an error of the wait for the exit, the run awaits the tool it killed in `poll` on
//! the confirmed descriptor, as a stop does. Where that wait cannot be
//! made, the run and the stop wait on without blocking, a millisecond apart, until the
//! tool's exit or the cleanup bound: through the confirmed descriptor
//! where `poll` on it fails, with no wait by PID while that descriptor
//! stands, and by PID where the kill went by PID and the open of the
//! descriptor stays refused. The pause between two of those waits is a
//! `poll` with no descriptor, of a millisecond at most. A pause whose
//! `poll` fails ends with no panic, and still gives the processor up: it
//! sleeps that millisecond in `nanosleep(2)`, called directly, and yields
//! the processor once where that call fails as well, so a call that sleeps
//! or yields stands between each two of those waits, but for the one wait
//! behind a reading of the clock that found the bound reached, which
//! follows the wait ahead of it at once and is the last.
//! A timer slack
//! the caller inherited can lengthen each pause. That run answers the
//! error it met first, which records no tool left unreaped.
//! After a wait
//! error other than `ECHILD`, the runner stops signaling and waiting for
//! the tool. Subsequent wait calls return that error.
//!
//! A wait by PID finds the tool itself only if the tool held its PID from
//! the spawn to that wait. The kernel releases the tool earlier at an exit
//! while the `SIGCHLD` disposition was `SIG_IGN` or had `SA_NOCLDWAIT`
//! set, or when another waiter of the process reaps it. If the process
//! then has another child with the reused PID, the wait finds that
//! child, even with a waitable disposition at the wait, and the
//! descriptor opened for the PID names that child. A wait that fails with
//! `ECHILD` ends the path by PID. The runner checks neither condition
//! beyond its one read of the disposition: it rests on being its process's
//! only waiter for a tool, from the tool's spawn through the runner's last
//! wait for it, under a disposition that keeps exited children waitable.
//!
//! Before a signal by PID, after the kernel refuses to open the
//! descriptor or deliver a signal through it, the runner reads the
//! `SIGCHLD` disposition once, after the wait that precedes that signal.
//! Where that read finds the disposition `SIG_IGN` or with
//! `SA_NOCLDWAIT` set, the kernel releases an exited tool at once and its
//! PID can name another process, so the runner sends nothing and makes no
//! further wait: a stop returns an error reporting the refusal to signal
//! by PID, and a drop ends silently. The read shows the disposition at
//! that instant alone. Given a wait that found the tool itself, the PID
//! still names the tool at the signal if the tool stays running or
//! waitable from that wait through the signal, which holds while the
//! disposition keeps exited children waitable and only the runner's waits
//! reap the tool. Where another thread ignores `SIGCHLD` or sets it with
//! `SA_NOCLDWAIT` in that span, before or after the read, the kernel
//! releases a tool that exits under that disposition. If another thread
//! restores a disposition that keeps exited children waitable before the
//! read, the check permits signaling even if the kernel has already
//! released the tool. Another waiter in the same process can also reap
//! the tool in that span. The PID can then name another process at the
//! signal.
//!
//! A stopped tool may already have changed host state. The refusal leaves
//! that state as the tool left it, and the caller reconciles it under the
//! binder's safety procedure.

use std::fmt;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::process::{Child, ChildStdin, ExitStatus};
use std::time::{Duration, Instant};

use super::descriptor;

/// The envelope one tool run stays inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    /// The most standard-output bytes a run captures.
    pub(crate) stdout: usize,
    /// The most standard-error bytes a run captures.
    pub(crate) stderr: usize,
    /// The run's time from spawn to its exit.
    pub(crate) total: Duration,
    /// How long a stopped tool's reap is awaited after its kill.
    pub(crate) cleanup: Duration,
}

/// The production envelope: 1 MiB of each stream, 30 seconds from spawn
/// and 5 seconds of reaping after a kill.
pub(crate) const LIMITS: Limits = Limits {
    stdout: 1 << 20,
    stderr: 1 << 20,
    total: Duration::from_secs(30),
    cleanup: Duration::from_secs(5),
};

/// The most bytes of a listing run's standard error its refusal shows.
const SHOWN: usize = 240;

/// The bound a stopped tool passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bound {
    /// The run reached its total deadline while one of the tool's pipes was
    /// still open or its exit was still pending.
    Deadline,
    /// The tool wrote more standard output than the run captures.
    Stdout,
    /// The tool wrote more standard error than the run captures.
    Stderr,
}

/// A tool killed for passing `bound`: its PID, and whether its reap
/// completed, by a wait no later than the one behind a reading of the
/// clock that found the cleanup bound reached. Its effect on the host is
/// unknown.
/// A tool the kernel released before the stop's signal reached it also
/// reads as killed with its reap incomplete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stopped {
    pub(crate) pid: u32,
    pub(crate) bound: Bound,
    pub(crate) reaped: bool,
}

impl fmt::Display for Bound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Bound::Deadline => "passed its deadline",
            Bound::Stdout => "passed its standard-output bound",
            Bound::Stderr => "passed its standard-error bound",
        })
    }
}

impl fmt::Display for Stopped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bound = self.bound;
        let reap = if self.reaped {
            "killed and reaped"
        } else {
            "killed, its reap incomplete"
        };
        write!(
            f,
            "tool {} {bound}: {reap}; its host effect is unknown",
            self.pid
        )
    }
}

impl std::error::Error for Stopped {}

impl Stopped {
    /// The refusal that carries this record: `TimedOut` for the deadline,
    /// `FileTooLarge` for an output bound.
    fn error(self) -> io::Error {
        let kind = match self.bound {
            Bound::Deadline => io::ErrorKind::TimedOut,
            Bound::Stdout | Bound::Stderr => io::ErrorKind::FileTooLarge,
        };
        io::Error::new(kind, self)
    }
}

/// A started tool, its run's deadline and the input it was fed; a refused run
/// stays inside [`LIMITS`], or inside the standard-output bound
/// [`within`](Self::within) gave it, the earlier deadline
/// [`ending_by`](Self::ending_by) gave it and the rest of [`LIMITS`]. Dropping
/// it before
/// [`finish`](super::host::Fed::finish) completes kills and reaps an
/// unsettled tool its signal reaches and leaves every other tool as it
/// stands. The reap of a [listing](Self::listing) run's tool is awaited
/// for up to the cleanup bound of [`LIMITS`], behind which the
/// tool is left unreaped, and that of every other run until the tool's
/// exit.
pub(crate) struct Running {
    tool: Option<Tool>,
    /// When the run reaches its total deadline: [`LIMITS`]' total behind
    /// the spawn, or the earlier instant [`ending_by`](Self::ending_by)
    /// gave.
    deadline: Instant,
    input: Input,
    /// The most standard-output bytes the run captures.
    stdout: usize,
    /// Whether the run is a listing run, which its standard error judges
    /// beside its exit, and whose drop awaits the tool it killed for up to
    /// the cleanup bound ([`listing`](Self::listing)).
    listing: bool,
}

/// A started tool and what the runner knows of its process.
struct Tool {
    child: Child,
    process: Process,
}

/// The state of a tool's process, as the runner's last open and wait left
/// it.
enum Process {
    /// The PID file descriptor opened for the tool's PID, ahead of a wait
    /// by PID that found a running child at that PID.
    Confirmed(OwnedFd),
    /// `Refused` retains a non-`ESRCH` error from [`pidfd`] when the
    /// subsequent wait by PID finds a running child at the tool's PID.
    Refused(io::Error),
    /// `Unwaited` retains the wait error for subsequent wait calls. The
    /// runner's signals and waits for the tool end here.
    Unwaited(io::Error),
    /// The status a wait returned.
    Reaped(ExitStatus),
    /// The `ECHILD` of a wait, or the `ESRCH` of an open or of a signal by
    /// PID. The runner's signals and waits for the tool end here.
    /// If a signal by PID returns `ESRCH` for a tool with a confirmed
    /// descriptor, only a wait through that descriptor settles the tool.
    Released(io::Error),
}

/// A tool's input and the write of it to the tool's standard input.
#[derive(Default)]
struct Input {
    bytes: Vec<u8>,
    /// How many of `bytes` the pipe has taken.
    sent: usize,
    /// The tool's standard input, open while bytes remain to write.
    pipe: Option<ChildStdin>,
    /// The error that ended the write early.
    failed: Option<io::Error>,
}

impl Input {
    /// Writes what the pipe takes of the unsent bytes without waiting, and
    /// closes the pipe once every byte is written or a write fails.
    fn write(&mut self) {
        let Some(pipe) = self.pipe.as_mut() else {
            return;
        };
        match pipe.write(&self.bytes[self.sent..]) {
            Ok(count) => self.sent += count,
            Err(error) if blocked(&error) => {}
            Err(error) => {
                self.failed = Some(error);
                self.pipe = None;
            }
        }
        if self.sent == self.bytes.len() {
            self.pipe = None;
        }
    }

    /// How the write ended.
    ///
    /// # Errors
    ///
    /// The error that ended the write, or `WriteZero` for input left
    /// unwritten without one.
    fn written(&mut self) -> io::Result<()> {
        match self.failed.take() {
            Some(error) => Err(error),
            None if self.sent < self.bytes.len() => Err(io::ErrorKind::WriteZero.into()),
            None => Ok(()),
        }
    }
}

/// One of the tool's two output pipes while the run still uses it.
struct Pipe<T> {
    pipe: Option<T>,
    /// The error of the read that closed the pipe ahead of its end.
    unread: Option<io::Error>,
}

impl<T: AsRawFd> Pipe<T> {
    /// `pipe`, switched to nonblocking I/O.
    ///
    /// # Errors
    ///
    /// The `fcntl` error.
    fn new(pipe: Option<T>) -> io::Result<Self> {
        if let Some(pipe) = &pipe {
            nonblocking(pipe.as_raw_fd())?;
        }
        Ok(Self { pipe, unread: None })
    }

    fn fd(&self) -> Option<RawFd> {
        self.pipe.as_ref().map(AsRawFd::as_raw_fd)
    }
}

/// Sets `O_NONBLOCK` on `fd`.
///
/// # Errors
///
/// The `fcntl` error.
pub(super) fn nonblocking(fd: RawFd) -> io::Result<()> {
    let mut flags = 0;
    // SAFETY: `fd` is a descriptor the caller holds open for the call's
    // duration; `F_GETFL` reads its status flags and touches no memory.
    // `F_GETFL` returns status flags, but `wrapped` expects 0 on success.
    kept_threads::descriptor::wrapped("fcntl", || unsafe {
        let read = raw(
            libc::SYS_fcntl,
            [Word::from(fd), Word::from(libc::F_GETFL), 0, 0, 0, 0],
        );
        match libc::c_int::try_from(read) {
            Ok(read) if read >= 0 => {
                flags = read;
                0
            }
            _ => read,
        }
    })?;
    let set = Word::from(flags | libc::O_NONBLOCK);
    // SAFETY: `fd` is the same descriptor; `F_SETFL` takes the flags
    // by value and touches no memory.
    kept_threads::descriptor::wrapped("fcntl", || unsafe {
        raw(
            libc::SYS_fcntl,
            [Word::from(fd), Word::from(libc::F_SETFL), set, 0, 0, 0],
        )
    })
}

impl Running {
    /// `child`, spawned just now: reads the deadline's start instant, then
    /// attempts to open a PID file descriptor for the tool's PID and waits
    /// once by PID without blocking, whatever the open returned. The runner
    /// treats the descriptor as confirmed if the open succeeds and that
    /// wait finds a running child at that PID. Where the open fails and the
    /// wait gives the same result, `new` returns a runner whose tool is
    /// [`Process::Released`] for `ESRCH` and [`Process::Refused`] for any
    /// other open error.
    pub(crate) fn new(child: Child) -> Self {
        let started = Instant::now();
        let process = confirm(&child);
        Self {
            tool: Some(Tool { child, process }),
            deadline: started + LIMITS.total,
            input: Input::default(),
            stdout: LIMITS.stdout,
            listing: false,
        }
    }

    /// The instant at which this tool's run reaches its total deadline.
    pub(crate) fn deadline(&self) -> Instant {
        self.deadline
    }

    /// This tool with its run reaching its total deadline at `deadline`,
    /// where that instant lies ahead of the one its spawn gave it; every
    /// other bound stays. For a run that repeats a listing run and shares
    /// the first run's deadline for its input, output and exit waits, and
    /// for each process of a settled listing run of a program that takes
    /// one command a process, which share the settled run's
    /// ([`Kernel::start_settled_listing`](super::host::Kernel::start_settled_listing)).
    pub(crate) fn ending_by(mut self, deadline: Instant) -> Self {
        self.deadline = self.deadline.min(deadline);
        self
    }

    /// This tool with its run capturing at most `stdout` bytes of standard
    /// output, in the place of the bound in [`LIMITS`]; every other bound
    /// stays. For a run that prints several listings, each of which a run
    /// of its own holds inside [`LIMITS`].
    pub(crate) fn within(mut self, stdout: usize) -> Self {
        self.stdout = stdout;
        self
    }

    /// This tool with its run a listing run: a run of `ip` whose standard
    /// output the caller judges as a listing of the kernel's state. Such a
    /// run that ends with status 0 fails where its standard error holds any
    /// byte, and where the read of its standard error failed, which leaves
    /// unread what `ip` printed there. `ip` prints there that the kernel
    /// flagged a reply of the listing as interrupted (`Dump was interrupted
    /// and may be inconsistent.`), that a dump ended ahead of its last
    /// reply (`Dump terminated`, behind which its link and address listings
    /// print no entry and still end with status 0) and that a reply reached
    /// it cut short (`Message truncated`): in each the listing may lack an
    /// entry that stood throughout. The run
    /// also fails where its standard output is no valid UTF-8: the caller
    /// compares the listing's words, and a decode that replaced such bytes
    /// would make one word of two names `ip` printed apart. A run
    /// of `ip` that writes is no listing run: a text behind its
    /// commands does not undo them. A listing run that is dropped
    /// unfinished kills its tool where a signal reaches it, awaits the
    /// reap for up to the cleanup
    /// bound and then leaves the tool unreaped where its exit has not
    /// come, where the drop of every other run waits until the tool's
    /// exit: the mode is for a tool that changes nothing on the host and
    /// holds no file of a lock.
    pub(crate) fn listing(mut self) -> Self {
        self.listing = true;
        self
    }

    /// Gives the tool `input` as its whole standard input: writes what the
    /// tool's input pipe takes without waiting, which is all of an input of
    /// at most `PIPE_BUF` bytes, and closes the pipe when that is all of
    /// `input`, so the tool reads the input's end. [`run`](Self::run)
    /// writes the rest. An error setting the pipe nonblocking or writing to
    /// it returns from `run` as the input write's error.
    pub(crate) fn feed(&mut self, input: &str) {
        let pipe = self.tool.as_mut().and_then(|tool| tool.child.stdin.take());
        self.input = Input {
            bytes: input.as_bytes().to_vec(),
            ..Input::default()
        };
        match pipe.as_ref().map(|pipe| nonblocking(pipe.as_raw_fd())) {
            Some(Err(error)) => self.input.failed = Some(error),
            _ => self.input.pipe = pipe,
        }
        self.input.write();
    }

    /// Runs the fed tool to its exit inside [`LIMITS`], with the
    /// standard-output bound [`within`](Self::within) set and the deadline
    /// [`ending_by`](Self::ending_by) set in the place of theirs: writes
    /// the input
    /// [`feed`](Self::feed) left unwritten, closing standard input once it
    /// is written, while it captures both output streams, then waits for
    /// the exit. A tool never fed reads an empty input. A run past an
    /// output bound, and a run past its deadline whose tool the last look
    /// behind the deadline does not find ended with its pipes closed, ends
    /// in the stop's kill and bounded reap, which gives up the
    /// runner's handle with [`Stopped::reaped`] recording whether its exit
    /// was observed. A run that fails with its tool unsettled, on a
    /// `poll` or `fcntl` error of its capture, on a failed read of
    /// standard output or on an error of its wait for the exit, a
    /// [`pidfd`] error among them, sends the tool its kill and
    /// awaits its reap for up to the cleanup bound, as a stop does, and in waits that do
    /// not block where `poll` on the confirmed descriptor fails or the kill
    /// went by PID and the descriptor stays refused
    /// ([`settle_unread`](Self::settle_unread)), before it answers the
    /// error it met first. So a run that returns, with whatever answer,
    /// leaves no tool to the drop's reap, which has no bound for a run that
    /// is no listing run.
    /// Once its pipes close, a run whose tool a failed wait settled, at
    /// [`new`](Self::new) or later, returns that wait's error, and the tool
    /// gets no further signal or wait; a bound passed while a background
    /// child holds a pipe comes first. A tool that exits while a background
    /// child it started holds an output pipe open runs to the deadline.
    ///
    /// A nonzero exit takes precedence over an error writing the input,
    /// and so does the failure of a listing run with status 0 on its
    /// standard error. A listing run with a nonzero exit is the exception
    /// to the first: a caller may read its standard error as the run's
    /// answer to its whole input, so a failed read of that stream and an
    /// input left short come ahead of the text.
    ///
    /// # Errors
    ///
    /// `Other` with the captured standard error for a nonzero exit, which
    /// for a [listing](Self::listing) run is that stream read to its end
    /// behind an input written whole; the
    /// error of a write that left the input short, `TimedOut` with a
    /// [`Stopped`] at the deadline, `FileTooLarge` with a [`Stopped`] for
    /// an output past its bound, or a [`pidfd`], `poll`, `fcntl`, output
    /// read, wait or signal error. For a [listing](Self::listing) run, the
    /// error of a failed read of its standard error, whatever its exit,
    /// and for one that ends with a nonzero exit the error of a write that
    /// left its input short, ahead of that `Other`. For one that
    /// ends with status 0, `InvalidData` with the first [`SHOWN`] bytes of its standard
    /// error where it captured any byte there, and `InvalidData` where
    /// its standard output is no valid UTF-8. Every other run returns such
    /// an output with the replacement character in the place of each byte
    /// sequence that is no UTF-8.
    pub(crate) fn run(&mut self) -> io::Result<String> {
        let deadline = self.deadline;
        let tool = self.tool.as_mut().ok_or(io::ErrorKind::Other)?;
        drop(tool.child.stdin.take());
        let Captured {
            stdout,
            stderr,
            unread,
        } = match capture(&mut tool.child, &mut self.input, deadline, self.stdout) {
            Ok(captured) => captured,
            Err(Capture::Stopped(bound)) => return Err(self.stop(bound)),
            Err(Capture::Failed(error) | Capture::Unread(error)) => {
                // The tool may still run: it is sent its kill and its reap awaited for up to the
                // cleanup bound, and the run answers the error it met.
                self.settle_unread();
                return Err(error);
            }
        };
        let exited = match tool.exit(deadline) {
            Ok(exited) => exited,
            Err(error) => {
                // The wait failed with the tool unsettled, or settled it with its error: a tool a
                // signal reaches is killed and its reap awaited inside the cleanup bound.
                self.settle_unread();
                return Err(error);
            }
        };
        let Some(status) = exited else {
            return Err(self.stop(Bound::Deadline));
        };
        if !status.success() {
            if self.listing {
                // A caller may take this text for the run's answer to its whole input.
                if let Some(error) = unread {
                    return Err(error);
                }
                self.input.written()?;
            }
            return Err(io::Error::other(
                String::from_utf8_lossy(&stderr).into_owned(),
            ));
        }
        if self.listing {
            // What `ip` printed may stand in what a failed read left unread.
            if let Some(error) = unread {
                return Err(error);
            }
            // Any text there tells of a listing that may not be whole behind a status of 0.
            if !stderr.is_empty() {
                let shown = String::from_utf8_lossy(&stderr[..stderr.len().min(SHOWN)]);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("the listing run wrote to its standard error: {shown:?}"),
                ));
            }
        }
        self.input.written()?;
        match String::from_utf8(stdout) {
            Ok(output) => Ok(output),
            // A lossy decode puts one character in the place of each byte sequence that is no UTF-8,
            // so two names `ip` prints as different bytes would read as one word of the listing.
            Err(_) if self.listing => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the listing run printed bytes that are no UTF-8",
            )),
            Err(invalid) => Ok(String::from_utf8_lossy(invalid.as_bytes()).into_owned()),
        }
    }

    /// Kills the tool for passing `bound`, awaits its reap for the cleanup
    /// bound, and returns the refusal recording both. A tool already
    /// settled gets no signal and no wait: a reaped one reads as reaped and
    /// a released one as unreaped. A wait that fails with `ECHILD` records
    /// the reap as incomplete. Where the wait in `poll` on the tool's
    /// descriptor answers an error with the tool unsettled, or the open of
    /// the descriptor is refused again behind a kill by PID, the stop waits
    /// on without blocking until the exit or the bound
    /// ([`Tool::reap_killed`]), and records the reap those waits reach.
    ///
    /// Where [`Tool::terminate`] fails, and where the wait for the reap
    /// leaves the tool in [`Process::Unwaited`], `stop` returns the error
    /// [`unstopped`] builds: the kind of the failed signal or wait, and a
    /// text that names the PID, `bound` and that failure. It holds no
    /// [`Stopped`].
    fn stop(&mut self, bound: Bound) -> io::Error {
        let Some(mut tool) = self.tool.take() else {
            return io::ErrorKind::Other.into();
        };
        if !tool.settled() {
            if let Err(error) = tool.terminate() {
                return unstopped(&tool, bound, &error);
            }
            if !tool.settled() {
                tool.reap_killed(Instant::now() + LIMITS.cleanup);
            }
            if let Process::Unwaited(error) = &tool.process {
                return unstopped(&tool, bound, error);
            }
        }
        Stopped {
            pid: tool.child.id(),
            bound,
            reaped: matches!(tool.process, Process::Reaped(_)),
        }
        .error()
    }

    /// Kills the tool behind a failure of its run that leaves it
    /// unsettled, a failed capture, a failed read of its standard output
    /// or a failed wait for its exit, and at the drop of a
    /// [listing](Self::listing) run that left it unsettled, and
    /// awaits its reap for up to the cleanup bound, as [`stop`](Self::stop) does,
    /// and gives up the runner's handle. A stop's refusal records whether
    /// the tool was reaped, and neither the error this run answers nor
    /// the drop records anything of the tool. Where the wait in `poll` answers an error with the
    /// tool unsettled, the run or the drop waits on
    /// without blocking until the exit or the bound
    /// ([`Tool::reap_killed`]): through the confirmed descriptor where
    /// `poll` on it failed, and by PID where the kill went by PID and the
    /// open of the descriptor is refused again. A tool no signal reaches,
    /// and one a failed wait settled, stay as they are.
    fn settle_unread(&mut self) {
        let Some(mut tool) = self.tool.take() else {
            return;
        };
        if tool.settled() || tool.terminate().is_err() || tool.settled() {
            return;
        }
        tool.reap_killed(Instant::now() + LIMITS.cleanup);
    }
}

fn unstopped(tool: &Tool, bound: Bound, error: &io::Error) -> io::Error {
    let pid = tool.child.id();
    io::Error::new(
        error.kind(),
        format!("tool {pid} {bound}: {error}; its host effect is unknown"),
    )
}

impl Drop for Running {
    fn drop(&mut self) {
        // A listing run writes nothing on the host, and its caller may hold a lock that others wait for: the
        // tool it leaves unsettled is killed and its reap awaited for up to the cleanup bound.
        if self.listing {
            self.settle_unread();
        } else if let Some(mut tool) = self.tool.take()
            && !tool.settled()
            && tool.terminate().is_ok()
        {
            tool.reap();
        }
    }
}

impl Tool {
    /// Whether a wait has settled the tool, as reaped or as released.
    fn settled(&self) -> bool {
        matches!(self.process, Process::Reaped(_) | Process::Released(_))
    }

    fn settle_if_exited(&mut self) {
        let waited = match &self.process {
            Process::Confirmed(descriptor) => wait(&self.child, Some(descriptor), false),
            _ => return,
        };
        match settled_by(waited) {
            Ok(None) => {}
            Ok(Some(settled)) => self.process = settled,
            Err(error) => self.process = Process::Unwaited(error),
        }
    }

    fn terminate(&mut self) -> io::Result<()> {
        debug_assert!(!self.settled(), "a settled tool gets no signal");
        if let Process::Refused(_) = self.process {
            self.process = confirm(&self.child);
        }
        let mut sent = match &self.process {
            Process::Confirmed(descriptor) => signal(descriptor),
            Process::Refused(_) => kill_by_pid(&self.child),
            Process::Unwaited(error) => return Err(again(error)),
            Process::Reaped(_) | Process::Released(_) => return Ok(()),
        };
        if matches!(self.process, Process::Confirmed(_)) && sent.is_err() {
            self.settle_if_exited();
            sent = match &self.process {
                Process::Confirmed(_) => kill_by_pid(&self.child),
                Process::Unwaited(error) => return Err(again(error)),
                _ => return Ok(()),
            };
        }
        match sent {
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => {
                if matches!(self.process, Process::Confirmed(_)) {
                    self.settle_if_exited();
                    return match &self.process {
                        Process::Confirmed(_) => Err(error),
                        Process::Unwaited(waited) => Err(again(waited)),
                        _ => Ok(()),
                    };
                }
                self.process = Process::Released(error);
                Ok(())
            }
            sent => sent,
        }
    }

    fn reap(&mut self) {
        let descriptor = match &self.process {
            Process::Confirmed(descriptor) => Some(descriptor),
            Process::Refused(_) => None,
            Process::Unwaited(_) | Process::Reaped(_) | Process::Released(_) => return,
        };
        let _reaped = wait(&self.child, descriptor, true);
    }

    /// Waits for the tool's exit until `deadline`. With a confirmed
    /// descriptor, this thread sleeps in `poll` on the descriptor until a
    /// wait through the descriptor settles the tool or fails. Where a
    /// reading of the clock finds the deadline reached, `exit` makes one
    /// more wait, which does not block, and returns what it found: the
    /// tool's status, the wait's error, or `None` for a tool it found
    /// running. This thread can be held between a wait and that reading
    /// until the deadline has passed, and a tool that ended in the hold
    /// can have ended inside its bound.
    /// A settled tool gets no wait and returns what settled it.
    /// For a [`Process::Refused`] tool, `exit` retries confirmation.
    /// The runner confirms the new descriptor when the retry succeeds and
    /// its wait by PID finds a running child at the tool's PID.
    ///
    /// # Errors
    ///
    /// The [`pidfd`] error from a refused retry, the `poll`
    /// error, or the error of the wait that settled the tool as released.
    /// A wait that fails for a cause other than `ECHILD` leaves the tool
    /// [`Process::Unwaited`], and `exit` returns that wait's error.
    fn exit(&mut self, deadline: Instant) -> io::Result<Option<ExitStatus>> {
        match self.process {
            Process::Confirmed(_) => self.settle_if_exited(),
            Process::Refused(_) => self.process = confirm(&self.child),
            Process::Unwaited(_) | Process::Reaped(_) | Process::Released(_) => {}
        }
        // Whether a wait stands behind a reading that found the deadline reached.
        let mut passed = false;
        loop {
            let exited = match &self.process {
                Process::Confirmed(_) if passed => return Ok(None),
                Process::Confirmed(descriptor) => descriptor.as_raw_fd(),
                Process::Reaped(status) => return Ok(Some(*status)),
                Process::Refused(error) | Process::Unwaited(error) | Process::Released(error) => {
                    return Err(again(error));
                }
            };
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                // The wait ahead of this reading can stand ahead of the deadline, and the tool's end
                // between the two: one more wait follows the reading, and the loop's head returns
                // what it left, a status, its error, or `None` for a tool it found running.
                self.settle_if_exited();
                passed = true;
                continue;
            }
            let [exited] = poll([(Some(exited), libc::POLLIN)], left)?;
            self.settle_if_exited();
            if exited && matches!(self.process, Process::Confirmed(_)) {
                // The kernel reports a traced child's exit here before its
                // tracer releases the status, and the descriptor stays
                // readable until then. A pause that fails ends the wait
                // with its error, as a failed `poll` on the descriptor
                // does: the wait does not go on as a loop with no pause. One
                // more wait follows the pause, ahead of the next read of the
                // deadline: a status the tracer lets go inside the last
                // pause is taken.
                pause(left)?;
                self.settle_if_exited();
            }
        }
    }

    /// Awaits, until `deadline`, the reap of a tool that was sent its
    /// kill: in `poll` on its descriptor ([`exit`](Self::exit)), and, where
    /// that wait answers an error with the tool unsettled, in waits that do
    /// not block ([`reap_unpolled`](Self::reap_unpolled)).
    fn reap_killed(&mut self, deadline: Instant) {
        if self.exit(deadline).is_err() {
            self.reap_unpolled(deadline);
        }
    }

    /// Waits, with no `poll` on a descriptor of the tool, for the exit of a
    /// tool that [`exit`](Self::exit) left unsettled with an error behind
    /// [`terminate`](Self::terminate): one wait that does not block and
    /// then a [`pause`], until a wait settles the tool or fails, or until
    /// one more wait, made at once behind a reading of the clock that found
    /// `deadline` reached, has found the tool still running. It sends no
    /// signal. A tool whose descriptor is
    /// [`Process::Confirmed`], where `poll` on it failed, is awaited
    /// through that descriptor alone. A tool whose descriptor is
    /// [`Process::Refused`] got its signal by PID and is awaited by PID.
    /// Those waits name the tool only while it holds its PID: while the
    /// `SIGCHLD` disposition keeps exited children waitable and the
    /// runner's waits alone reap it, from the wait ahead of the signal
    /// through the last wait here. The signal went out behind one read of
    /// such a disposition; where another thread changes the disposition or
    /// another waiter of the process reaps the tool in that span, a wait
    /// here can reap another child of the process that took the PID, as
    /// [`kill_by_pid`] states for its signal. A tool in any
    /// other state gets no wait.
    fn reap_unpolled(&mut self, deadline: Instant) {
        // Whether the wait at hand stands behind a reading that found the deadline reached.
        let mut passed = false;
        loop {
            let waited = match &self.process {
                Process::Confirmed(descriptor) => wait(&self.child, Some(descriptor), false),
                Process::Refused(_) => wait(&self.child, None, false),
                Process::Unwaited(_) | Process::Reaped(_) | Process::Released(_) => return,
            };
            match settled_by(waited) {
                Ok(Some(settled)) => self.process = settled,
                Err(error) => self.process = Process::Unwaited(error),
                Ok(None) if passed => return,
                Ok(None) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        // The wait ahead of this reading can stand ahead of the deadline, and the
                        // tool's end between the two: one more wait follows at once, and the waits
                        // end behind it whatever it finds.
                        passed = true;
                        continue;
                    }
                    // This wait stands where `poll` on the tool's descriptor failed or none opens, and
                    // it is what reaps the killed tool: a pause that fails ends the pause alone, behind
                    // a sleep or a yield of its own, and the next wait follows, inside the bound read
                    // above.
                    let _paused = pause(left);
                }
            }
        }
    }
}

/// Pauses a loop of waits for a tool's exit: sleeps in `poll` with no
/// descriptor for `left`, a millisecond at most. A signal ends the pause
/// early and a `poll` that fails ends it with no panic, so
/// the loop reads its deadline behind every pause. A pause whose `poll`
/// fails still gives the processor up ([`rest`]), so a loop that waits on
/// behind it does not run with no call that sleeps or yields.
///
/// # Errors
///
/// The `poll` error.
fn pause(left: Duration) -> io::Result<()> {
    let brief = left.min(Duration::from_millis(1));
    #[cfg(test)]
    if let Some(errno) = paused() {
        rest(brief);
        return Err(io::Error::from_raw_os_error(errno));
    }
    #[cfg(test)]
    if let Some(longer) = LENGTHENED.get().filter(|_| HELD.get().1) {
        let _lengthened = idle(longer);
    }
    let paused = poll::<0>([], brief).map(drop);
    if paused.is_err() {
        rest(brief);
    }
    paused
}

/// Gives the processor up for `brief`, a second at most, behind a pause
/// whose `poll` failed: sleeps in `nanosleep(2)`, called directly, since
/// the standard library's sleep panics on an error answer of that call,
/// and yields the processor once where the call fails with an error that
/// is no interruption. Neither call's failure is an error of the pause.
fn rest(brief: Duration) {
    let request = libc::timespec {
        tv_sec: 0,
        tv_nsec: libc::c_long::from(brief.subsec_nanos().min(999_999_999)),
    };
    // SAFETY: `request` is a valid `timespec` that outlives the call, which reads it and, with a null
    // second argument, writes nothing.
    let slept = unsafe { libc::nanosleep(&raw const request, std::ptr::null_mut()) };
    if slept != 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
        // SAFETY: `sched_yield` takes no argument and touches no memory of the caller.
        let _yielded = unsafe { libc::sched_yield() };
    }
}

/// Why a [`timed_wait`] ended ahead of its interval: a value and no text. The error [`idle`] returns for it is
/// built from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Untimed {
    /// The interval ends past what the clock holds.
    Past,
    /// The wait's `poll` gave no reading so.
    Unpolled(descriptor::Unpolled),
}

impl From<Untimed> for io::Error {
    fn from(untimed: Untimed) -> Self {
        match untimed {
            Untimed::Past => io::ErrorKind::InvalidInput.into(),
            Untimed::Unpolled(unpolled) => unpolled.told(0),
        }
    }
}

/// Waits out `interval` on the monotonic clock in `poll(2)` with no
/// descriptor, repeated until the interval has passed: a signal ends one
/// `poll` early, and the next follows it. The wait takes no path through
/// the standard library's sleep, which panics on an error answer of its
/// system call, as a host's system call policy can give one. The wait
/// and the reading of each `poll`'s result ask the allocator for nothing,
/// on a failure as on a success, so a thread that must not end on a
/// refused allocation waits here.
///
/// # Errors
///
/// How the wait ended ahead of its interval, with no text built: the
/// `poll` gave no reading, and a `poll` that fails is not repeated; or
/// the interval ends past what the clock holds.
pub(crate) fn timed_wait(interval: Duration) -> Result<(), Untimed> {
    let until = Instant::now().checked_add(interval).ok_or(Untimed::Past)?;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        #[cfg(test)]
        if let Some(errno) = refused_poll() {
            let refused = kept_threads::descriptor::Failed::Errno(errno);
            return Err(Untimed::Unpolled(descriptor::Unpolled::Failed(refused)));
        }
        descriptor::readiness::<0>([], left).map_err(Untimed::Unpolled)?;
    }
}

/// [`timed_wait`] with its failure told as an error, for a caller that
/// reads or reports it.
///
/// # Errors
///
/// The `poll` error, with which the wait ends ahead of its interval: a
/// `poll` that fails is not repeated. `InvalidInput` for an interval that
/// ends past what the clock holds.
pub(crate) fn idle(interval: Duration) -> io::Result<()> {
    timed_wait(interval).map_err(io::Error::from)
}

/// Why a capture ended before the tool's pipes closed.
enum Capture {
    Stopped(Bound),
    Failed(io::Error),
    /// A read of standard output failed with an error no retry clears.
    Unread(io::Error),
}

/// What a capture took of the tool's two output streams.
struct Captured {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    /// The error of a read of standard error that failed and closed that
    /// stream ahead of its end.
    unread: Option<io::Error>,
}

/// Writes the unsent part of `input` to `child` and drains both its output
/// streams until every pipe closes, standard output within `limit` bytes
/// and standard error within its bound in [`LIMITS`], and returns what it
/// took of the two streams. The write's outcome shows in
/// [`Input::written`]. Where a reading of the clock finds `deadline`
/// reached, the capture makes one last pass over the two output pipes,
/// with no `poll` and no write of input: it reads both open output pipes
/// in turns until a turn takes no byte from either, or to a stream's byte
/// bound, and a read of that
/// pass ends the capture as a read of any other turn does. Where every
/// pipe is then closed, the capture returns what it took. This thread can
/// be held between a turn's drains and that reading until the deadline has
/// passed, and a tool whose last bytes and whose streams' ends stand
/// unread in the pipes can have ended inside its bound.
///
/// # Errors
///
/// `Stopped(Deadline)` where the last pass, behind a reading of the clock
/// that found `deadline` reached, left a pipe open, the input's among
/// them, `Stopped(Stdout)` or
/// `Stopped(Stderr)` for a stream past its bound, `Failed` with the
/// `fcntl` or `poll` error, and `Unread` with the error of a failed read of
/// standard output.
fn capture(
    child: &mut Child,
    input: &mut Input,
    deadline: Instant,
    limit: usize,
) -> Result<Captured, Capture> {
    let failed = Capture::Failed;
    let mut stdout = Pipe::new(child.stdout.take()).map_err(failed)?;
    let mut stderr = Pipe::new(child.stderr.take()).map_err(failed)?;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    // Whether the last pass stands behind a reading that found the deadline reached.
    let mut passed = false;
    while input.pipe.is_some() || stdout.pipe.is_some() || stderr.pipe.is_some() {
        if passed {
            return Err(Capture::Stopped(Bound::Deadline));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            // The drains ahead of this reading can stand ahead of the deadline, and the tool's last
            // bytes and the end of each stream between the two: one last pass reads each open output
            // pipe, with no `poll`, which would wait, and repeats while a repeat took a byte, since
            // a stream's end shows only in a read of its own. It writes no input. The loop's head
            // returns what the pass left: what the capture took, or the stop for a pipe still open.
            loop {
                let taken = out.len() + err.len();
                drain(true, &mut stdout, &mut out, limit, Bound::Stdout)?;
                drain(true, &mut stderr, &mut err, LIMITS.stderr, Bound::Stderr)?;
                if out.len() + err.len() == taken {
                    break;
                }
            }
            passed = true;
            continue;
        }
        let ready = poll(
            [
                (input.pipe.as_ref().map(AsRawFd::as_raw_fd), libc::POLLOUT),
                (stdout.fd(), libc::POLLIN),
                (stderr.fd(), libc::POLLIN),
            ],
            left,
        )
        .map_err(failed)?;
        if ready[0] {
            input.write();
        }
        drain(ready[1], &mut stdout, &mut out, limit, Bound::Stdout)?;
        drain(
            ready[2],
            &mut stderr,
            &mut err,
            LIMITS.stderr,
            Bound::Stderr,
        )?;
    }
    Ok(Captured {
        stdout: out,
        stderr: err,
        unread: stderr.unread,
    })
}

/// Reads what `pipe` holds when `ready`, appending it to `captured`, whose
/// capacity stays within `limit`, and closes the pipe at its end, and the
/// standard-error pipe at a read error as well, which it keeps in
/// [`Pipe::unread`]: the run's answer rests on the tool's exit and its
/// standard output, and standard error is the text of a failure, and what
/// judges a listing run beside its exit, which [`Running::run`] answers
/// with that read's error.
///
/// # Errors
///
/// `Stopped(bound)` for a read that would carry the stream past `limit`
/// bytes, and `Unread` with the error of a read of standard output that no
/// retry clears: what the stream held behind it is unread, so the capture
/// is no complete output. [`Running::run`] then sends the tool, which may
/// still run, its kill where a signal reaches it, and awaits its reap for
/// up to the cleanup bound before it answers that error: a tool no signal
/// reaches is left running, and one that outlasts the bound unreaped.
fn drain<T: Read>(
    ready: bool,
    pipe: &mut Pipe<T>,
    captured: &mut Vec<u8>,
    limit: usize,
    bound: Bound,
) -> Result<(), Capture> {
    let Some(stream) = pipe.pipe.as_mut().filter(|_| ready) else {
        return Ok(());
    };
    let mut chunk = [0; 8192];
    // One byte past the bound shows the stream passed it.
    let room = (limit.saturating_add(1) - captured.len()).min(chunk.len());
    match stream.read(&mut chunk[..room]) {
        Ok(0) => pipe.pipe = None,
        Ok(count) if captured.len() + count > limit => return Err(Capture::Stopped(bound)),
        Ok(count) => {
            // The capture grows when a read does not fit it, by doubling, and growth stops at the
            // bound, so a stream's capture requests at most `limit` bytes of capacity.
            let needed = captured.len() + count;
            if needed > captured.capacity() {
                let wanted = needed.max(captured.capacity().saturating_mul(2));
                captured.reserve_exact(wanted.min(limit) - captured.len());
            }
            captured.extend_from_slice(&chunk[..count]);
        }
        Err(error) if blocked(&error) => {}
        Err(error) if bound == Bound::Stdout => return Err(Capture::Unread(error)),
        Err(error) => {
            pipe.pipe = None;
            pipe.unread = Some(error);
        }
    }
    Ok(())
}

/// Whether `error` means the call would block or was interrupted. A turn
/// of the capture retries it behind its next `poll`; the capture's last
/// pass, which makes no `poll`, takes it as nothing read.
fn blocked(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

/// [`descriptor::poll`] over `fds`, with the timeout that function asks for `left`: which of them are ready
/// for their events.
///
/// # Errors
///
/// The errors of [`descriptor::poll`]; `EINTR` returns no descriptor ready.
fn poll<const N: usize>(
    fds: [(Option<RawFd>, libc::c_short); N],
    left: Duration,
) -> io::Result<[bool; N]> {
    #[cfg(test)]
    if let Some(errno) = refused_poll() {
        return Err(io::Error::from_raw_os_error(errno));
    }
    descriptor::poll(fds, left)
}

/// `confirm` calls [`pidfd`], then performs one nonblocking wait by PID.
/// The descriptor opened for `child`'s PID is [`Process::Confirmed`] if the
/// open succeeds and the wait finds a running child at that PID. Where the
/// open fails and the wait gives the same result, the tool is
/// [`Process::Released`] for `ESRCH` and [`Process::Refused`] for any other
/// open error. A wait that returns a status or fails decides the state
/// whatever the open returned: [`Process::Reaped`], [`Process::Released`]
/// for `ECHILD`, and [`Process::Unwaited`] for any other wait error.
fn confirm(child: &Child) -> Process {
    let opened = pidfd(child);
    match settled_by(wait(child, None, false)) {
        Ok(Some(settled)) => settled,
        Err(error) => Process::Unwaited(error),
        Ok(None) => match opened {
            Ok(descriptor) => Process::Confirmed(descriptor),
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => Process::Released(error),
            Err(error) => Process::Refused(error),
        },
    }
}

fn settled_by(waited: io::Result<Option<ExitStatus>>) -> io::Result<Option<Process>> {
    match waited {
        Ok(Some(status)) => Ok(Some(Process::Reaped(status))),
        Ok(None) => Ok(None),
        Err(error) if error.raw_os_error() == Some(libc::ECHILD) => {
            Ok(Some(Process::Released(error)))
        }
        Err(error) => Err(error),
    }
}

/// One argument slot of a raw system call: the machine word Linux reads
/// from each argument register on the workspace's targets.
pub(crate) type Word = libc::c_long;

// An address passes as a `Word` by an `as` cast, which keeps every bit
// where the two types have one width.
const _: () = assert!(size_of::<usize>() == size_of::<Word>());

/// `raw` passes `number` and the six `c_long` words in order to the
/// variadic `syscall` wrapper, and returns the call's value, or -1 with the
/// thread's last error set.
///
/// A Linux system call handler reads only the parameters it declares. An
/// entry observer such as a seccomp filter sees all six words, so each
/// caller fills the slots its handler leaves unread with zero.
///
/// # Safety
///
/// The caller must supply each argument in the form `number` requires: a
/// descriptor the caller holds open across the call, a value, 0 for a null
/// pointer that `number` reads as absent, or an address. Each address the
/// kernel reads or writes through, whether a word or an integer stored in
/// memory the call reads, is a pointer's `expose_provenance`, cast to
/// `Word` for a word. For each address, the caller must permit every read
/// and write the call performs through the original pointer. That memory,
/// and each range the kernel reaches through an address stored in it, stays
/// valid for every access the call starts, including accesses after `raw`
/// returns. Each byte the call writes, a partial write on an error
/// included, leaves each live Rust value valid for its type. Where such a
/// write changes a value that a safety invariant covers, such as a length
/// that unsafe code trusts, the invariant holds again before any code
/// relies on it. `number` names a call that either ends the process or
/// returns at most once, to its caller on the calling thread. A handler,
/// callback or later kernel action that the call registers must be safe at
/// each time it runs. The call's effect must leave each descriptor, mapping
/// and thread that Rust code owns as that code expects, and each resource
/// that Rust code borrows as its owner and the borrow expect.
pub(crate) unsafe fn raw(number: libc::c_long, words: [Word; 6]) -> libc::c_long {
    let [first, second, third, fourth, fifth, sixth] = words;
    // SAFETY: the signature fixes one `c_long` for each of the six argument
    // slots the wrapper reads after `number`. The caller's contract covers
    // what the call reads and writes through the words.
    unsafe { libc::syscall(number, first, second, third, fourth, fifth, sixth) }
}

/// A descriptor of the process that holds `child`'s PID at the call, which
/// `poll` reports readable once that process has exited. The descriptor
/// comes from [`kept_threads::descriptor::of_process`], which owns the
/// value `pidfd_open` returns once `/proc` shows it as a process descriptor
/// of that process. [`confirm`]'s wait by PID after the open finds whether
/// a running child is at that PID. If the tool held its PID from the spawn
/// to that wait, the PID named the tool at the open. The module
/// `kept_threads::descriptor` passes its raw calls six words each, as
/// [`raw`] does. `pidfd_open` needs Linux 5.3 or later and the check's
/// `openat2` Linux 5.6.
///
/// # Errors
///
/// `pidfd` returns `pidfd_open` errors unchanged, including `ESRCH` when no
/// process holds the PID. A value of 0, a value that fails the check, a
/// failed read of `/proc` and a PID that does not fit in `pid_t` each give
/// an error with no OS error code; a value that fails the check stays open
/// and unowned.
pub(super) fn pidfd(child: &Child) -> io::Result<OwnedFd> {
    let opened = kept_threads::descriptor::of_process(child.id());
    #[cfg(test)]
    record(Act::Open {
        opened: opened.is_ok(),
    });
    opened
}

/// `signal` sends `SIGKILL` to the process that `descriptor` names, through
/// [`descriptor::signal`], whose rule on the calling thread's descriptor
/// table holds here. Success means the kernel accepted the signal.
/// [`wait`] observes the process's exit and reaps it. The send by PID is
/// [`kill_by_pid`]. `pidfd_send_signal` needs Linux 5.1 or later, below the
/// 5.3 that `pidfd_open` needs.
///
/// # Errors
///
/// The errors of [`descriptor::signal`].
pub(super) fn signal(descriptor: &OwnedFd) -> io::Result<()> {
    #[cfg(test)]
    record(Act::Signal(By::Descriptor));
    descriptor::signal(descriptor, libc::SIGKILL)
}

fn wait(
    child: &Child,
    descriptor: Option<&OwnedFd>,
    block: bool,
) -> io::Result<Option<ExitStatus>> {
    let waited = exited(child, descriptor, block);
    #[cfg(test)]
    record(Act::Wait {
        by: descriptor.map_or(By::Pid, |_| By::Descriptor),
        block,
        found: match &waited {
            Ok(None) => Found::Running,
            Ok(Some(_)) => Found::Exited,
            Err(error) => Found::Failed(error.raw_os_error()),
        },
    });
    waited
}

/// One wait for `child`'s exit: through `descriptor` where the caller passes
/// one ([`descriptor::wait`]), and by the tool's PID where it passes none
/// ([`descriptor::wait_by_pid`]),
/// the path that is this runner's alone. [`confirm`] passes none behind an
/// open that succeeded, since its wait by PID is what confirms the
/// descriptor, and so does each wait for a tool whose open was refused.
fn exited(
    child: &Child,
    descriptor: Option<&OwnedFd>,
    block: bool,
) -> io::Result<Option<ExitStatus>> {
    #[cfg(test)]
    if !block && held() {
        return Ok(None);
    }
    match descriptor {
        Some(descriptor) => descriptor::wait(descriptor, block),
        None => descriptor::wait_by_pid(child, block),
    }
}

/// Whether the kernel keeps each exited child of this process until a wait
/// reaps it: `SIGCHLD` is neither ignored nor set with `SA_NOCLDWAIT`. The
/// answer is of the disposition at the call, which is the process's and
/// which any thread can change behind it.
///
/// A caller that reads a child's end by a wait, or signals a child by its
/// PID, asks ahead of the child's start. Where the answer is `false`, the
/// kernel reaps the child by itself: a wait then answers that no child
/// stands, with no status, and the child's PID can name another process.
///
/// # Errors
///
/// The `sigaction` error.
pub fn children_stay_waitable() -> io::Result<bool> {
    // SAFETY: an all-zero `sigaction` is a valid value for the call to
    // fill.
    let mut found: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: a null new action leaves the disposition as it is, and
    // `found` is storage for one `sigaction` that outlives the call.
    kept_threads::descriptor::wrapped("sigaction", || unsafe {
        libc::c_long::from(libc::sigaction(
            libc::SIGCHLD,
            std::ptr::null(),
            &raw mut found,
        ))
    })?;
    Ok(found.sa_sigaction != libc::SIG_IGN && found.sa_flags & libc::SA_NOCLDWAIT == 0)
}

/// The text of the error [`kill_by_pid`] returns where it sends no signal.
const UNWAITABLE: &str = "SIGCHLD is ignored or set with SA_NOCLDWAIT, so the tool's PID can name another \
                          process: no signal is sent by PID";

/// Sends `SIGKILL` to `child` by its PID where one read of the `SIGCHLD`
/// disposition by [`children_stay_waitable`] finds that the kernel keeps
/// exited children until a wait reaps them. Where the read finds the
/// handler set to `SIG_IGN` or the `SA_NOCLDWAIT` flag set, the PID can
/// name another process by the time of the signal, so the call sends
/// none.
///
/// The caller's wait just found a running child at the tool's PID. That
/// child is the tool itself only if the tool held its PID from the spawn
/// to the wait: another child of the process with a reused PID passes a
/// wait by PID. Given a wait that found the tool itself, the PID still
/// names the tool at the signal while the disposition keeps exited
/// children waitable and only the runner's waits reap the tool, from the
/// caller's wait through the signal. The read shows the disposition at
/// that instant alone. Where another thread ignores `SIGCHLD` or sets it
/// with `SA_NOCLDWAIT` between that wait and the signal, the kernel
/// releases a tool that exits under that disposition, even if the read
/// finds a restored disposition. Another waiter in the same process can
/// also reap the tool between the wait and the signal. The PID can then
/// name another process at the signal.
///
/// # Errors
///
/// The call returns `Unsupported` before signaling if the read finds
/// `SIGCHLD` ignored or set with `SA_NOCLDWAIT`. It returns the
/// `sigaction` error before signaling if the read fails, and the `kill`
/// error if the signal fails.
fn kill_by_pid(child: &Child) -> io::Result<()> {
    let waitable = children_stay_waitable().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("read the SIGCHLD disposition: {error}"),
        )
    })?;
    if !waitable {
        return Err(io::Error::new(io::ErrorKind::Unsupported, UNWAITABLE));
    }
    let pid = libc::pid_t::try_from(child.id())
        .ok()
        .filter(|pid| *pid > 0)
        .ok_or_else(|| io::Error::other("the tool's PID names no one process"))?;
    #[cfg(test)]
    record(Act::Signal(By::Pid));
    // SAFETY: `kill` takes the PID and the signal by value.
    kept_threads::descriptor::wrapped("kill", || unsafe {
        libc::c_long::from(libc::kill(pid, libc::SIGKILL))
    })
}

fn again(error: &io::Error) -> io::Error {
    error.raw_os_error().map_or_else(
        || io::Error::new(error.kind(), error.to_string()),
        io::Error::from_raw_os_error,
    )
}

/// Each `Act` records a runner operation on the tool process in the calling
/// thread's log.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    Open { opened: bool },
    Wait { by: By, block: bool, found: Found },
    Signal(By),
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum By {
    Pid,
    Descriptor,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Found {
    Running,
    Exited,
    Failed(Option<i32>),
}

#[cfg(test)]
thread_local! {
    static ACTS: std::cell::RefCell<Vec<Act>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The cases' hook on the calling thread: how many of the runner's waits that do not block
    /// answer that the tool runs, with no wait made, once the runner has recorded a signal, and
    /// whether it has recorded one since the hook was set.
    static HELD: std::cell::Cell<(usize, bool)> = const { std::cell::Cell::new((0, false)) };
    /// The cases' hook on the calling thread: the error number each `poll` fails with, with no
    /// call made, once the runner has recorded a signal.
    static UNPOLLED: std::cell::Cell<Option<libc::c_int>> = const { std::cell::Cell::new(None) };
    /// The cases' hook on the calling thread: the error number each pause between two waits
    /// fails with, with no `poll` made, once the runner has recorded a signal.
    static UNPAUSED: std::cell::Cell<Option<libc::c_int>> = const { std::cell::Cell::new(None) };
    /// How many pauses between two waits the runner began on the calling thread.
    static PAUSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The cases' hook on the calling thread: how much longer each pause between two waits
    /// lasts, once the runner has recorded a signal.
    static LENGTHENED: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
    /// The cases' hook on the calling thread: how long behind its call the last wait that
    /// `HELD` answers returns.
    static HELD_FOR: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn acts() -> Vec<Act> {
    ACTS.take()
}

/// Makes the first `waits` waits that do not block, behind the next signal
/// the runner sends on the calling thread, answer that the tool runs, with
/// no wait made: the tool stays unreaped past those waits whenever the
/// kernel ends it, so a case reads what the runner does next without
/// resting on the scheduler.
#[cfg(test)]
pub(crate) fn hold_behind_signal(waits: usize) {
    HELD.set((waits, false));
}

/// Makes each `poll` of the runner on the calling thread fail with `errno`,
/// with no call made, from the next signal [`hold_behind_signal`] counts
/// from: the runner's wait in `poll` for the tool it signalled fails, and
/// so does each [`pause`] between its waits behind that signal, and the
/// polls of its capture ahead of the signal are the kernel's. `None`
/// leaves every `poll` to the kernel again.
#[cfg(test)]
pub(crate) fn refuse_polls_behind_signal(errno: Option<libc::c_int>) {
    UNPOLLED.set(errno);
}

/// The error number the hook answers this `poll` with.
#[cfg(test)]
fn refused_poll() -> Option<libc::c_int> {
    UNPOLLED.get().filter(|_| HELD.get().1)
}

/// Makes each pause between two of the runner's waits on the calling
/// thread fail with `errno`, with no `poll` made, from the next signal
/// [`hold_behind_signal`] counts from, and leaves every other `poll` to the
/// kernel. `None` leaves the pauses to the kernel again.
#[cfg(test)]
pub(crate) fn refuse_pauses_behind_signal(errno: Option<libc::c_int>) {
    UNPAUSED.set(errno);
}

/// How many pauses between two waits the runner began on the calling
/// thread since the last call, a pause the hooks fail among them.
#[cfg(test)]
pub(crate) fn pauses() -> usize {
    PAUSES.take()
}

/// Makes each pause between two of the runner's waits on the calling
/// thread last `longer` than its own time, from the next signal
/// [`hold_behind_signal`] counts from, so a case moves a wait's deadline
/// into a pause. `None` leaves the pauses their own time again.
#[cfg(test)]
pub(crate) fn lengthen_pauses_behind_signal(longer: Option<Duration>) {
    LENGTHENED.set(longer);
}

/// Makes the last of the waits that [`hold_behind_signal`] answers on the
/// calling thread return `longer` behind its call, so a case holds the
/// runner's thread between a wait that found the tool running and the
/// reading of the clock behind it, past that wait's deadline. `None` lets
/// each held wait return at once again.
#[cfg(test)]
pub(crate) fn lengthen_last_held_wait(longer: Option<Duration>) {
    HELD_FOR.set(longer);
}

/// Counts this pause, and gives the error number the hook answers it with.
#[cfg(test)]
fn paused() -> Option<libc::c_int> {
    PAUSES.set(PAUSES.get() + 1);
    UNPAUSED.get().filter(|_| HELD.get().1)
}

/// Whether the hook answers this wait, and counts the wait where it does.
/// The last wait it answers lasts as [`lengthen_last_held_wait`] set.
#[cfg(test)]
fn held() -> bool {
    match HELD.get() {
        (left @ 1.., true) => {
            HELD.set((left - 1, true));
            if let Some(longer) = HELD_FOR.get().filter(|_| left == 1) {
                let _lengthened = idle(longer);
            }
            true
        }
        _ => false,
    }
}

#[cfg(test)]
fn record(act: Act) {
    if let Act::Signal(_) = act {
        HELD.set((HELD.get().0, true));
    }
    ACTS.with_borrow_mut(|acts| acts.push(act));
}
