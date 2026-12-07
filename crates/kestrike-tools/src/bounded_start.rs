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
//! After the leader exits, [`start`] returns the held-stream end for a stream when its pipe
//! reports no `POLLHUP` or a read of it returns `WouldBlock`. The read detects a writer that
//! reopened the empty pipe.

use std::cell::RefCell;
use std::collections::TryReserveError;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::json::Integer;
use crate::process::{self, Environment, GroupStop, GroupStopped, Interrupt, Leader, POLL};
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

const CHUNK: usize = 64 * 1024;

/// The most reads of one pipe in one watch, and the most polls of one probe. The reads of one watch
/// take up to 2 MiB of a pipe, above the 1 MiB that Linux lets an unprivileged process set as a
/// pipe's capacity.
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
        }
    }
}

/// `start` runs `program` with `args` in its own session under `bounds`, while `requester` stays
/// open and sends nothing and `interrupt` records no signal. The child keeps this process's
/// environment, working directory and resource limits.
///
/// Before spawning, `start` refuses an ignored SIGCHLD, a limit that the monotonic clock cannot add
/// to its reading, a capture buffer that cannot be reserved, an error that [`stoppable`] returns, a
/// command that cannot be prepared, and then, in [`spawned`] directly ahead of the spawn, a
/// `requester` that polls readable, as at its end or on the null device, and a signal that
/// `interrupt` records. That last look bounds the refusal with no start: a close of `requester` or
/// a signal behind it stops the tool at the wait's first turn. `start` measures the limit from the
/// monotonic clock reading after the SIGCHLD check and before the capture's reservation.
/// [`process::leader_left_by`] waits for the leader until the cutoff and waits at most [`POLL`]
/// between two checks of the leader, beside the reads of a watch; between leader checks, the wait
/// reads from the open pipes, polls `requester` for readiness, and checks `interrupt` for a
/// recorded signal.
///
/// Until `start` returns, only the calling thread may start a child of the process: a fork holds a
/// copy of the pipes' write ends until its `exec`, and the capture reads a pipe with a writer after
/// the leader exits as held by a process the leader started. `start` must remain the only waiter
/// eligible to reap the leader; other waiters must select specific children. SIGCHLD keeps the
/// default action or a handler, with `SA_NOCLDWAIT` clear. The caller must feed `interrupt` through
/// handlers installed ahead of the call. The group stop ends only the members this process may
/// signal, so the caller must choose a program that retains its credentials.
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
    let mut capture = match Capture::reserved(bounds.bytes, requester) {
        Ok(capture) => capture,
        Err(error) => {
            return Ended::Refused(format!("the capture cannot be reserved: {error}"));
        }
    };
    if let Err(reason) = stoppable() {
        return Ended::Refused(reason);
    }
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

/// `stoppable` opens a process descriptor of this process ahead of the spawn and makes through it
/// the wait that [`process::stop_group`] makes first on the leader's descriptor: `waitid` with
/// `WEXITED | WNOWAIT | WNOHANG`, which reaps nothing. `ECHILD`, the answer that this process is
/// no child of itself, shows the host's support. `stoppable` retries `waitid` on `EINTR`, up to
/// [`TRIES`] attempts, and returns a refusal naming the wait and its last error where every
/// attempt returns `EINTR` or `waitid` fails with an error other than `ECHILD` or `EINTR`. If
/// `pidfd_open` fails with `EMFILE`, `ENFILE` or `ENOMEM`, `stoppable` returns `Ok(())`, because
/// [`process::stop_group`] can then signal the leader by its id.
fn stoppable() -> Result<(), String> {
    const ZERO: libc::c_long = 0;
    let unopened = |error| {
        format!("a process descriptor cannot be opened, so no stop could signal the tool: {error}")
    };
    let invalid = |kind: io::ErrorKind| unopened(io::Error::from(kind));
    let own = libc::pid_t::try_from(std::process::id())
        .map_err(|_| invalid(io::ErrorKind::InvalidInput))?;
    let own = libc::c_long::from(own);
    // SAFETY: `pidfd_open` reads `own` and its flags as integers and touches no memory. The call
    // passes six `c_long` words, the number musl's `syscall` reads.
    let opened = unsafe { libc::syscall(libc::SYS_pidfd_open, own, ZERO, ZERO, ZERO, ZERO, ZERO) };
    if opened < 0 {
        let error = io::Error::last_os_error();
        return match error.raw_os_error() {
            Some(libc::EMFILE | libc::ENFILE | libc::ENOMEM) => Ok(()),
            _ => Err(unopened(error)),
        };
    }
    let fd = libc::c_int::try_from(opened).map_err(|_| invalid(io::ErrorKind::InvalidData))?;
    // SAFETY: `fd` is the descriptor that `pidfd_open` returned, and the `OwnedFd` alone owns it.
    let own = unsafe { OwnedFd::from_raw_fd(fd) };
    let id =
        libc::id_t::try_from(own.as_raw_fd()).map_err(|_| invalid(io::ErrorKind::InvalidData))?;
    let options = libc::WEXITED | libc::WNOWAIT | libc::WNOHANG;
    let mut error = io::Error::from(io::ErrorKind::Interrupted);
    for _ in 0..TRIES {
        // SAFETY: all-zero bytes are a valid `siginfo_t`.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: `info` remains writable and `own` keeps `id` open until `waitid` returns.
        if unsafe { libc::waitid(libc::P_PIDFD, id, &mut info, options) } == 0 {
            return Ok(());
        }
        error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ECHILD) => return Ok(()),
            Some(libc::EINTR) => {}
            _ => break,
        }
    }
    Err(format!(
        "waitid on a process descriptor failed, so no stop could signal the tool: {error}"
    ))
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
    for (pipe, stream) in capture.pipes.iter_mut().zip(streams) {
        let Some(stream) = stream else {
            return finished(
                child,
                Err("the tool's output has no pipe".to_owned()),
                interrupt,
            );
        };
        if let Err(error) = nonblocking(stream.as_fd()) {
            let reason = format!("the tool's output cannot be read without blocking: {error}");
            return finished(child, Err(reason), interrupt);
        }
        *pipe = Some(File::from(stream));
    }
    let pid = child.id();
    let capture = RefCell::new(capture);
    let ended = || capture.borrow_mut().turn(interrupt, cutoff);
    let waited = process::leader_left_by(pid, Some(cutoff), SLEEP, &ended);
    let mut capture = capture.into_inner();
    match concluded(
        waited,
        || process::leader(pid),
        &mut capture,
        interrupt,
        bounds,
    ) {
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

/// Each of `pipes` is `None` ahead of the spawn and again once a read reached its end. `cut`
/// retains the first [`Cut`] that stops the capture. `blocked` records each pipe whose read
/// returned `WouldBlock` since [`Capture::emptied`] cleared it. `tries` is [`TRIES`] and `window`
/// is [`WINDOW`] behind [`Capture::reserved`].
struct Capture<'a> {
    pipes: [Option<File>; 2],
    read: [Vec<u8>; 2],
    chunk: Vec<u8>,
    bytes: u64,
    requester: BorrowedFd<'a>,
    cut: Option<Cut>,
    blocked: [bool; 2],
    tries: usize,
    window: Duration,
}

impl<'a> Capture<'a> {
    /// `reserved` holds the read buffer of [`CHUNK`] bytes and room for standard error's bound and
    /// one extra byte. Only the standard output buffer may need to grow after spawning.
    fn reserved(bytes: u64, requester: BorrowedFd<'a>) -> Result<Self, TryReserveError> {
        let mut chunk = Vec::new();
        chunk.try_reserve_exact(CHUNK)?;
        chunk.resize(CHUNK, 0);
        let mut line = Vec::new();
        line.try_reserve_exact(LINE + 1)?;
        Ok(Self {
            pipes: [None, None],
            read: [Vec::new(), line],
            chunk,
            bytes,
            requester,
            cut: None,
            blocked: [false; 2],
            tries: TRIES,
            window: WINDOW,
        })
    }

    /// `watch` returns `true` immediately for an existing [`Cut`]. Otherwise it makes up to
    /// `tries` read attempts per open pipe. It then polls `requester` if `cut` is still `None`.
    /// A [`Cut`] stops all reads and makes `watch` return `true`; the pipe's end or `WouldBlock`
    /// ends the current pipe's turn.
    fn watch(&mut self) -> bool {
        for at in [0, 1] {
            let mut reads = 0;
            while self.cut.is_none() && reads < self.tries && self.took(at) {
                reads += 1;
            }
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

    /// `turn` is the wait's check between two leader checks. It runs [`Capture::watch`] and waits
    /// in [`Capture::awaited`] for an event on an open pipe or on `requester`, using the remaining
    /// time until the earlier of `cutoff` and `window` from its start. It returns `true` at a
    /// cut, at a signal `interrupt` records, or once the clock reads `cutoff`. It returns `false`
    /// at the window's end, and once a pipe reaches its end, so a leader that may have exited is
    /// checked at once.
    fn turn(&mut self, interrupt: &Interrupt, cutoff: Instant) -> bool {
        let open = self.pipes.iter().flatten().count();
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
            if now >= until || self.pipes.iter().flatten().count() < open {
                return false;
            }
            if let Err(error) = self.awaited(until - now) {
                self.cut = Some(Cut::Poll(error));
                return true;
            }
        }
    }

    /// `awaited` polls the open pipes and `requester` for `POLLIN`. It rounds
    /// `timeout.as_micros()` up to whole milliseconds and caps the result at `libc::c_int::MAX` as
    /// the poll's timeout. An interrupted poll returns `Ok(())`.
    fn awaited(&self, timeout: Duration) -> io::Result<()> {
        let mut entries = [libc::pollfd {
            fd: -1,
            events: libc::POLLIN,
            revents: 0,
        }; 3];
        let fds = self.pipes.iter().flatten().map(AsRawFd::as_raw_fd);
        let fds = fds.chain([self.requester.as_raw_fd()]);
        for (entry, fd) in entries.iter_mut().zip(fds) {
            entry.fd = fd;
        }
        let millis = timeout.as_micros().div_ceil(1000);
        let millis = libc::c_int::try_from(millis).unwrap_or(libc::c_int::MAX);
        // SAFETY: `entries` holds three initialized entries, which `poll` writes only during the
        // call, and `poll` skips an entry whose descriptor is negative.
        if unsafe { libc::poll(entries.as_mut_ptr(), 3, millis) } >= 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::Interrupted {
            return Ok(());
        }
        Err(error)
    }

    /// `drained` runs behind the leader's exit. For each open pipe it returns the stream's reason
    /// where [`polled`] fails, reports `POLLERR` or `POLLNVAL`, or reports no `POLLHUP`: a read end
    /// reports `POLLHUP` when the last writer closes, so a clear `POLLHUP` means a writer remains,
    /// which `drained` attributes to a process the leader started. Behind `POLLHUP` on every open
    /// pipe, `drained` returns the result of [`Capture::emptied`].
    fn drained(&mut self, interrupt: &Interrupt) -> Result<(), String> {
        for (pipe, name) in self.pipes.iter().zip(NAMES) {
            let Some(pipe) = pipe else {
                continue;
            };
            match polled(pipe.as_fd()) {
                Ok(events) if events & (libc::POLLERR | libc::POLLNVAL) != 0 => {
                    return Err(format!("a poll of the tool's {name} reported an error"));
                }
                Ok(events) if events & libc::POLLHUP == 0 => return Err(held(name)),
                Ok(_) => {}
                Err(error) => return Err(format!("a poll of the tool's {name} failed: {error}")),
            }
        }
        self.emptied(interrupt)
    }

    /// `emptied` reads the pipes to their end unless `watch` records a cut or `interrupt` reports a
    /// signal. A pipe with no writer answers a read with bytes or its end, so a read that returns
    /// `WouldBlock` shows a writer, and `emptied` returns that stream's held-stream reason.
    fn emptied(&mut self, interrupt: &Interrupt) -> Result<(), String> {
        self.blocked = [false; 2];
        while !self.watch() && interrupt.recorded().is_none() {
            if let Some(at) = self.blocked.iter().position(|&blocked| blocked) {
                return Err(held(NAMES[at]));
            }
            if self.pipes.iter().all(Option::is_none) {
                break;
            }
        }
        Ok(())
    }

    /// `took` returns `false` for a closed pipe or `WouldBlock`, which it records in `blocked`;
    /// `true` tells `watch` to recheck the pipe and `cut`. [`kept`] cuts at the first byte past a
    /// stream's bound, so `read[at]` holds at most the bound here, the read asks for one byte or
    /// more, and a read of zero bytes is the pipe's end.
    ///
    /// [`kept`]: Capture::kept
    fn took(&mut self, at: usize) -> bool {
        let Some(mut pipe) = self.pipes[at].as_ref() else {
            return false;
        };
        let room = self.bound(at).saturating_add(1) - self.read[at].len();
        match pipe.read(&mut self.chunk[..room.min(CHUNK)]) {
            Ok(0) => self.pipes[at] = None,
            Ok(count) => self.cut = self.kept(at, count),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                self.blocked[at] = true;
                return false;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => self.cut = Some(Cut::Read(error)),
        }
        true
    }

    fn bound(&self, at: usize) -> usize {
        if at == 0 {
            usize::try_from(self.bytes).unwrap_or(usize::MAX)
        } else {
            LINE
        }
    }

    /// `kept` appends the first `count` bytes of the read buffer to stream `at`. Standard output
    /// past its bound triggers `Cut::Output` before allocation. When capacity is insufficient,
    /// `kept` requests the larger of twice the capacity and `held.len() + count`, capped at the
    /// bound.
    fn kept(&mut self, at: usize, count: usize) -> Option<Cut> {
        let bound = self.bound(at);
        let held = &mut self.read[at];
        if at == 0 {
            if held.len() + count > bound {
                return Some(Cut::Output);
            }
            if held.capacity() - held.len() < count {
                let doubled = held.capacity().saturating_mul(2).max(held.len() + count);
                if held
                    .try_reserve_exact(doubled.min(bound) - held.len())
                    .is_err()
                {
                    return Some(Cut::Read(io::ErrorKind::OutOfMemory.into()));
                }
            }
        }
        held.extend_from_slice(&self.chunk[..count]);
        if at == 0 {
            return None;
        }
        let first = held.iter().position(|&byte| byte == b'\n');
        if first.is_some_and(|first| held.len() > first + 1) {
            return Some(Cut::Lines);
        }
        (held.len() > LINE).then_some(Cut::Long)
    }

    fn streams(self) -> (Vec<u8>, Vec<u8>) {
        let [stdout, stderr] = self.read;
        (stdout, stderr)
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
