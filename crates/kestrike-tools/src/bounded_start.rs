//! [`start`] runs a program in a session of its own, with its standard input on the null device and
//! each output stream on a pipe to this process, under a limit on the monotonic clock, a bound on
//! standard output and a bound of one line on standard error, and returns at the first [`Ended`]
//! condition. [`report`] writes the outcome to this process's streams.
//!
//! [`start`] holds the leader's `Child` unreaped, as its only waiter, from the spawn to the reap
//! that [`process::stop_group`] makes, so the leader's id names its process group whenever the stop
//! signals it. Every end behind a spawn goes through that stop, unless the wait found the leader
//! reaped: SIGTERM and then SIGKILL to the group in immediate succession, and a reap bounded by
//! [`REAP`]. The stop reaches the group members that this process may signal. A descendant that
//! moved to a group or a session of its own, or that took other credentials as a set-user-ID
//! program does, can survive the group stop; reaping the leader confirms only the leader's exit.
//!
//! A reader thread for each stream reads the tool's pipe. A read of a pipe waits for the pipe's
//! lock, which a writer holds while the kernel copies into the pipe, as across a `splice` from an
//! empty socket; a poll of a pipe returns while a writer holds that lock. The calling thread polls
//! the pipes, the requester and the readers' wake socket, reads the clock and the signal record, and
//! starts the stop while a reader waits inside the kernel.
//!
//! After the leader exits, [`start`] returns the held-stream end for a stream when its pipe reports
//! a writer in place of `POLLHUP`, when a read of it returns `WouldBlock`, or when it gives a byte
//! past the count it held at its reader's first poll behind the exit. The count bounds the reads
//! behind the exit, and the read that returns `WouldBlock` or a byte past the count detects a
//! writer that reopened the pipe.

use std::cell::RefCell;
use std::collections::TryReserveError;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::json::Integer;
use crate::process::{self, Environment, GroupStop, GroupStopped, Held, Interrupt, Leader, POLL};
use crate::stream::Unbuffered;

/// The exit of every end other than a clean one.
pub const REFUSED: u8 = 125;

/// The opening of the supervisor's line, which tells its exit 125 from a tool's own unless the
/// tool's own line opens with it.
pub const PREFIX: &str = "bounded-start: ";

/// The most bytes of the one line a clean end passes on from standard error, and of the
/// supervisor's own line, each counted with its line feed. A line of this length fits the buffer
/// of a pipe, so the write of it returns while the requester still reads standard output.
pub const LINE: usize = 4096;

/// The longest wait for the leader's reap behind the group's SIGKILL.
pub const REAP: Duration = Duration::from_secs(10);

/// The longest wait behind the leader's exit for the readers to report the end of both streams
/// while each open pipe reports `POLLHUP`. The wait counts from the reading that found the exit.
pub const DRAIN: Duration = Duration::from_secs(10);

/// The longest wait for the readers' threads to end once the start has ended. A reader inside a
/// read that the kernel holds ends when a writer releases the pipe's lock, as at that writer's end.
pub const JOIN: Duration = Duration::from_secs(10);

const CHUNK: usize = 64 * 1024;

/// The most reads of one pipe in one watch of its reader. The reads of one watch take up to 2 MiB
/// of a pipe, above the 1 MiB that Linux lets an unprivileged process set as a pipe's capacity.
const TRIES: usize = 32;

/// The longest sleep of the wait between two reads of the leader.
const SLEEP: Duration = Duration::from_millis(1);

const WINDOW: Duration = POLL.saturating_sub(SLEEP);

const NAMES: [&str; 2] = ["standard output", "standard error"];

const ELSEWHERE: &str = "another waiter reaped the leader";

#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// The leader exited by itself, both streams reached their end inside their bounds, and the
    /// stop reaped the leader. An end that a reading of the wait sees complete is clean whatever
    /// the clock reads then, the reading at the limit included.
    Clean {
        code: u8,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    /// A refusal ahead of the spawn, or a spawn that failed: no process of the start is left.
    Refused(String),
    /// Every other end behind a spawn. Where the stop failed, the leader stayed unreaped or
    /// another waiter reaped it, the reason says that the session may still run.
    Stopped(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    seconds: u64,
    bytes: u64,
}

impl Bounds {
    /// `new` takes the limit in whole seconds and the most bytes of standard output.
    ///
    /// # Errors
    ///
    /// `new` returns an error when `seconds <= 0`, `seconds > u64::MAX`, `bytes < 0` or
    /// `bytes >= isize::MAX`, the length one past which the captured output cannot hold.
    pub fn new(seconds: &Integer, bytes: &Integer) -> Result<Self, String> {
        let limit = match counted(seconds) {
            Some(Some(0)) | None => {
                return Err(format!("--seconds is not above zero: {seconds}"));
            }
            Some(None) => return Err(past_the_clock(seconds)),
            Some(Some(limit)) => limit,
        };
        let held = |count: &u64| *count < isize::MAX.unsigned_abs() as u64;
        match counted(bytes) {
            None => Err(format!("--bytes is below zero: {bytes}")),
            Some(count) => match count.filter(held) {
                Some(count) => Ok(Self {
                    seconds: limit,
                    bytes: count,
                }),
                None => Err(format!("--bytes is more than a capture holds: {bytes}")),
            },
        }
    }
}

fn past_the_clock(seconds: &dyn std::fmt::Display) -> String {
    format!("--seconds lies past the range of the monotonic clock: {seconds}")
}

/// `counted` is `None` for a negative value, `Some(None)` for one past `u64`.
fn counted(value: &Integer) -> Option<Option<u64>> {
    let text = value.to_string();
    (!text.starts_with('-')).then(|| text.parse().ok())
}

/// A `Cut` records why the capture stopped ahead of both streams' end.
#[derive(Debug)]
enum Cut {
    Output,
    Lines,
    Long,
    Requester,
    Read(io::Error),
    Poll(io::Error),
    Wake(io::Error),
}

impl Cut {
    fn reason(&self, bytes: u64) -> String {
        match self {
            Self::Output => format!("standard output passed {bytes} bytes"),
            Self::Lines => "standard error held more than one line".to_owned(),
            Self::Long => format!("standard error held a line of more than {LINE} bytes"),
            Self::Requester => {
                "the requester's end of standard input closed or sent a byte".to_owned()
            }
            Self::Read(error) => format!("a read of the tool's output failed: {error}"),
            Self::Poll(error) => {
                format!("a poll of the tool's output or of standard input failed: {error}")
            }
            Self::Wake(error) => format!("a read of the readers' wake socket failed: {error}"),
        }
    }
}

/// `start` runs `program` with `args` in its own session under `bounds`, while `requester` stays
/// open and sends nothing and `interrupt` records no signal. The child keeps this process's
/// environment, working directory and resource limits.
///
/// Before spawning, `start` refuses an ignored SIGCHLD, a limit that the monotonic clock cannot add
/// to its reading, an error that [`stoppable`] returns, a capture that cannot be reserved, a
/// command that cannot be prepared, and then, in [`spawned`] directly ahead of the spawn, a
/// `requester` that polls readable, as at its end or on the null device, and a signal that
/// `interrupt` records. That last look bounds the refusal with no start: a close of `requester` or
/// a signal behind it stops the tool at the wait's first turn. Where the spawn returns after the
/// cutoff, the wait observes the expired cutoff before checking `requester`, and the reason names
/// the limit, or a signal, which the end reads from `interrupt`. `start` measures the limit from the
/// monotonic clock reading after the SIGCHLD check and before the capture's reservation.
/// [`process::leader_left_by`] waits for the leader until the cutoff and waits at most [`POLL`]
/// between two checks of the leader; between leader checks, the wait takes the readers' findings,
/// polls `requester` for readiness, and checks `interrupt` for a recorded signal.
///
/// After the spawn, `start` starts one reader thread for each stream with SIGINT, SIGTERM and
/// SIGHUP blocked in it, so the handlers of the three run on the other threads. The readers alone
/// read the tool's pipes. The calling thread checks the cutoff and starts the stop while a writer
/// that holds a pipe's lock keeps a reader inside the kernel, and the stop proceeds independently
/// of the readers. After the stop, `start` joins each reader that finishes within [`JOIN`]. A
/// reader that waits in `poll` wakes at the hangup of the wake socket; a reader inside the kernel
/// returns when the writer releases the pipe's lock, as at that writer's end. A reader that is
/// unfinished [`JOIN`] after the stop stays detached, and the end is [`Ended::Stopped`] with a
/// reason that names it. After the leader exits, the wait for both streams' end runs outside the
/// limit and lasts at most [`DRAIN`].
///
/// Until `start` returns, only the calling thread may start a child of the process: a fork holds a
/// copy of the pipes' write ends until its `exec`, and the capture reads a pipe with a writer after
/// the leader exits as held by a process the leader started. `start` must remain the only waiter
/// eligible to reap the leader and the probe's child; other waiters must select specific children.
/// SIGCHLD keeps the default action or a handler, with `SA_NOCLDWAIT` clear. The caller must feed
/// `interrupt` through handlers installed ahead of the call. The group stop ends only the members
/// this process may signal, so the caller must choose a program that retains its credentials.
pub fn start(
    program: &Path,
    args: &[OsString],
    bounds: Bounds,
    requester: BorrowedFd<'_>,
    interrupt: &Interrupt,
) -> Ended {
    if let Err(reason) = process::refuse_ignored_sigchld() {
        return Ended::Refused(reason);
    }
    let limit = Duration::from_secs(bounds.seconds);
    let Some(cutoff) = Instant::now().checked_add(limit) else {
        return Ended::Refused(past_the_clock(&bounds.seconds));
    };
    if let Err(reason) = stoppable() {
        return Ended::Refused(reason);
    }
    let mut capture = match Capture::reserved(bounds.bytes, requester) {
        Ok(capture) => capture,
        Err(error) => {
            return Ended::Refused(format!("the capture cannot be reserved: {error}"));
        }
    };
    let looked = || {
        capture.watch();
        match capture.cut.take() {
            None => {}
            Some(Cut::Requester) => {
                return Err("standard input is at its end or holds a byte".to_owned());
            }
            Some(cut) => return Err(cut.reason(bounds.bytes)),
        }
        interrupt
            .recorded()
            .map_or(Ok(()), |signal| Err(taken(signal)))
    };
    match spawned(program, args, looked) {
        Ok(mut child) => supervised(&mut child, capture, bounds, cutoff, interrupt),
        Err(Unspawned::Looked(reason)) => Ended::Refused(reason),
        Err(Unspawned::Failed(error)) => {
            let floor = match error.raw_os_error() {
                Some(libc::ENOSYS | libc::EINVAL | libc::EPERM) => {
                    "; the start marks descriptors close-on-exec through close_range, which \
                     Linux has from 5.11"
                }
                _ => "",
            };
            Ended::Refused(format!("the start failed: {error}{floor}"))
        }
    }
}

/// `stoppable` decides ahead of the spawn whether [`process::stop_group`] can identify a leader on
/// this host. It forks a child whose only call is `_exit`, waits by the child's id until the child
/// has ended, opens a process descriptor on it, and makes through the descriptor the wait that the
/// stop makes first on the leader's descriptor: `waitid` with `WEXITED | WNOWAIT | WNOHANG`. The
/// answer that the child has ended shows the host's support. After a successful fork, `stoppable`
/// calls `waitpid` on the child regardless of [`probed`]'s result, and again on `EINTR`.
///
/// # Errors
///
/// A refusal that names the failed step and its error: the fork, the wait by the id, the open of
/// the descriptor, the wait through the descriptor, or the reap. A wait by the id that finds the
/// child reaped, and a wait through the descriptor that answers `ECHILD` or a running child for
/// the ended child, are refusals too.
fn stoppable() -> Result<(), String> {
    // SAFETY: the child calls only the async-signal-safe `_exit` after `fork`: it allocates
    // nothing and takes no lock, so the state of this process's other threads is immaterial.
    let forked = unsafe { libc::fork() };
    if forked == 0 {
        // SAFETY: `_exit` is async-signal-safe and terminates the child immediately.
        unsafe { libc::_exit(0) }
    }
    let Ok(child) = u32::try_from(forked) else {
        let error = io::Error::last_os_error();
        return Err(format!("the probe of the group stop cannot fork: {error}"));
    };
    let probed = probed(child);
    let reaped = loop {
        // SAFETY: a null status pointer makes `waitpid` store nothing, and `forked` is the id of
        // the child this function forked. If another waiter reaped the child, `waitpid` reports
        // `ECHILD`.
        if unsafe { libc::waitpid(forked, std::ptr::null_mut(), 0) } == forked {
            break Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            break Err(format!("the probe's child cannot be reaped: {error}"));
        }
    };
    probed.and(reaped)
}

/// [`stoppable`] supplies the forked `child` and calls `waitpid` on it after `probed` returns.
fn probed(child: u32) -> Result<(), String> {
    const UNSTOPPABLE: &str = "so no stop could signal the tool";
    match process::waited(libc::P_PID, child, 0) {
        Ok(Held::Ended(_)) => {}
        Ok(Held::Gone) => return Err("another waiter reaped the probe's child".to_owned()),
        Ok(Held::Running) => return Err("the probe's child reported a stop".to_owned()),
        Err(error) => return Err(format!("the wait for the probe's child failed: {error}")),
    }
    let descriptor = process::pidfd(child).map_err(|error| {
        format!("a process descriptor cannot be opened, {UNSTOPPABLE}: {error}")
    })?;
    let id = libc::id_t::try_from(descriptor.as_raw_fd()).expect("an open descriptor");
    let through = "waitid on a process descriptor";
    match process::waited(libc::P_PIDFD, id, libc::WNOHANG) {
        Ok(Held::Ended(_)) => Ok(()),
        Ok(Held::Gone) => Err(format!(
            "{through} answered ECHILD for an ended child that is held unreaped, {UNSTOPPABLE}"
        )),
        Ok(Held::Running) => Err(format!(
            "{through} reported a running child for an ended one, {UNSTOPPABLE}"
        )),
        Err(error) => Err(format!("{through} failed, {UNSTOPPABLE}: {error}")),
    }
}

/// Why [`spawned`] started no process: a refusal of the last look, or the preparation's or the
/// spawn's error.
enum Unspawned {
    Looked(String),
    Failed(io::Error),
}

/// `spawned` calls [`process::session`], then [`closed_above_2`], then [`process::exec_last`], so
/// the child's last hook runs `execve` on `program`. After registering the hooks, `spawned` runs
/// `looked`, the start's last look at the requester and the signal record, and spawns where
/// `looked` returns `Ok(())`.
fn spawned(
    program: &Path,
    args: &[OsString],
    looked: impl FnOnce() -> Result<(), String>,
) -> Result<Child, Unspawned> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process::session(&mut command);
    closed_above_2(&mut command);
    process::exec_last(&mut command, Environment::Inherited).map_err(Unspawned::Failed)?;
    looked().map_err(Unspawned::Looked)?;
    command.spawn().map_err(Unspawned::Failed)
}

/// `closed_above_2` marks every descriptor above 2 of the child close-on-exec, so the program
/// starts with descriptors 0, 1 and 2 alone. The standard library's pipe that carries an `execve`
/// error to the parent is close-on-exec already and stays open until the `execve`.
fn closed_above_2(command: &mut Command) {
    const ZERO: libc::c_long = 0;
    let first: libc::c_long = 3;
    let last = libc::c_long::from(libc::c_int::MAX);
    let flags = libc::c_long::from(libc::CLOSE_RANGE_CLOEXEC as libc::c_int);
    // SAFETY: the hook runs in the forked child before `exec` and makes the raw system call
    // `close_range`, which reads `first`, `last` and `flags` as integers, touches no memory and is
    // async-signal-safe. The call passes six `c_long` words, the number musl's `syscall` reads.
    // The error path reads `errno` alone.
    unsafe {
        command.pre_exec(move || {
            let closed = libc::syscall(libc::SYS_close_range, first, last, flags, ZERO, ZERO, ZERO);
            if closed == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// `polled` polls `fd` for `POLLIN` with no wait and returns the events the poll reports on it. It
/// polls again after an interruption, up to [`TRIES`] polls in total.
///
/// # Errors
///
/// `polled` returns the first poll error other than `Interrupted`, or the last `Interrupted` error
/// if all [`TRIES`] polls are interrupted.
fn polled(fd: BorrowedFd<'_>) -> io::Result<libc::c_short> {
    let mut polled = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let mut error = io::Error::from(io::ErrorKind::Interrupted);
    for _ in 0..TRIES {
        // SAFETY: `polled` is one initialized entry, which `poll` writes only during the call.
        if unsafe { libc::poll(&mut polled, 1, 0) } >= 0 {
            return Ok(polled.revents);
        }
        error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            break;
        }
    }
    Err(error)
}

/// `nonblocking` sets `O_NONBLOCK` on the open file description of `end` and keeps its other
/// status flags. The child's write end of a pipe is another description and keeps blocking.
fn nonblocking(end: BorrowedFd<'_>) -> io::Result<()> {
    let fd = end.as_raw_fd();
    // SAFETY: `end` borrows an open descriptor for the whole call, and `F_GETFL` returns its status
    // flags as an integer.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `end` keeps `fd` open, and `F_SETFL` reads its third argument as an integer of flags.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `supervised` waits for the leader while the wait's check runs [`Capture::turn`], decides the end
/// through [`concluded`], and passes it to [`finished`], which stops the leader's group. A leader
/// that another waiter reaped yields [`Ended::Stopped`] with no signal: the leader's id may already
/// identify another process.
///
/// `supervised` starts the readers first and calls [`Capture::joined`] last, once the end is
/// decided. A reader that the join leaves running yields [`Ended::Stopped`]; if the end was
/// already `Stopped`, its reason precedes the reader's.
fn supervised(
    child: &mut Child,
    mut capture: Capture<'_>,
    bounds: Bounds,
    cutoff: Instant,
    interrupt: &Interrupt,
) -> Ended {
    let streams = [
        child.stdout.take().map(OwnedFd::from),
        child.stderr.take().map(OwnedFd::from),
    ];
    let mut started = Ok(());
    for (at, stream) in streams.into_iter().enumerate() {
        started = started.and_then(|()| capture.reading(at, stream));
    }
    let ended = match started {
        Ok(()) => attended(child, &mut capture, bounds, cutoff, interrupt),
        Err(reason) => finished(child, Err(reason), interrupt),
    };
    match (capture.joined(), ended) {
        (None, ended) => ended,
        (Some(left), Ended::Stopped(reason)) => Ended::Stopped(format!("{reason}; {left}")),
        (Some(left), Ended::Clean { .. } | Ended::Refused(_)) => Ended::Stopped(left),
    }
}

/// `attended` is the part of [`supervised`] between the readers' start and their join.
fn attended(
    child: &mut Child,
    capture: &mut Capture<'_>,
    bounds: Bounds,
    cutoff: Instant,
    interrupt: &Interrupt,
) -> Ended {
    let pid = child.id();
    let turning = RefCell::new(&mut *capture);
    let ended = || turning.borrow_mut().turn(interrupt, cutoff);
    let waited = process::leader_left_by(pid, Some(cutoff), SLEEP, &ended);
    match concluded(waited, || process::leader(pid), capture, interrupt, bounds) {
        Some(outcome) => finished(child, outcome.map(|()| capture.streams()), interrupt),
        None => Ended::Stopped(format!("{ELSEWHERE}, so the session may still run")),
    }
}

/// `concluded` decides the end from the wait's result `waited`, and returns `None` for a leader
/// that another waiter reaped. [`Capture::turn`] ends the wait while the leader runs only at a cut,
/// a recorded signal or the cutoff, so a running leader with neither of the first two has met the
/// cutoff: `concluded` then reads it once more through `reread`, and judges a state read at or
/// behind the cutoff. An exit goes through [`Capture::drained`].
fn concluded(
    waited: io::Result<Leader>,
    reread: impl FnOnce() -> io::Result<Leader>,
    capture: &mut Capture<'_>,
    interrupt: &Interrupt,
    bounds: Bounds,
) -> Option<Result<(), String>> {
    let state = match waited {
        Ok(Leader::Running) if capture.cut.is_none() && interrupt.recorded().is_none() => reread(),
        waited => waited,
    };
    let exited = match state {
        Ok(Leader::Reaped) => return None,
        Ok(Leader::Exited) => capture.drained(interrupt).map(|()| true),
        Ok(Leader::Running) => Ok(false),
        Err(error) => Err(format!("the wait for the tool failed: {error}")),
    };
    Some(match (interrupt.recorded(), capture.cut.take(), exited) {
        (Some(signal), ..) => Err(taken(signal)),
        (None, Some(cut), _) => Err(cut.reason(bounds.bytes)),
        (None, None, Err(reason)) => Err(reason),
        (None, None, Ok(true)) => Ok(()),
        (None, None, Ok(false)) => Err(format!("the limit of {} seconds passed", bounds.seconds)),
    })
}

pub(crate) fn taken(signal: i32) -> String {
    format!("took signal {signal}")
}

fn held(name: &str) -> String {
    format!("the tool exited and a process it started holds its {name} open")
}

/// `finished` stops the leader's group through [`process::stop_group`], whose grace of zero sends
/// the group SIGKILL immediately after SIGTERM. A clean `outcome` is [`Ended::Clean`] only where
/// the reap gives an exit code and `interrupt` holds no signal behind the stop.
fn finished(
    child: &mut Child,
    outcome: Result<(Vec<u8>, Vec<u8>), String>,
    interrupt: &Interrupt,
) -> Ended {
    let stop = GroupStop::new(Duration::ZERO, None, Some(REAP), POLL);
    let stopped = process::stop_group(child, &stop);
    let outcome = match interrupt.recorded() {
        Some(signal) => outcome.and(Err(taken(signal))),
        None => outcome,
    };
    let left = match stopped {
        Ok(GroupStopped::Reaped(status)) => return reaped(status, outcome),
        Ok(GroupStopped::Running) => format!(
            "the leader stayed unreaped {} seconds behind the kill",
            REAP.as_secs()
        ),
        Ok(GroupStopped::ReapedElsewhere) => ELSEWHERE.to_owned(),
        Err(error) => format!("the stop of its group failed: {error}"),
    };
    let reason = outcome
        .err()
        .unwrap_or_else(|| "the tool exited".to_owned());
    Ended::Stopped(format!("{reason}; {left}, so the session may still run"))
}

fn reaped(status: ExitStatus, outcome: Result<(Vec<u8>, Vec<u8>), String>) -> Ended {
    match outcome {
        Ok((stdout, stderr)) => match status.code().and_then(|code| u8::try_from(code).ok()) {
            Some(code) => Ended::Clean {
                code,
                stdout,
                stderr,
            },
            None => Ended::Stopped(format!(
                "the tool was ended by signal {}",
                status.signal().unwrap_or_default()
            )),
        },
        Err(reason) => Ended::Stopped(reason),
    }
}

/// A reader's one report of its stream.
#[derive(Debug)]
enum Found {
    End(Vec<u8>),
    /// A bound that the stream passed, or a read or a poll of it that failed.
    Cut(Cut),
    /// After the leader's exit: the reason of [`writerless`], of a failed count of the pipe's
    /// bytes, or of [`held`] for a read that shows a writer.
    Held(String),
}

/// The state that the readers and the calling thread share. `exited` tells the readers that the
/// leader exited, and `stopped` that the start ended. A reader stores its finding in `found` at its
/// stream's index and then writes one byte to `wake`, whose peer the calling thread polls. The
/// calling thread closes that peer once `stopped` holds, and a reader's poll of `wake` then
/// reports `POLLHUP`.
struct Shared {
    exited: AtomicBool,
    stopped: AtomicBool,
    found: Mutex<[Option<Found>; 2]>,
    wake: UnixStream,
}

impl Shared {
    /// A failed write of the wake byte leaves the finding in `found`, where the calling thread's
    /// next watch takes it.
    fn report(&self, at: usize, found: Found) {
        self.found.lock().unwrap_or_else(PoisonError::into_inner)[at] = Some(found);
        let _ = (&self.wake).write(&[0]);
    }
}

/// `writerless` polls `pipe`, the read end of the tool's stream `name`, and returns `Ok(())` where
/// the poll reports `POLLHUP` with both `POLLERR` and `POLLNVAL` clear: a read end reports
/// `POLLHUP` once the last writer has closed. The poll returns while a writer holds the pipe's
/// lock.
///
/// # Errors
///
/// `writerless` returns `Err(held(name))` when a writer remains. The error names the poll when
/// the poll fails or reports `POLLERR` or `POLLNVAL`.
fn writerless(pipe: BorrowedFd<'_>, name: &str) -> Result<(), String> {
    match polled(pipe) {
        Ok(events) if events & (libc::POLLERR | libc::POLLNVAL) != 0 => {
            Err(format!("a poll of the tool's {name} reported an error"))
        }
        Ok(events) if events & libc::POLLHUP == 0 => Err(held(name)),
        Ok(_) => Ok(()),
        Err(error) => Err(format!("a poll of the tool's {name} failed: {error}")),
    }
}

/// `queued` asks `FIONREAD` for the count of bytes that `pipe` holds. The call waits for the
/// pipe's lock, so a reader's thread makes it.
fn queued(pipe: BorrowedFd<'_>) -> io::Result<usize> {
    let mut count: libc::c_int = 0;
    // SAFETY: `pipe` borrows an open descriptor for the whole call, and `FIONREAD` writes one
    // `c_int` into `count`.
    if unsafe { libc::ioctl(pipe.as_raw_fd(), libc::FIONREAD, &raw mut count) } == -1 {
        return Err(io::Error::last_os_error());
    }
    usize::try_from(count).map_err(|_| io::ErrorKind::InvalidData.into())
}

/// `ready` polls the two descriptors of `fds`, each for its events, for `timeout`, or with no
/// bound for `None`. It rounds `timeout.as_micros()` up to whole milliseconds and caps the result
/// at `libc::c_int::MAX`. An interrupted poll returns `Ok(())`.
fn ready(fds: [(BorrowedFd<'_>, libc::c_short); 2], timeout: Option<Duration>) -> io::Result<()> {
    let mut entries = fds.map(|(fd, events)| libc::pollfd {
        fd: fd.as_raw_fd(),
        events,
        revents: 0,
    });
    let millis = timeout.map_or(-1, |timeout| {
        libc::c_int::try_from(timeout.as_micros().div_ceil(1000)).unwrap_or(libc::c_int::MAX)
    });
    // SAFETY: `entries` holds two initialized entries, which `poll` writes only during the call.
    if unsafe { libc::poll(entries.as_mut_ptr(), 2, millis) } >= 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.kind() == io::ErrorKind::Interrupted {
        return Ok(());
    }
    Err(error)
}

/// The reader of the tool's stream `at`, which one thread owns. `pipe` is nonblocking. `due` is
/// `None` until both [`writerless`] and [`queued`] succeed after the leader's exit, and then the
/// count of bytes that the pipe may still give ahead of its end.
struct Reader {
    pipe: Arc<File>,
    at: usize,
    bound: usize,
    held: Vec<u8>,
    chunk: Vec<u8>,
    tries: usize,
    due: Option<usize>,
}

enum Watch {
    /// A read returned `WouldBlock` while the leader runs.
    Idle,
    /// The watch used its reads without a finding.
    Busy,
    Found(Found),
}

impl Reader {
    /// The reader thread reports the first watch finding or poll failure. Otherwise it watches
    /// until `stopped` holds. After an idle watch it waits in `poll`, with no timeout, for the
    /// pipe's bytes or hangup and for the hangup of `wake`, which follows `stopped`.
    fn run(mut self, shared: &Shared) {
        while !shared.stopped.load(Ordering::SeqCst) {
            let found = match self.watch(shared.exited.load(Ordering::SeqCst)) {
                Watch::Found(found) => found,
                Watch::Busy => continue,
                Watch::Idle => {
                    let fds = [(self.pipe.as_fd(), libc::POLLIN), (shared.wake.as_fd(), 0)];
                    match ready(fds, None) {
                        Ok(()) => continue,
                        Err(error) => Found::Cut(Cut::Poll(error)),
                    }
                }
            };
            return shared.report(self.at, found);
        }
    }

    /// `exited` is the leader's exit.
    fn watch(&mut self, exited: bool) -> Watch {
        if exited && let Err(reason) = self.counted() {
            return Watch::Found(Found::Held(reason));
        }
        self.reads(exited)
    }

    /// The count that `counted` stores in `due` is the pipe's bytes at the reader's first poll
    /// that reports `POLLHUP` after the leader's exit; later calls keep it and poll again.
    fn counted(&mut self) -> Result<(), String> {
        let name = NAMES[self.at];
        writerless(self.pipe.as_fd(), name)?;
        if self.due.is_none() {
            let count = queued(self.pipe.as_fd())
                .map_err(|error| format!("the count of the tool's {name} failed: {error}"))?;
            self.due = Some(count);
        }
        Ok(())
    }

    /// `reads` makes up to `tries` reads of the pipe and returns at the first finding: the pipe's
    /// end, a [`Cut`] from [`Reader::kept`], a read error other than `WouldBlock` or
    /// `Interrupted`, or `tries` interrupted reads.
    ///
    /// A pipe whose writers are gone gives the bytes it holds and then its end. So while `due` is
    /// `Some`, a read of more bytes than `due` shows a writer, and with `exited` a read that
    /// returns `WouldBlock` shows one: `reads` returns the reason of [`held`] for each. A [`Cut`]
    /// of the same read comes first.
    fn reads(&mut self, exited: bool) -> Watch {
        let name = NAMES[self.at];
        let mut interrupted = 0;
        for _ in 0..self.tries {
            let room = self.bound.saturating_add(1) - self.held.len();
            let error = match (&*self.pipe).read(&mut self.chunk[..room.min(CHUNK)]) {
                Ok(0) => return Watch::Found(Found::End(std::mem::take(&mut self.held))),
                Ok(count) => {
                    if let Some(cut) = self.kept(count) {
                        return Watch::Found(Found::Cut(cut));
                    }
                    match self.due.map(|due| due.checked_sub(count)) {
                        Some(None) => return Watch::Found(Found::Held(held(name))),
                        left => self.due = left.flatten(),
                    }
                    continue;
                }
                Err(error) => error,
            };
            match error.kind() {
                io::ErrorKind::WouldBlock if exited => {
                    return Watch::Found(Found::Held(held(name)));
                }
                io::ErrorKind::WouldBlock => return Watch::Idle,
                io::ErrorKind::Interrupted if interrupted + 1 < self.tries => interrupted += 1,
                _ => return Watch::Found(Found::Cut(Cut::Read(error))),
            }
        }
        Watch::Busy
    }

    /// `kept` appends the first `count` bytes of the read buffer to stream `at`. Standard output
    /// past its bound triggers `Cut::Output` before allocation. When capacity is insufficient,
    /// `kept` requests the larger of twice the capacity and `held.len() + count`, capped at the
    /// bound.
    fn kept(&mut self, count: usize) -> Option<Cut> {
        let held = &mut self.held;
        if self.at == 0 {
            if held.len() + count > self.bound {
                return Some(Cut::Output);
            }
            if held.capacity() - held.len() < count {
                let doubled = held.capacity().saturating_mul(2).max(held.len() + count);
                if held
                    .try_reserve_exact(doubled.min(self.bound) - held.len())
                    .is_err()
                {
                    return Some(Cut::Read(io::ErrorKind::OutOfMemory.into()));
                }
            }
        }
        held.extend_from_slice(&self.chunk[..count]);
        if self.at == 0 {
            return None;
        }
        let first = held.iter().position(|&byte| byte == b'\n');
        if first.is_some_and(|first| held.len() > first + 1) {
            return Some(Cut::Lines);
        }
        (held.len() > LINE).then_some(Cut::Long)
    }
}

/// The calling thread's side of the capture. `spare` holds each stream's buffers from
/// [`Capture::reserved`] until [`Capture::reading`] hands them to that stream's reader. `open`
/// holds a stream's pipe from its reader's start until the calling thread takes the reader's
/// finding of the pipe's end, whose bytes go to `read`. `cut` retains the first [`Cut`] that stops
/// the capture, and `held` the first [`Found::Held`] reason. `woken` is the peer of
/// [`Shared::wake`]. Behind [`Capture::reserved`], `tries` is [`TRIES`], `window` is [`WINDOW`],
/// `drain` is [`DRAIN`] and `join` is [`JOIN`].
struct Capture<'a> {
    shared: Arc<Shared>,
    woken: UnixStream,
    spare: [Option<(Vec<u8>, Vec<u8>)>; 2],
    open: [Option<Arc<File>>; 2],
    readers: [Option<thread::JoinHandle<()>>; 2],
    read: [Vec<u8>; 2],
    bytes: u64,
    requester: BorrowedFd<'a>,
    cut: Option<Cut>,
    held: Option<String>,
    tries: usize,
    window: Duration,
    drain: Duration,
    join: Duration,
}

impl<'a> Capture<'a> {
    /// `reserved` holds for each stream a read buffer of [`CHUNK`] bytes, and for standard error
    /// a buffer with room for `LINE + 1` bytes. It makes the wake socket pair and sets the
    /// calling thread's end nonblocking.
    fn reserved(bytes: u64, requester: BorrowedFd<'a>) -> io::Result<Self> {
        let chunk = || {
            let mut chunk = Vec::new();
            chunk.try_reserve_exact(CHUNK)?;
            chunk.resize(CHUNK, 0);
            Ok::<_, TryReserveError>(chunk)
        };
        let mut line = Vec::new();
        line.try_reserve_exact(LINE + 1)?;
        let spare = [Some((Vec::new(), chunk()?)), Some((line, chunk()?))];
        let (woken, wake) = UnixStream::pair()?;
        woken.set_nonblocking(true)?;
        let shared = Shared {
            exited: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            found: Mutex::new([None, None]),
            wake,
        };
        Ok(Self {
            shared: Arc::new(shared),
            woken,
            spare,
            open: [None, None],
            readers: [None, None],
            read: [Vec::new(), Vec::new()],
            bytes,
            requester,
            cut: None,
            held: None,
            tries: TRIES,
            window: WINDOW,
            drain: DRAIN,
            join: JOIN,
        })
    }

    /// `reading` sets `stream`, the tool's pipe of stream `at`, nonblocking and starts its reader's
    /// thread inside [`process::blocked`], so the thread starts with SIGINT, SIGTERM and SIGHUP
    /// blocked. `reading` retains the thread handle for [`Capture::joined`] even if the mask's
    /// restoration fails.
    ///
    /// # Errors
    ///
    /// `reading` reports a missing pipe or a failure to set it nonblocking. It reports both
    /// thread-spawn and signal-mask errors as reader-start failures.
    ///
    /// # Panics
    ///
    /// After setting the pipe nonblocking, `reading` panics if `at` is out of bounds or a prior
    /// call took the buffers that [`Capture::reserved`] holds for stream `at`.
    fn reading(&mut self, at: usize, stream: Option<OwnedFd>) -> Result<(), String> {
        let Some(stream) = stream else {
            return Err("the tool's output has no pipe".to_owned());
        };
        nonblocking(stream.as_fd()).map_err(|error| {
            format!("the tool's output cannot be read without blocking: {error}")
        })?;
        let pipe = Arc::new(File::from(stream));
        let (held, chunk) = self.spare[at].take().expect("a stream is read once");
        let reader = Reader {
            pipe: Arc::clone(&pipe),
            at,
            bound: self.bound(at),
            held,
            chunk,
            tries: self.tries,
            due: None,
        };
        let shared = Arc::clone(&self.shared);
        let mut spawned = None;
        let masked = process::blocked(|| {
            spawned = Some(thread::Builder::new().spawn(move || reader.run(&shared)));
        });
        let started = match spawned {
            Some(Ok(handle)) => {
                self.open[at] = Some(pipe);
                self.readers[at] = Some(handle);
                masked
            }
            Some(Err(error)) => Err(error),
            None => masked,
        };
        started.map_err(|error| format!("a reader of the tool's output cannot start: {error}"))
    }

    fn bound(&self, at: usize) -> usize {
        if at == 0 {
            usize::try_from(self.bytes).unwrap_or(usize::MAX)
        } else {
            LINE
        }
    }

    /// `watch` returns `true` immediately for an existing [`Cut`]. Otherwise it calls
    /// [`Capture::taken`] and then polls `requester` if `cut` is still `None`. It returns whether
    /// `cut` holds a [`Cut`].
    fn watch(&mut self) -> bool {
        if self.cut.is_none() {
            self.taken();
        }
        if self.cut.is_none() {
            match polled(self.requester) {
                Ok(0) => {}
                Ok(_) => self.cut = Some(Cut::Requester),
                Err(error) => self.cut = Some(Cut::Poll(error)),
            }
        }
        self.cut.is_some()
    }

    /// `taken` attempts one read from `woken` for the wake bytes that the readers write (two at
    /// most, into a buffer of eight), and then takes each finding from [`Shared::found`]: an end
    /// closes the stream in `open` and moves its bytes to `read`, and `cut` and `held` each keep
    /// their first value, standard output's ahead of standard error's. A read of `woken` that
    /// fails with an error other than `WouldBlock` or `Interrupted` is [`Cut::Wake`].
    fn taken(&mut self) {
        match (&self.woken).read(&mut [0; 8]) {
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) => {}
            Err(error) => return self.cut = Some(Cut::Wake(error)),
        }
        let shared = Arc::clone(&self.shared);
        let mut found = shared.found.lock().unwrap_or_else(PoisonError::into_inner);
        for at in [0, 1] {
            match found[at].take() {
                None => {}
                Some(Found::End(bytes)) => {
                    self.read[at] = bytes;
                    self.open[at] = None;
                }
                Some(Found::Cut(cut)) => {
                    self.cut.get_or_insert(cut);
                }
                Some(Found::Held(reason)) => {
                    self.held.get_or_insert(reason);
                }
            }
        }
    }

    /// `turn` is the wait's check between two leader checks. It runs [`Capture::watch`] and waits
    /// in [`Capture::awaited`] for a reader's finding or an event on `requester`, using the
    /// remaining time until the earlier of `cutoff` and `window` from its start. It returns `true`
    /// at a cut, at a signal `interrupt` records, or once the clock reads `cutoff`. It returns
    /// `false` at the window's end, and once a stream reaches its end, so a leader that may have
    /// exited is checked at once.
    fn turn(&mut self, interrupt: &Interrupt, cutoff: Instant) -> bool {
        let open = self.open.iter().flatten().count();
        let until = Instant::now()
            .checked_add(self.window)
            .map_or(cutoff, |until| until.min(cutoff));
        loop {
            if self.watch() || interrupt.recorded().is_some() {
                return true;
            }
            let now = Instant::now();
            if now >= cutoff {
                return true;
            }
            if now >= until || self.open.iter().flatten().count() < open {
                return false;
            }
            if let Err(error) = self.awaited(until - now) {
                self.cut = Some(Cut::Poll(error));
                return true;
            }
        }
    }

    fn awaited(&self, timeout: Duration) -> io::Result<()> {
        let fds = [
            (self.requester, libc::POLLIN),
            (self.woken.as_fd(), libc::POLLIN),
        ];
        ready(fds, Some(timeout))
    }

    /// `drained` runs after the leader's exit, which it publishes to the readers in
    /// [`Shared::exited`]. Each of its turns runs [`Capture::watch`] and returns `Ok(())` at a cut
    /// or at a signal that `interrupt` records, then returns a reader's [`Found::Held`] reason,
    /// then checks [`writerless`] for each open pipe and returns `Ok(())` if neither pipe is open.
    /// A turn then waits in [`Capture::awaited`] with a timeout of `window` or less. The turns end
    /// with a reason that names an open stream once `drain` has passed since the call.
    fn drained(&mut self, interrupt: &Interrupt) -> Result<(), String> {
        self.shared.exited.store(true, Ordering::SeqCst);
        let begun = Instant::now();
        loop {
            if self.watch() || interrupt.recorded().is_some() {
                return Ok(());
            }
            if let Some(reason) = self.held.take() {
                return Err(reason);
            }
            let mut unread = None;
            for (pipe, name) in self.open.iter().zip(NAMES) {
                if let Some(pipe) = pipe {
                    writerless(pipe.as_fd(), name)?;
                    unread.get_or_insert(name);
                }
            }
            let Some(name) = unread else {
                return Ok(());
            };
            let left = self.drain.saturating_sub(begun.elapsed());
            if left.is_zero() {
                return Err(format!(
                    "the tool exited and its {name} was not read to its end within {} seconds",
                    self.drain.as_secs()
                ));
            }
            if let Err(error) = self.awaited(left.min(self.window)) {
                self.cut = Some(Cut::Poll(error));
                return Ok(());
            }
        }
    }

    fn streams(&mut self) -> (Vec<u8>, Vec<u8>) {
        let [stdout, stderr] = std::mem::take(&mut self.read);
        (stdout, stderr)
    }

    /// `joined` sets [`Shared::stopped`], closes `woken`, and uses one `join` deadline for both
    /// readers. It polls at pauses of [`SLEEP`] for each reader's thread to finish and joins each
    /// finished thread. It returns a reason for the first reader that is unfinished at the
    /// deadline, whose thread stays detached, or that panicked. It returns `None` if every
    /// present reader joins successfully.
    fn joined(self) -> Option<String> {
        let Self {
            shared,
            woken,
            readers,
            join,
            ..
        } = self;
        shared.stopped.store(true, Ordering::SeqCst);
        drop(woken);
        let begun = Instant::now();
        let mut left = None;
        for (reader, name) in readers.into_iter().zip(NAMES) {
            let Some(reader) = reader else {
                continue;
            };
            while !reader.is_finished() && begun.elapsed() < join {
                thread::sleep(SLEEP);
            }
            if !reader.is_finished() {
                left.get_or_insert(format!(
                    "the reader of the tool's {name} did not end within {} seconds",
                    join.as_secs()
                ));
            } else if reader.join().is_err() {
                left.get_or_insert(format!("the reader of the tool's {name} panicked"));
            }
        }
        left
    }
}

/// `report` writes a clean end's standard error to `err` before its standard output to `out`, so a
/// requester reads standard output to its end and then the line, and returns the tool's exit code
/// where both writes succeed. For [`Ended::Refused`], [`Ended::Stopped`] or a failed write behind an
/// empty standard error, `report` attempts to write one line of at most [`LINE`] bytes beginning
/// with [`PREFIX`] to `err` and returns [`REFUSED`]. A failed write behind a standard error that
/// holds the tool's line returns [`REFUSED`] with `err` left as that write left it.
///
/// The caller catches or ignores SIGXFSZ and ignores SIGPIPE, so a write that fails returns its
/// error to `report`.
pub fn report(ended: Ended, out: BorrowedFd<'_>, err: BorrowedFd<'_>) -> u8 {
    let reason = match ended {
        Ended::Clean {
            code,
            stdout,
            stderr,
        } => {
            let written = Unbuffered(err)
                .write_all(&stderr)
                .and_then(|()| Unbuffered(out).write_all(&stdout));
            match written {
                Ok(()) => return code,
                Err(_) if !stderr.is_empty() => return REFUSED,
                Err(error) => format!("a write of the tool's output failed: {error}"),
            }
        }
        Ended::Refused(reason) | Ended::Stopped(reason) => reason,
    };
    let mut line = format!("{PREFIX}{reason}").replace('\n', " ").into_bytes();
    line.truncate(LINE - 1);
    line.push(b'\n');
    let _ = Unbuffered(err).write_all(&line);
    REFUSED
}

#[cfg(test)]
#[path = "bounded_start_tests.rs"]
mod tests;
