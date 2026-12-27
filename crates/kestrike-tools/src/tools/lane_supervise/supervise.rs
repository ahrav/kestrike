//! The run of the tool `lane-supervise`. `supervised` starts one command and polls it for up to
//! `request.limit`. Where [`settled`] reads the limit, a recorded signal or a failed state reading,
//! `supervised` clears the group through [`stopped`], and under `request.drain` it clears the group
//! behind the command's exit through [`clear`]. It reaps the command behind its last signal. It
//! exits 125 where the probe of the state reading fails, where a reading of the command's state
//! fails, where a clearing or the wait behind it is incomplete, where another waiter or no wait
//! reaps the command, and where it cuts the launch at its bound or on a failed wait for its start.
//!
//! Invariant: [`sent`] calls `kernel.signal(group, signal)` only where `kernel.held(pid)` has just
//! answered `Held::Running` or `Held::Ended`: the leader is unreaped, so `pid` names its group.
//! The caller of `supervised` is the command's only waiter, and `supervised` reaps it only behind
//! its last signal.

use std::cell::Cell;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, ExitStatus};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use super::end::Line;
use super::limit::limit;
use super::members::live;
use super::poll::{paused, polled, polled_on, polled_until};
use crate::fixtures::close;
use crate::process::{self, Environment, Held, INTERRUPT, Interrupt, POLL};

pub const USAGE: &str = "usage: lane-supervise [--drain] [--end FILE] LIMIT COMMAND [ARGUMENT ...]";

/// The tool's exit code for a command that it stopped at its limit. A caller reads a stop by the
/// limit from this code, which no write can lose. The limit line can be absent beside it: the
/// tool waits one second at most for the write of a line.
pub const TIMED_OUT: u8 = 124;

pub const UNREAD: u8 = 125;

pub const GRACE: Duration = Duration::from_secs(30);

pub const REAP: Duration = Duration::from_secs(10);

// A child that a cut launch hands back at `REAP` keeps a grace of `GRACE - REAP`.
const _: () = assert!(REAP.as_nanos() < GRACE.as_nanos());

/// The bound on the wait for a command's start to return. The start returns once the kernel has
/// closed the child's close-on-exec descriptors inside `execve`.
pub const LAUNCH: Duration = Duration::from_secs(60);

/// `STATED` limits the waits for end-file creation and writing separately.
pub const STATED: Duration = Duration::from_secs(10);

const PAUSE: Duration = Duration::from_millis(100);

const SLACK: Duration = Duration::from_secs(86_400);

/// The bound on the wait for the write of one line, so that a standard error that takes no byte
/// holds no stop. A line is promised inside this second and no longer: the tool goes on without
/// a write that the bound finds unfinished, and the tool's exit ends the thread that holds it.
/// The wait cannot tell a late write from a blocked one, so a write that is only late can leave
/// no line.
const SAID: Duration = Duration::from_secs(1);

/// `READS` caps `waitid` attempts per state read.
pub(crate) const READS: usize = 32;

pub const PROBE: Duration = Duration::from_secs(10);

/// The calls a run makes for its child and its lines. The tool passes [`Kernel::REAL`], and a
/// case replaces a call to script its answers.
pub(super) struct Kernel<'a> {
    pub(super) held: &'a dyn Fn(u32) -> io::Result<Held>,
    pub(super) signal: &'a dyn Fn(libc::pid_t, libc::c_int) -> io::Result<()>,
    /// `live` returns `Ok(true)` if a single scan finds a running nonleader in the specified
    /// process group.
    pub(super) live: &'a dyn Fn(u32) -> io::Result<bool>,
    /// `pause` makes one pause of a wait, of at most the given time.
    pub(super) pause: &'a dyn Fn(Duration) -> io::Result<()>,
    /// `prepare` adds a case's hooks to a command ahead of the hook that calls `execve`. The tool
    /// adds none.
    pub(super) prepare: &'a dyn Fn(&mut Command),
    /// `start` forks the child on the calling thread and returns once the kernel has closed the
    /// child's close-on-exec descriptors inside `execve`.
    pub(super) start: fn(&mut Command) -> io::Result<Child>,
    /// `mark` makes one read of the mark pipe, which [`Mark::of`] classifies.
    pub(super) mark: &'a dyn Fn(&File) -> io::Result<usize>,
    /// `create` must create the run's end file exclusively.
    pub(super) create: fn(&Path) -> io::Result<File>,
    /// `ended` writes the status of a reaped command to its end file.
    pub(super) ended: fn(&File, ExitStatus) -> io::Result<()>,
    /// The writer thread calls `close` after `ended` returns.
    pub(super) close: fn(File) -> io::Result<()>,
    /// `now` reads the clock of [`within`].
    pub(super) now: &'a dyn Fn() -> Instant,
    pub(super) say: &'a dyn Fn(String),
}

impl Kernel<'static> {
    pub(super) const REAL: Self = Self {
        held: &read,
        signal: &signal_group,
        live: &pass,
        pause: &paused,
        prepare: &|_| {},
        start: Command::spawn,
        mark: &|mut mark| mark.read(&mut [0]),
        // `create_new` fails if the path exists. `execve` closes the child's copy of the
        // end-file descriptor.
        create: |path| File::create_new(path),
        ended: stated,
        close,
        now: &Instant::now,
        say: &say,
    };
}

fn pass(leader: u32) -> io::Result<bool> {
    live(Path::new("/proc"), std::process::id(), leader)
}

/// `read` checks the child's state without blocking and retries when `waitid` returns `EINTR`.
///
/// # Errors
///
/// `read` propagates non-`EINTR` errors and returns an error of kind `Interrupted` once
/// [`READS`] calls in a row have returned `EINTR`.
pub(crate) fn read(pid: u32) -> io::Result<Held> {
    read_of(libc::P_PID, pid)
}

/// `read_of` is [`read`] for the child that `kind` and `id` name: a process ID, or a process
/// descriptor with `P_PIDFD`, where `Held::Gone` says the descriptor names no child of this
/// process.
fn read_of(kind: libc::idtype_t, id: libc::id_t) -> io::Result<Held> {
    for _ in 0..READS {
        match process::answered(kind, id, libc::WNOHANG) {
            Err(error) if error.raw_os_error() == Some(libc::EINTR) => {}
            answer => return answer,
        }
    }
    Err(io::Error::new(
        io::ErrorKind::Interrupted,
        format!("waitid was interrupted {READS} times in a row"),
    ))
}

/// `say` writes `line` to standard error through [`said`]. A reader can count on the line within
/// [`SAID`] or not at all: where the write is still unfinished at that bound, the tool goes on
/// and can exit with the line unwritten. Every line of the tool is written so. The limit line,
/// `deadline: <command> passed <limit>; stopping it`, is such a line, so a run that stops its
/// command at the limit can leave none, and a caller reads that stop from the exit code
/// [`TIMED_OUT`], 124.
fn say(line: String) {
    said(move || {
        let _ = io::stderr().write_all(format!("{line}\n").as_bytes());
    });
}

/// `said` waits up to [`SAID`] for a worker thread to run `write`. A pause that fails ends the
/// wait.
pub(crate) fn said(write: impl FnOnce() + Send + 'static) {
    let written = thread::Builder::new().spawn(write);
    if let Ok(writer) = written {
        let _ = polled(SAID, POLL, &|| false, &paused, || {
            Ok(writer.is_finished().then_some(()))
        });
    }
}

/// `unbroken` returns the pause of a stop's waits: `kernel.pause` with its error dropped. A wait
/// whose pause fails takes its next reading at once and still ends at its bound.
fn unbroken<'a>(kernel: &'a Kernel<'_>) -> impl Fn(Duration) -> io::Result<()> + 'a {
    move |time| {
        let _ = (kernel.pause)(time);
        Ok(())
    }
}

fn signal_group(group: libc::pid_t, signal: libc::c_int) -> io::Result<()> {
    // SAFETY: `killpg` takes two integers and touches no memory of the caller.
    if unsafe { libc::killpg(group, signal) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn admitted(limit: Duration) -> bool {
    limit
        .checked_add(SLACK)
        .and_then(|padded| Instant::now().checked_add(padded))
        .is_some()
}

/// `by_signal` returns the exit code for a command that `signal` ended: 128 plus the signal's
/// number, or [`UNREAD`] if the sum falls outside `0..=255`.
pub(crate) fn by_signal(signal: i32) -> u8 {
    128_i32
        .checked_add(signal)
        .and_then(|code| u8::try_from(code).ok())
        .unwrap_or(UNREAD)
}

/// `code` returns the exit code for `status`: the command's own exit code when it lies in
/// `0..=255`, [`by_signal`] for the signal that ended the command, and [`UNREAD`] for every other
/// status.
pub(crate) fn code(status: ExitStatus) -> u8 {
    match (status.code(), status.signal()) {
        (Some(code), _) => u8::try_from(code).unwrap_or(UNREAD),
        (None, Some(signal)) => by_signal(signal),
        (None, None) => UNREAD,
    }
}

#[derive(Debug)]
enum Sent {
    /// The kernel delivered the signal to the group.
    Taken,
    /// `sent` stops before signalling when `held(pid)` returns `Held::Gone`.
    Gone,
    /// `Unread` carries the error from `held(pid)`. `sent` stops before signalling when the
    /// child-state check fails.
    Unread(io::Error),
    /// `Unsent` carries `EINVAL` when `pid` fails group-ID validation, or the error from
    /// `signal`. If `signal` returns `ESRCH` after `held(pid)` finds the group leader unreaped,
    /// `sent` returns `Sent::Unsent(error)`.
    Unsent(io::Error),
}

fn sent(kernel: &Kernel<'_>, pid: u32, signal: libc::c_int) -> Sent {
    let Some(group) = libc::pid_t::try_from(pid).ok().filter(|group| *group > 1) else {
        return Sent::Unsent(io::Error::from_raw_os_error(libc::EINVAL));
    };
    match (kernel.held)(pid) {
        Ok(Held::Gone) => return Sent::Gone,
        Ok(_) => {}
        Err(error) => return Sent::Unread(error),
    }
    match (kernel.signal)(group, signal) {
        Ok(()) => Sent::Taken,
        Err(error) => Sent::Unsent(error),
    }
}

/// What [`cleared`] did for a group whose leader it found unreaped.
#[derive(Debug)]
pub(super) enum Cleared {
    /// The group got its TERM and its KILL.
    Signalled,
    /// The group got its TERM and its KILL, and the grace ran to its bound with its last pass
    /// over the members failed. `Unread` carries that pass's error and the time elapsed since the
    /// clock reading that follows the SIGTERM.
    Unread(String, Duration),
    /// The TERM was refused and the group got its KILL without a grace.
    TermRefused(io::Error),
    /// The pre-SIGTERM check failed. A later check found the child unreaped, so `sent` sent
    /// SIGKILL to the group.
    TermUnread(io::Error),
    GraceUnread(io::Error),
    /// [`sent`] returned [`Sent::Gone`]. Another waiter reaped the child, so `cleared` stops using
    /// `pid` as its group ID.
    Gone,
}

/// `Grace` sets the deadline of the wait between a group's SIGTERM and its SIGKILL.
#[derive(Clone, Copy, Debug)]
pub(super) enum Grace {
    /// `Behind(length)` sets the deadline `length` after the post-SIGTERM clock reading.
    Behind(Duration),
    Until(Option<Instant>),
}

/// `cleared` sends the group of the unreaped child `pid` SIGTERM, waits until the child has ended
/// and a pass finds no other running member or until the deadline that `grace` sets, and sends
/// SIGKILL. The wait also ends when `early()` returns `true`. When the kernel refuses the
/// SIGTERM, or the state reading ahead of it fails and `sent` stops before signalling, `cleared`
/// skips the wait and attempts the SIGKILL.
///
/// # Errors
///
/// When `sent` returns `Sent::Gone`, `cleared` stops using `pid` as its group ID and returns
/// `Cleared::Gone`.
pub(super) fn cleared(
    kernel: &Kernel<'_>,
    pid: u32,
    grace: Grace,
    early: &dyn Fn() -> bool,
) -> io::Result<Cleared> {
    let (asked, refused) = match sent(kernel, pid, libc::SIGTERM) {
        Sent::Taken => (true, None),
        Sent::Gone => return Ok(Cleared::Gone),
        Sent::Unread(error) => (false, Some(error)),
        Sent::Unsent(error) => (true, Some(error)),
    };
    if let Some(refused) = refused {
        let term = if asked {
            "the TERM was refused"
        } else {
            "the state reading ahead of the TERM failed"
        };
        return match sent(kernel, pid, libc::SIGKILL) {
            Sent::Taken if asked => Ok(Cleared::TermRefused(refused)),
            Sent::Taken => Ok(Cleared::TermUnread(refused)),
            Sent::Gone => Ok(Cleared::Gone),
            Sent::Unread(killed) | Sent::Unsent(killed) => Err(io::Error::new(
                killed.kind(),
                format!("{term}: {refused}; the KILL was not sent: {killed}"),
            )),
        };
    }
    let termed = Instant::now();
    let cutoff = match grace {
        Grace::Behind(length) => termed.checked_add(length),
        Grace::Until(deadline) => deadline,
    };
    let mut unread = None;
    let stopped = Cell::new(early());
    let ended = || {
        stopped.set(early());
        stopped.get()
    };
    let waited = if stopped.get() {
        Ok(None)
    } else {
        polled_until(cutoff, PAUSE, &ended, &unbroken(kernel), || {
            if (kernel.held)(pid)? == Held::Running {
                unread = None;
                return Ok(None);
            }
            let pass = (kernel.live)(pid);
            unread = pass.as_ref().err().map(ToString::to_string);
            Ok(matches!(pass, Ok(false)).then_some(()))
        })
    };
    match sent(kernel, pid, libc::SIGKILL) {
        Sent::Taken => {}
        Sent::Gone => return Ok(Cleared::Gone),
        Sent::Unread(error) | Sent::Unsent(error) => return Err(error),
    }
    if let Err(error) = waited {
        return Ok(Cleared::GraceUnread(error));
    }
    Ok(unread
        .filter(|_| !stopped.get())
        .map_or(Cleared::Signalled, |error| {
            Cleared::Unread(error, termed.elapsed())
        }))
}

/// `stated` writes one line to `file`: `exit <code>` for a command that exited, or
/// `signal <number>` for a command that a signal ended.
///
/// # Errors
///
/// `stated` propagates write errors and returns `io::ErrorKind::Other` if the status supplies
/// neither an exit code nor a signal.
fn stated(mut file: &File, status: ExitStatus) -> io::Result<()> {
    let line = Line::of(status)
        .ok_or_else(|| io::Error::other("the status holds no exit code and no signal"))?;
    file.write_all(line.text().as_bytes())
}

/// A `call` that outlasts `bound` keeps its thread until it returns or the process exits. If
/// `within` times out before receiving the result, the worker drops the result on its own thread.
/// `within` takes its deadline and each reading of the time left from `kernel.now`, and reads the
/// deadline ahead of the worker's start.
///
/// # Errors
///
/// `within` returns `ErrorKind::TimedOut` when the wait for the worker's result expires.
fn within<T: Send + 'static>(
    kernel: &Kernel<'_>,
    bound: Duration,
    call: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let cutoff = (kernel.now)().checked_add(bound);
    let (handed, taken) = mpsc::sync_channel(0);
    thread::Builder::new().spawn(move || {
        let _ = handed.send(call());
    })?;
    let pause = unbroken(kernel);
    let waited = polled_on(kernel.now, cutoff, POLL, &|| false, &pause, || {
        Ok(returned(&taken))
    });
    match waited? {
        Some(Handed::Answer(answer)) => answer,
        Some(Handed::Lost) => Err(io::Error::other(
            "the thread that makes the call ended with no answer",
        )),
        None => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("the call did not return within {bound:?}"),
        )),
    }
}

/// `EndFile` owns the end file until [`EndFile::written`] or [`EndFile::closed`] moves it to a
/// worker thread.
pub(super) struct EndFile {
    file: Cell<Option<File>>,
    bound: Duration,
}

impl EndFile {
    fn created(kernel: &Kernel<'_>, bound: Duration, path: &Path) -> io::Result<Self> {
        let (create, path) = (kernel.create, path.to_owned());
        let file = within(kernel, bound, move || create(&path))?;
        Ok(Self {
            file: Cell::new(Some(file)),
            bound,
        })
    }

    /// The writer thread writes, closes and then answers, so one wait of `bound` covers both
    /// calls.
    ///
    /// # Errors
    ///
    /// `written` returns the write's error, or the close's error after a successful write. It
    /// returns `ErrorKind::TimedOut` at `bound` and `ErrorKind::Other` after an earlier call took
    /// the file.
    fn written(&self, kernel: &Kernel<'_>, status: ExitStatus) -> io::Result<()> {
        let file = (self.file.take())
            .ok_or_else(|| io::Error::other("an earlier write took the end file"))?;
        let (ended, close) = (kernel.ended, kernel.close);
        within(kernel, self.bound, move || {
            let wrote = ended(&file, status);
            let closed = close(file);
            wrote.and(closed)
        })
    }

    /// `closed` closes a file that this `EndFile` still owns, on a worker thread under `bound`.
    ///
    /// # Errors
    ///
    /// `closed` returns the close's error, and `ErrorKind::TimedOut` at `bound`.
    fn closed(&self, kernel: &Kernel<'_>) -> io::Result<()> {
        let Some(file) = self.file.take() else {
            return Ok(());
        };
        let close = kernel.close;
        within(kernel, self.bound, move || close(file))
    }
}

/// `reaped` returns an exit code only after collecting the child's status and completing any
/// requested end-file write.
fn reaped(kernel: &Kernel<'_>, end: Option<&EndFile>, child: &mut Child, name: &str) -> Option<u8> {
    let pid = child.id();
    match child.try_wait() {
        Ok(Some(status)) => match end.map_or(Ok(()), |end| end.written(kernel, status)) {
            Ok(()) => Some(code(status)),
            Err(error) => {
                (kernel.say)(format!(
                    "deadline: the end of {name} ({pid}) was not written to its end file: {error}"
                ));
                None
            }
        },
        Ok(None) => {
            (kernel.say)(format!(
                "deadline: the wait for {name} ({pid}) found it running behind its end; its exit is unknown"
            ));
            None
        }
        Err(error) => {
            (kernel.say)(format!(
                "deadline: the wait for {name} ({pid}) failed: {error}; its exit is unknown"
            ));
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clearing {
    /// `clear` attempted SIGTERM and sent SIGKILL to the group.
    Complete,
    Unread,
    /// `cleared` returned `Cleared::Gone` or an error.
    Unsent,
}

/// Time spent writing the diagnostic counts toward [`emptied`]'s [`REAP`] budget.
fn clear(
    kernel: &Kernel<'_>,
    child: &Child,
    name: &str,
    grace: Grace,
    early: &dyn Fn() -> bool,
) -> (Clearing, Instant) {
    let pid = child.id();
    let cleared = cleared(kernel, pid, grace, early);
    let killed = Instant::now();
    let (line, clearing) = match cleared {
        Ok(Cleared::Signalled) => return (Clearing::Complete, killed),
        Ok(Cleared::Unread(error, waited)) => (
            format!(
                "deadline: the group of {name} ({pid}) got its KILL {} seconds behind its TERM with its members unread: {error}",
                waited.as_secs()
            ),
            Clearing::Complete,
        ),
        Ok(Cleared::TermRefused(error)) => (
            format!(
                "deadline: the TERM to the group of {name} ({pid}) was refused: {error}; the group got its KILL"
            ),
            Clearing::Complete,
        ),
        Ok(Cleared::TermUnread(error)) => (
            format!(
                "deadline: the state of {name} ({pid}) was not read ahead of its TERM: {error}; the group got its KILL and no TERM"
            ),
            Clearing::Unread,
        ),
        Ok(Cleared::GraceUnread(error)) => (
            format!(
                "deadline: the state of {name} ({pid}) was not read inside the grace behind its TERM: {error}; the group got its KILL"
            ),
            Clearing::Unread,
        ),
        Ok(Cleared::Gone) => (
            format!(
                "deadline: the group of {name} ({pid}) was not cleared: another waiter reaped {name}"
            ),
            Clearing::Unsent,
        ),
        Err(error) => (
            format!("deadline: the group of {name} ({pid}) was not cleared: {error}"),
            Clearing::Unsent,
        ),
    };
    (kernel.say)(line);
    (clearing, killed)
}

/// [`Emptied`] distinguishes child-state failures from group-membership failures so `stopped` can
/// decide whether to call `reaped`.
#[derive(Debug, PartialEq, Eq)]
enum Emptied {
    /// The child has ended. When `members` is true, `live(pid)` also returned `Ok(false)`.
    Empty,
    /// The child has ended, and the last `live(pid)` call inside [`REAP`] returned `Ok(true)` or
    /// an error.
    Member,
    /// At [`REAP`] the child still runs, or `held(pid)` returned `Held::Gone` or an error.
    Unread,
}

/// `emptied` polls for up to [`REAP`], returning [`Emptied::Empty`] when `held(pid)` reports
/// `Held::Ended` and either `members` is false or `live(pid)` returns `Ok(false)`. A `live(pid)`
/// error keeps `emptied` polling. `emptied` writes one diagnostic line when it returns
/// [`Emptied::Member`] or [`Emptied::Unread`].
fn emptied(kernel: &Kernel<'_>, pid: u32, name: &str, members: bool, killed: Instant) -> Emptied {
    let mut member = None;
    let bound = killed.checked_add(REAP);
    let waited = polled_until(bound, PAUSE, &|| false, &unbroken(kernel), || {
        member = None;
        let held = (kernel.held)(pid)?;
        if members && matches!(held, Held::Ended(_)) {
            member = match (kernel.live)(pid) {
                Ok(false) => None,
                Ok(true) => Some(None),
                Err(error) => Some(Some(error.to_string())),
            };
        }
        Ok(Some(held).filter(|held| *held != Held::Running && member.is_none()))
    });
    let behind = if members {
        "its KILL"
    } else {
        "the clearing that sent no KILL"
    };
    let behind = format!("{} seconds behind {behind}", REAP.as_secs());
    let (line, read) = match (waited, member) {
        (Ok(Some(Held::Ended(_))), _) => return Emptied::Empty,
        (Ok(Some(_)), _) => (
            format!("deadline: another waiter reaped {name} ({pid})"),
            Emptied::Unread,
        ),
        (Ok(None), Some(None)) => (
            format!("deadline: a member of the group of {name} ({pid}) runs {behind}"),
            Emptied::Member,
        ),
        (Ok(None), Some(Some(error))) => (
            format!(
                "deadline: the members of the group of {name} ({pid}) stay unread {behind}: {error}"
            ),
            Emptied::Member,
        ),
        (Ok(None), None) => (
            format!("deadline: {name} ({pid}) stays unreaped {behind}"),
            Emptied::Unread,
        ),
        (Err(error), _) => (
            format!("deadline: the state of {name} ({pid}) cannot be read: {error}"),
            Emptied::Unread,
        ),
    };
    (kernel.say)(line);
    read
}

/// `stopped` clears the group of `child`, waits behind the KILL as [`emptied`] states and reaps
/// `child` where that wait read its end. It returns whether the clearing was
/// [`Clearing::Complete`], the wait read no running member and the reap gave the child's status.
pub(super) fn stopped(
    kernel: &Kernel<'_>,
    end: Option<&EndFile>,
    child: &mut Child,
    name: &str,
) -> bool {
    halted(kernel, end, child, name, Grace::Behind(GRACE), &|| false)
}

/// `halted` is [`stopped`] with `early` as the end of the grace between the TERM and the KILL.
fn halted(
    kernel: &Kernel<'_>,
    end: Option<&EndFile>,
    child: &mut Child,
    name: &str,
    grace: Grace,
    early: &dyn Fn() -> bool,
) -> bool {
    let (clearing, killed) = clear(kernel, child, name, grace, early);
    let members = clearing != Clearing::Unsent;
    match emptied(kernel, child.id(), name, members, killed) {
        Emptied::Unread => false,
        read => {
            let reaped = reaped(kernel, end, child, name).is_some();
            reaped && clearing == Clearing::Complete && read == Emptied::Empty
        }
    }
}

/// `probed` forks a child that exits at once and reads its state through `kernel.held` for up to
/// `patience`. `Held::Ended` confirms that `kernel.held` recognizes an exited child of this process
/// while the child is still unreaped. `probed` then reaps the child within `patience`, whatever
/// the reading answered, and a pause of that reap that fails is followed by the next attempt at
/// once.
///
/// # Errors
///
/// `probed` returns `Err` if `fork` or `kernel.held` fails, `kernel.held` reports `Held::Gone`,
/// the child still reads as `Held::Running` at `patience`, a pause between two readings fails, or
/// the reap fails or exceeds `patience`.
fn probed(kernel: &Kernel<'_>, patience: Duration) -> Result<(), String> {
    // SAFETY: After `fork`, the child calls only `_exit`, which satisfies the async-signal-safety
    // requirement for a multithreaded parent.
    let forked = unsafe { libc::fork() };
    if forked == 0 {
        // SAFETY: `_exit` is async-signal-safe and terminates the child immediately.
        unsafe { libc::_exit(0) }
    }
    if forked < 0 {
        let error = io::Error::last_os_error();
        return Err(format!(
            "the probe of the state reading cannot fork: {error}"
        ));
    }
    let child = forked.unsigned_abs();
    let read = polled(patience, POLL, &|| false, kernel.pause, || {
        Ok(Some((kernel.held)(child)?).filter(|held| *held != Held::Running))
    });
    let answered = match read {
        Ok(Some(Held::Ended(_))) => Ok(()),
        Ok(Some(_)) => Err(
            "the state reading answered that an unreaped child of this process is gone".to_owned(),
        ),
        Ok(None) => Err(format!(
            "the state reading shows a child that exited as running {patience:?} on"
        )),
        Err(error) => Err(format!(
            "the kernel refused the state reading of a child: {error}"
        )),
    };
    let reaped = polled(patience, POLL, &|| false, &unbroken(kernel), || {
        // SAFETY: a null status pointer makes `waitpid` store nothing, and `forked` is the ID of
        // a child that this process forked and has not reaped.
        match unsafe { libc::waitpid(forked, std::ptr::null_mut(), libc::WNOHANG) } {
            0 => Ok(None),
            -1 => match io::Error::last_os_error() {
                error if error.kind() == io::ErrorKind::Interrupted => Ok(None),
                error => Err(error),
            },
            _ => Ok(Some(())),
        }
    });
    let unreaped = match reaped {
        Ok(Some(())) => return answered,
        Ok(None) => format!("the probe's child stays unreaped {patience:?} behind its exit"),
        Err(error) => format!("the wait for the probe's child failed: {error}"),
    };
    Err(match answered {
        Ok(()) => unreaped,
        Err(refusal) => format!("{refusal}; {unreaped}"),
    })
}

/// How the wait for a command ended.
#[derive(Debug)]
pub(super) enum End {
    Exited,
    Gone,
    Signal(i32),
    Limit,
    Unread(io::Error),
}

/// `Ok(None)` means the deadline or a recorded signal ended the wait. Read errors take precedence
/// over a child reaped by another waiter. For a running or exited child, the signal that
/// `recorded` returns takes precedence. With no signal after an expired deadline, `last` takes a
/// second reading after the wait's final `step`. If the child exits between the two readings, it
/// returns its own status, and a running one is past its limit.
/// A signal recorded during `last` takes precedence over the child's exit status or timeout.
pub(super) fn settled(
    recorded: &dyn Fn() -> Option<i32>,
    waited: io::Result<Option<Held>>,
    last: impl FnOnce() -> io::Result<Held>,
) -> End {
    let read = match waited {
        Err(error) => return End::Unread(error),
        Ok(Some(read)) => read,
        Ok(None) if recorded().is_some() => Held::Running,
        Ok(None) => match last() {
            Ok(read) => read,
            Err(error) => return End::Unread(error),
        },
    };
    match (read, recorded()) {
        (Held::Gone, _) => End::Gone,
        (_, Some(signal)) => End::Signal(signal),
        (Held::Ended(_), None) => End::Exited,
        (Held::Running, None) => End::Limit,
    }
}

pub(super) struct Request<'a> {
    pub(super) drain: bool,
    /// `Some(path)` requests an end file at `path`.
    pub(super) end: Option<&'a Path>,
    pub(super) stated: Duration,
    /// The bound on the launch; [`LAUNCH`] for the tool.
    pub(super) launch: Duration,
    pub(super) limit: Duration,
    pub(super) shown: String,
    pub(super) program: &'a OsString,
    pub(super) arguments: &'a [OsString],
}

/// `piped` opens a pipe with `pipe2` and returns its read and write ends, both nonblocking and
/// close-on-exec.
///
/// # Errors
///
/// `piped` returns the OS error of a failed `pipe2`, `ErrorKind::InvalidData` where `pipe2`
/// returns 0 and leaves fewer than two distinct descriptors, and each error of [`flagged`].
fn piped() -> io::Result<(File, OwnedFd)> {
    let mut ends = [-1; 2];
    // SAFETY: `pipe2` writes two descriptors into `ends`, which lives through the call.
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if ends[0] < 0 || ends[1] < 0 || ends[0] == ends[1] {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "pipe2 returned 0 and gave no two descriptors",
        ));
    }
    // SAFETY: `pipe2` returned 0 and stored two distinct nonnegative descriptors, which this
    // function now owns.
    let (read, write) = unsafe { (File::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    flagged(read, write)
}

enum Query {
    Status,
    Descriptor,
}

/// `flags` reads the flag word of `descriptor` that `query` names, `F_GETFL` or `F_GETFD`.
///
/// # Errors
///
/// `flags` returns the OS error of a failed `fcntl`.
fn flags(descriptor: libc::c_int, query: Query) -> io::Result<libc::c_int> {
    let query = match query {
        Query::Status => libc::F_GETFL,
        Query::Descriptor => libc::F_GETFD,
    };
    let unused_operand: libc::c_long = 0;
    // SAFETY: `fcntl` with `F_GETFL` or `F_GETFD` needs only the descriptor number and the
    // query, passed by value.
    match unsafe { libc::fcntl(descriptor, query, unused_operand) } {
        -1 => Err(io::Error::last_os_error()),
        flags => Ok(flags),
    }
}

/// `flagged` returns `read` and `write` where both are nonblocking and close-on-exec.
///
/// # Errors
///
/// `flagged` returns the OS error of a failed flag query and `ErrorKind::InvalidData` where an
/// end lacks `O_NONBLOCK` or `FD_CLOEXEC`. Both ends close on each error.
fn flagged(read: File, write: OwnedFd) -> io::Result<(File, OwnedFd)> {
    for end in [read.as_raw_fd(), write.as_raw_fd()] {
        let nonblocking = flags(end, Query::Status)? & libc::O_NONBLOCK != 0;
        let closing = flags(end, Query::Descriptor)? & libc::FD_CLOEXEC != 0;
        if !nonblocking || !closing {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "pipe2 returned 0 and left an end that blocks or stays open across execve",
            ));
        }
    }
    Ok((read, write))
}

/// `reporting` adds to `command` a hook that writes the child's process ID to a pipe, and returns
/// the pipe's read end, which reads without blocking. The caller registers the hook behind the
/// one that calls `setsid`, so a reported ID leads its own process group. Both ends close at an
/// `execve`.
pub(crate) fn reporting(command: &mut Command) -> io::Result<File> {
    let (read, write) = piped()?;
    // SAFETY: the hook runs in the forked child before `execve` and calls `getpid` and `write`,
    // which are async-signal-safe; it allocates nothing and its error holds a raw code alone.
    // The closure owns the pipe's write end.
    unsafe {
        command.pre_exec(move || {
            let id = libc::getpid().to_ne_bytes();
            let wrote = libc::write(write.as_raw_fd(), id.as_ptr().cast(), id.len());
            if usize::try_from(wrote) == Ok(id.len()) {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(libc::EIO))
            }
        });
    }
    Ok(read)
}

fn opened(id: u32) -> Option<OwnedFd> {
    let id = libc::c_long::from(libc::pid_t::try_from(id).ok()?);
    let unset: libc::c_long = 0;
    // SAFETY: `pidfd_open` takes a process ID and a flag word by value. The arguments are six
    // long words for musl's `syscall`; the kernel reads the first two.
    let opened =
        unsafe { libc::syscall(libc::SYS_pidfd_open, id, unset, unset, unset, unset, unset) };
    // A returned 0 may refer to an existing descriptor, so the tool leaves it open.
    let number = libc::c_int::try_from(opened)
        .ok()
        .filter(|number| *number > 0)?;
    // SAFETY: `pidfd_open` returned `number`, a positive descriptor that this function now owns.
    Some(unsafe { OwnedFd::from_raw_fd(number) })
}

/// `id` retains the reported ID for retry when `pidfd_open` or `waitid` fails.
pub(crate) fn pinned(mut report: &File, id: &mut Option<u32>) -> Option<OwnedFd> {
    if id.is_none() {
        let mut bytes = [0; size_of::<libc::pid_t>()];
        if report.read(&mut bytes).ok()? != bytes.len() {
            return None;
        }
        *id = Some(u32::try_from(libc::pid_t::from_ne_bytes(bytes)).ok()?);
    }
    let descriptor = opened((*id)?)?;
    let through = libc::id_t::try_from(descriptor.as_raw_fd()).ok()?;
    match read_of(libc::P_PIDFD, through) {
        Ok(Held::Running | Held::Ended(_)) => Some(descriptor),
        Ok(Held::Gone) | Err(_) => None,
    }
}

/// How the launch of a command ended.
enum Launch {
    /// The start returned inside the bound. The sender holds the thread that forked the child:
    /// the thread ends when the sender drops.
    Started(Child, Sender<()>),
    /// The command did not start.
    Failed(io::Error),
    /// A recorded signal, the bound or a failed pause cut the launch. The value is the tool's
    /// exit code.
    Cut(u8),
}

/// `Handed` distinguishes a worker's answer from channel disconnection before delivery.
enum Handed<T> {
    Answer(io::Result<T>),
    Lost,
}

fn returned<T>(taken: &Receiver<io::Result<T>>) -> Option<Handed<T>> {
    match taken.try_recv() {
        Ok(answer) => Some(Handed::Answer(answer)),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Handed::Lost),
    }
}

/// `Mark` classifies the pipe's writer state from one read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    /// The read would block: a writer holds the pipe open.
    Held,
    /// The read met the end of the pipe: every writer has closed.
    Ended,
    /// A byte or an unexpected read error leaves the child's start state indeterminate.
    Unread,
}

impl Mark {
    /// `Ok(0)` alone reads as [`Mark::Ended`], and `WouldBlock` alone as [`Mark::Held`].
    pub(super) fn of(read: &io::Result<usize>) -> Self {
        match read {
            Ok(0) => Self::Ended,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Self::Held,
            _ => Self::Unread,
        }
    }
}

/// `Pending` records whether the mark reached EOF or a SIGKILL succeeded while child startup was
/// pending.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    Unsettled,
    Passed,
    Killed,
}

/// `group_killed_through` sends SIGKILL to the process group that the process of `descriptor`
/// leads, with the flag `PIDFD_SIGNAL_PROCESS_GROUP` of Linux 6.9.
///
/// # Errors
///
/// The `pidfd_send_signal` error, which is `EINVAL` on a kernel that lacks the flag.
fn group_killed_through(descriptor: &OwnedFd) -> io::Result<()> {
    // SAFETY: `pidfd_send_signal` takes the descriptor, the signal and the flag word by value and
    // a zero word for the null `siginfo_t` pointer. `descriptor` stays open across the call. The
    // arguments are six long words for musl's `syscall`; the kernel reads the first four.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            libc::c_long::from(descriptor.as_raw_fd()),
            libc::c_long::from(libc::SIGKILL),
            0 as libc::c_long,
            libc::PIDFD_SIGNAL_PROCESS_GROUP as libc::c_long,
            0 as libc::c_long,
            0 as libc::c_long,
        )
    };
    if sent == 0 {
        return Ok(());
    }
    Err(io::Error::last_os_error())
}

/// `launched` starts the request's command on a thread of its own and waits for the start's
/// return up to `request.launch` or a signal recorded in `interrupt`. The start returns once the
/// kernel has closed the child's close-on-exec descriptors inside `execve`, so a child that stalls
/// ahead of that point holds that thread alone. The thread
/// lives until the sender of [`Launch::Started`] drops: the kernel sends a child the parent-death
/// signal it requested when the thread that forked it ends, and that thread ends behind the
/// child's reap. The thread blocks SIGINT, SIGTERM and SIGHUP, so a signal to the tool runs its
/// handler on the thread that waits for the command, ahead of that thread's next reading.
///
/// A cut launch measures both the start-return deadline and the group grace deadline from
/// `began`, the clock reading that precedes the `say` call for the cut. The start-return
/// deadline is `began` plus [`REAP`]. The child inherits `mark`'s
/// close-on-exec writer at fork. The tool drops its copy after receiving the child's report.
/// [`Mark::Ended`] then means that the child called `execve` or ended. A copy of the writer in
/// another process keeps the read at [`Mark::Held`]. On [`Mark::Held`], polling attempts SIGKILL
/// through the process descriptor when one is available and stops retrying on success. A
/// successful attempt makes [`halted`] clear the group immediately when the start returns the
/// child. With no successful attempt, [`halted`] ends the group's grace at `began` plus
/// [`GRACE`]. If the start is still pending at the start-return deadline,
/// the tool attempts SIGKILL for the child's group through the descriptor. If that attempt fails
/// and no earlier attempt succeeded, it attempts SIGKILL for the child alone.
/// When the starter thread's channel closes ahead of an answer, the tool makes the same SIGKILL
/// attempts at once and returns [`UNREAD`].
///
/// Invariant: before [`REAP`], polling attempts SIGKILL only after reading [`Mark::Held`].
fn launched(
    request: &Request<'_>,
    kernel: &Kernel<'_>,
    interrupt: &Interrupt,
    end: Option<&EndFile>,
    name: &str,
) -> Launch {
    let mut command = Command::new(request.program);
    command.args(request.arguments);
    process::session(&mut command);
    let report = match reporting(&mut command) {
        Ok(report) => report,
        Err(error) => return Launch::Failed(error),
    };
    let (mark, mut kept) = match piped() {
        Ok((mark, kept)) => (mark, Some(kept)),
        Err(error) => return Launch::Failed(error),
    };
    (kernel.prepare)(&mut command);
    if let Err(error) = process::exec_last(&mut command, Environment::Inherited) {
        return Launch::Failed(error);
    }
    let (handed, taken) = mpsc::channel();
    let (alive, ended) = mpsc::channel::<()>();
    let handled = process::handled_set();
    let start = kernel.start;
    let starter = thread::Builder::new().spawn(move || {
        // The thread blocks the signals the tool records, so the kernel delivers each to the
        // thread that waits for the command; the child's first hook unblocks them.
        let blocked = process::mask(libc::SIG_BLOCK, &handled);
        let _ = handed.send(blocked.and_then(|()| start(&mut command)));
        let _ = ended.recv();
    });
    if let Err(error) = starter {
        return Launch::Failed(error);
    }
    let (mut id, mut pin) = (None, None);
    let cut_by = Cell::new(None);
    let interrupted = || {
        cut_by.set(interrupt.recorded());
        cut_by.get().is_some()
    };
    let waited = polled(request.launch, POLL, &interrupted, kernel.pause, || {
        pin = pin.take().or_else(|| pinned(&report, &mut id));
        Ok(returned(&taken))
    });
    let signal = cut_by.get();
    let line = match waited {
        Ok(Some(Handed::Answer(Ok(child)))) => return Launch::Started(child, alive),
        Ok(Some(Handed::Answer(Err(error)))) => return Launch::Failed(error),
        Ok(Some(Handed::Lost)) => None,
        Ok(None) if signal.is_some() => None,
        Ok(None) => Some(format!(
            "deadline: the start of {name} passed its {:?}; stopping it",
            request.launch
        )),
        Err(error) => Some(format!(
            "deadline: the start of {name} cannot be awaited: {error}; stopping it"
        )),
    };
    let bound = line.is_some();
    let began = Instant::now();
    if let Some(line) = line {
        (kernel.say)(line);
    }
    let mut stop = Pending::Unsettled;
    let reap = began.checked_add(REAP);
    let handed_back = polled_until(reap, POLL, &|| false, &unbroken(kernel), || {
        pin = pin.take().or_else(|| pinned(&report, &mut id));
        // The child's report confirms that it inherited the writer at fork, so the tool can drop
        // `kept`.
        if id.is_some() {
            kept = None;
        }
        if stop == Pending::Unsettled && kept.is_none() {
            match Mark::of(&(kernel.mark)(&mark)) {
                Mark::Ended => stop = Pending::Passed,
                Mark::Held => {
                    let killed = |child| process::killed_through(child).is_ok();
                    if pin.as_ref().is_some_and(killed) {
                        stop = Pending::Killed;
                    }
                }
                Mark::Unread => {}
            }
        }
        Ok(returned(&taken))
    });
    let ended = match handed_back {
        Ok(Some(Handed::Answer(Ok(mut child)))) => {
            let early = || stop == Pending::Killed;
            let grace = Grace::Until(began.checked_add(GRACE));
            halted(kernel, end, &mut child, name, grace, &early)
        }
        Ok(Some(Handed::Answer(Err(_)))) => true,
        out => {
            pin = pin.take().or_else(|| pinned(&report, &mut id));
            if let Some(child) = pin.as_ref() {
                let grouped = group_killed_through(child);
                if grouped.is_err() && stop != Pending::Killed {
                    let _ = process::killed_through(child);
                }
            }
            (kernel.say)(if matches!(out, Ok(Some(Handed::Lost))) {
                format!(
                    "deadline: the thread that starts {name} ended with no answer; {name} may run"
                )
            } else {
                format!(
                    "deadline: the start of {name} did not return {} seconds behind its stop; {name} may run",
                    REAP.as_secs()
                )
            });
            return Launch::Cut(UNREAD);
        }
    };
    Launch::Cut(match signal {
        Some(signal) if ended && !bound => by_signal(signal),
        _ => UNREAD,
    })
}

/// When `request.end` is `Some(file)`, `supervised` creates `file` before calling [`ran`] and
/// calls [`EndFile::closed`] after [`ran`] returns to close any file `end` still owns. It returns
/// [`UNREAD`] without calling [`ran`] if [`EndFile::created`] returns `Err`, and [`UNREAD`] in
/// place of the code [`ran`] returned if [`EndFile::closed`] returns `Err`.
pub(super) fn supervised(request: &Request<'_>, kernel: &Kernel<'_>, interrupt: &Interrupt) -> u8 {
    let name = request.program.to_string_lossy();
    let Some(file) = request.end else {
        return ran(request, kernel, interrupt, None, &name);
    };
    let end = match EndFile::created(kernel, request.stated, file) {
        Ok(end) => end,
        Err(error) => {
            (kernel.say)(format!(
                "deadline: the end file {} of {name} was not created: {error}; {name} is not started",
                file.to_string_lossy()
            ));
            return UNREAD;
        }
    };
    let code = ran(request, kernel, interrupt, Some(&end), &name);
    match end.closed(kernel) {
        Ok(()) => code,
        Err(error) => {
            (kernel.say)(format!(
                "deadline: the end file {} of {name} was not closed: {error}",
                file.to_string_lossy()
            ));
            UNREAD
        }
    }
}

/// `ran` starts the request's command in a session of its own, waits for its end up to the
/// limit or a signal recorded in `interrupt`, clears its group where [`settled`] says so, reaps it
/// and returns the tool's exit code. The caller has installed the handlers that record into
/// `interrupt` and is the command's only waiter.
fn ran(
    request: &Request<'_>,
    kernel: &Kernel<'_>,
    interrupt: &Interrupt,
    end: Option<&EndFile>,
    name: &str,
) -> u8 {
    if let Err(reason) = probed(kernel, PROBE) {
        (kernel.say)(format!("deadline: {reason}; {name} is not started"));
        return UNREAD;
    }
    if let Some(signal) = interrupt.recorded() {
        return by_signal(signal);
    }
    let (mut child, _alive) = match launched(request, kernel, interrupt, end, name) {
        Launch::Started(child, alive) => (child, alive),
        Launch::Failed(error) => {
            (kernel.say)(format!("deadline: {name} is not started: {error}"));
            return if error.kind() == io::ErrorKind::NotFound {
                127
            } else {
                126
            };
        }
        Launch::Cut(code) => return code,
    };
    let pid = child.id();
    let interrupted = || interrupt.recorded().is_some();
    let waited = polled(request.limit, POLL, &interrupted, kernel.pause, || {
        Ok(Some((kernel.held)(pid)?).filter(|held| *held != Held::Running))
    });
    match settled(&|| interrupt.recorded(), waited, || (kernel.held)(pid)) {
        End::Exited => {
            let cleared = !request.drain || {
                let (clearing, killed) =
                    clear(kernel, &child, name, Grace::Behind(GRACE), &interrupted);
                let emptied = clearing != Clearing::Unsent
                    && emptied(kernel, pid, name, true, killed) == Emptied::Empty;
                emptied && clearing == Clearing::Complete
            };
            let code = reaped(kernel, end, &mut child, name);
            code.filter(|_| cleared).unwrap_or(UNREAD)
        }
        End::Gone => {
            (kernel.say)(format!(
                "deadline: another waiter reaped {name} ({pid}); its exit is unknown"
            ));
            UNREAD
        }
        End::Signal(signal) => {
            if stopped(kernel, end, &mut child, name) {
                by_signal(signal)
            } else {
                UNREAD
            }
        }
        End::Limit => {
            (kernel.say)(format!(
                "deadline: {name} passed {}; stopping it",
                request.shown
            ));
            if stopped(kernel, end, &mut child, name) {
                TIMED_OUT
            } else {
                UNREAD
            }
        }
        End::Unread(error) => {
            (kernel.say)(format!(
                "deadline: the state of {name} ({pid}) cannot be read: {error}; stopping it"
            ));
            stopped(kernel, end, &mut child, name);
            UNREAD
        }
    }
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let kernel = Kernel::REAL;
    // A write to standard error past the soft file size limit then returns `EFBIG`, where the
    // default action of SIGXFSZ would end the tool ahead of its stop of the command.
    if let Err(error) = process::ignore_file_size_signal() {
        let _ = crate::stream::block_file_size_signal();
        (kernel.say)(format!(
            "deadline: SIGXFSZ was not ignored: {error}; no command is started"
        ));
        return UNREAD;
    }
    let (drain, rest) = match args.split_first() {
        Some((first, rest)) if first == "--drain" => (true, rest),
        _ => (false, args),
    };
    let (end, rest) = match rest {
        [first, file, rest @ ..] if first == "--end" => (Some(file), rest),
        _ => (None, rest),
    };
    let [text, program, arguments @ ..] = rest else {
        (kernel.say)(format!("deadline: {USAGE}"));
        return UNREAD;
    };
    let (name, shown) = (program.to_string_lossy(), text.to_string_lossy());
    let refused = |reason: &str| {
        (kernel.say)(format!("deadline: {reason}; {name} is not started"));
        UNREAD
    };
    let Some(limit) = text
        .to_str()
        .and_then(limit)
        .filter(|limit| admitted(*limit))
    else {
        return refused(&format!(
            "the limit {shown} of {name} is no count of seconds, minutes, hours or days"
        ));
    };
    if let Err(error) = process::install_handlers() {
        return refused(&format!("the signal handlers were not installed: {error}"));
    }
    if let Err(sentence) = process::refuse_ignored_sigchld() {
        return refused(&sentence);
    }
    let request = Request {
        drain,
        end: end.map(Path::new),
        stated: STATED,
        launch: LAUNCH,
        limit,
        shown: shown.into_owned(),
        program,
        arguments,
    };
    supervised(&request, &kernel, &INTERRUPT)
}

#[cfg(test)]
#[path = "supervise_tests.rs"]
mod tests;
