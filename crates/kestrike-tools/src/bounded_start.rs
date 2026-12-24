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
//! A reader thread for each stream reads the tool's pipe. A read, a count and the last close of a
//! pipe each wait for the pipe's lock, which a writer holds while the kernel copies into the pipe,
//! as across a `splice` from an empty socket; a poll of a pipe returns while a writer holds that
//! lock. The calling thread polls the pipes, the requester and the readers' wake socket, reads the
//! clock and the signal record, and starts the stop while a reader waits inside the kernel.
//!
//! After the leader exits, [`start`] returns the held-stream end for a stream when its pipe reports
//! a writer in place of `POLLHUP`, when a read of it returns `WouldBlock`, or when it gives a byte
//! past the count that its reader took ahead of its first poll after the exit. The count bounds
//! the bytes kept after the exit, and the read that returns `WouldBlock` or a byte past the count
//! detects a writer that reopened the pipe.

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
use std::sync::{Arc, Mutex, PoisonError, mpsc};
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
/// An end that both readers have reported when a turn of the wait looks is clean whatever the
/// clock reads then.
pub const DRAIN: Duration = Duration::from_secs(10);

/// The longest wait of the join for the readers' threads to end. The join follows the group stop,
/// and its wait counts from its own start. A reader ends
/// once the call it is in returns and it reads [`Shared::stopped`]; a read, a count or a close
/// that the kernel holds returns when the pipe's lock is free. A reader that has finished when
/// the join looks is joined whatever the clock reads then.
pub const JOIN: Duration = Duration::from_secs(10);

/// The longest wait for the probe's child to end, and the longest for its reap.
const PROBE: Duration = Duration::from_secs(10);

const CHUNK: usize = 64 * 1024;

/// The most reads of one pipe in one watch of its reader, the most polls of one call of [`polled`]
/// and the most `waitid` calls of one question of the probe. The reads of one watch take up to
/// 2 MiB of a pipe, above the 1 MiB that Linux lets an unprivileged process set as a pipe's
/// capacity.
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
/// to its reading, an error that [`stoppable`] returns, a capture that cannot be reserved, an
/// error that [`Capture::piped`] returns for a pipe or a reader thread, a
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
/// Ahead of the spawn, `start` makes the tool's two pipes and starts one reader thread on each
/// read end with SIGINT, SIGTERM and SIGHUP blocked in it, so the handlers of the three run on
/// the other threads. The readers alone read, count and release the tool's pipes. The calling
/// thread checks the cutoff and starts the stop while a writer that holds a pipe's lock keeps a
/// reader inside the kernel, and the stop proceeds independently of the readers. On every path
/// behind the readers' start, `start` cancels the capture and joins each reader that finishes
/// within [`JOIN`]. A reader that waits in `poll` wakes at the hangup of the wake socket; a reader
/// inside the kernel returns when the writer releases the pipe's lock, as at that writer's end.
/// At or after the [`JOIN`] deadline, `start` detaches a reader if the join check still finds it
/// unfinished and returns [`Ended::Stopped`] with a reason that names it. The kernel completes
/// the exit of this process only once that reader's call has returned, so the caller acts on the
/// returned end at once. After the leader exits, the wait for both streams' end runs outside the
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
    let piped = match capture.piped() {
        Ok(piped) => piped,
        Err(reason) => return merged(capture.joined(), Ended::Refused(reason)),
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
    let (command, spawned) = spawned(program, args, piped, looked);
    if let Some(spent) = capture.spent.take() {
        let _ = spent.send(command);
    }
    let refused = match spawned {
        Ok(mut child) => return supervised(&mut child, capture, bounds, cutoff, interrupt),
        Err(Unspawned::Looked(reason)) => reason,
        Err(Unspawned::Failed(error)) => {
            let floor = match error.raw_os_error() {
                Some(libc::ENOSYS | libc::EINVAL | libc::EPERM) => {
                    "; the start marks descriptors close-on-exec through close_range, which \
                     Linux has from 5.11"
                }
                _ => "",
            };
            format!("the start failed: {error}{floor}")
        }
    };
    merged(capture.joined(), Ended::Refused(refused))
}

/// `stoppable` decides ahead of the spawn whether [`process::stop_group`] can identify a leader on
/// this host. It forks a child whose only call is `_exit`, calls [`probed`] on it and then calls
/// [`reaped`] regardless of the probe's result, each with [`PROBE`] as its patience.
///
/// # Errors
///
/// `stoppable` returns `Err` with the fork error, the error from [`probed`] or [`reaped`], or both
/// errors joined by `; `.
fn stoppable() -> Result<(), String> {
    // SAFETY: the child calls only the async-signal-safe `_exit` after `fork`: it allocates
    // nothing and takes no lock, so the state of this process's other threads is immaterial.
    let forked = unsafe { libc::fork() };
    if forked == 0 {
        // SAFETY: `_exit` is async-signal-safe and terminates the child immediately.
        unsafe { libc::_exit(0) }
    }
    if forked < 0 {
        let error = io::Error::last_os_error();
        return Err(format!("the probe of the group stop cannot fork: {error}"));
    }
    match (probed(forked, PROBE), reaped(forked, PROBE)) {
        (probed, Ok(())) => probed,
        (Ok(()), Err(reap)) => Err(reap),
        (Err(probe), Err(reap)) => Err(format!("{probe}; {reap}")),
    }
}

/// `asked` calls [`process::answered`] with `WNOHANG`, again while a call returns `EINTR`, up to
/// [`TRIES`] calls in total, and returns the last call's answer.
fn asked(kind: libc::idtype_t, id: libc::id_t) -> io::Result<Held> {
    let mut answer = process::answered(kind, id, libc::WNOHANG);
    for _ in 1..TRIES {
        match &answer {
            Err(error) if error.raw_os_error() == Some(libc::EINTR) => {
                answer = process::answered(kind, id, libc::WNOHANG);
            }
            _ => break,
        }
    }
    answer
}

/// `probed` opens a process descriptor for `child`, then polls `child` by PID until the wait
/// reports that `child` has exited, with pauses doubling from 50 microseconds up to [`SLEEP`]. It
/// then uses the descriptor for the same wait that the stop makes first on the leader's
/// descriptor: `waitid` with `WEXITED | WNOWAIT | WNOHANG`. `probed` succeeds when the descriptor
/// wait reports the exit. The caller reaps `child`.
///
/// # Errors
///
/// `probed` returns `Err` naming the failed step if opening the descriptor fails; if the PID wait
/// fails or finds `child` reaped; if `child` is still running at or after `patience` (in which
/// case `probed` attempts `SIGKILL` through the descriptor); or if the descriptor wait fails,
/// returns `ECHILD`, or reports a running child. A wait that returns `EINTR` [`TRIES`] times in a
/// row is a failed wait.
fn probed(child: libc::pid_t, patience: Duration) -> Result<(), String> {
    const UNSTOPPABLE: &str = "so no stop could signal the tool";
    let id = child.unsigned_abs();
    let descriptor = process::pidfd(id).map_err(|error| {
        format!("a process descriptor cannot be opened, {UNSTOPPABLE}: {error}")
    })?;
    let killed = || match process::killed_through(&descriptor) {
        Ok(()) => String::new(),
        Err(error) => format!("; SIGKILL to it failed: {error}"),
    };
    let begun = Instant::now();
    let mut pause = Duration::from_micros(50);
    loop {
        match asked(libc::P_PID, id) {
            Ok(Held::Ended(_)) => break,
            Ok(Held::Gone) => return Err("another waiter reaped the probe's child".to_owned()),
            Ok(Held::Running) if begun.elapsed() < patience => {}
            Ok(Held::Running) => {
                let (seconds, killed) = (patience.as_secs(), killed());
                return Err(format!(
                    "the probe's child did not end within {seconds} seconds{killed}"
                ));
            }
            Err(error) => {
                let killed = killed();
                return Err(format!(
                    "the wait for the probe's child failed: {error}{killed}"
                ));
            }
        }
        thread::sleep(pause);
        pause = (pause * 2).min(SLEEP);
    }
    let through = "waitid on a process descriptor";
    let id = libc::id_t::try_from(descriptor.as_raw_fd()).expect("an open descriptor");
    match asked(libc::P_PIDFD, id) {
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

/// `reaped` calls `waitpid` with `WNOHANG` on `child`, a forked child of this process, at pauses
/// that double from 50 microseconds up to [`SLEEP`], until a call reaps the child.
///
/// # Errors
///
/// `reaped` returns `Err` when `patience` expires with `child` unreaped or `waitpid` fails with an
/// error other than `EINTR`. The stop reaps its leader through `waitpid`, so the refusal stands
/// where the fallback reaps the child. A `waitpid` failure other than `ECHILD` or `EINTR` selects
/// the fallback, and so does the last of [`TRIES`] failures with `EINTR`: `reaped` then polls a
/// consuming `waitid` with `WEXITED | WNOHANG` on the child's id. `reaped` returns the saved
/// `waitpid` error as soon as `waitid` reaps `child`; if the timeout check fires first, `reaped`
/// appends the timeout message.
fn reaped(child: libc::pid_t, patience: Duration) -> Result<(), String> {
    let begun = Instant::now();
    let mut pause = Duration::from_micros(50);
    let (mut failed, mut interrupted) = (None::<String>, 1);
    loop {
        if let Some(failed) = &failed {
            // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a
            // pointer to a local that outlives the call; `si_pid` reads the id `waitid` set for a
            // reaped child, or the zero it left for a child with no end to collect yet.
            let (found, reaped) = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                let options = libc::WEXITED | libc::WNOHANG;
                let found = libc::waitid(libc::P_PID, child.unsigned_abs(), &mut info, options);
                (found, info.si_pid())
            };
            if found == 0 && reaped == child {
                return Err(failed.clone());
            }
        } else {
            // SAFETY: a null status pointer makes `waitpid` store nothing, and `child` is the id
            // of a child that this process forked.
            let waited = unsafe { libc::waitpid(child, std::ptr::null_mut(), libc::WNOHANG) };
            if waited == child {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if waited < 0 && error.kind() == io::ErrorKind::Interrupted && interrupted < TRIES {
                interrupted += 1;
            } else if waited < 0 {
                let refusal = format!("the probe's child cannot be reaped by waitpid: {error}");
                if error.raw_os_error() == Some(libc::ECHILD) {
                    return Err(refusal);
                }
                failed = Some(refusal);
            }
        }
        if begun.elapsed() >= patience {
            let seconds = patience.as_secs();
            let stayed = format!("the probe's child stayed unreaped for {seconds} seconds");
            return Err(failed.map_or(stayed.clone(), |failed| format!("{failed}; {stayed}")));
        }
        thread::sleep(pause);
        pause = (pause * 2).min(SLEEP);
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
///
/// The command owns `streams`, the write ends of the pipes of standard output and standard error.
/// The caller sends the returned `Command` to the capture's closer thread, whose drop of it
/// closes this process's copies of both.
fn spawned(
    program: &Path,
    args: &[OsString],
    streams: [OwnedFd; 2],
    looked: impl FnOnce() -> Result<(), String>,
) -> (Command, Result<Child, Unspawned>) {
    let [stdout, stderr] = streams;
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr));
    process::session(&mut command);
    closed_above_2(&mut command);
    let prepared = process::exec_last(&mut command, Environment::Inherited);
    let looked = |()| looked().map_err(Unspawned::Looked);
    let spawned = prepared.map_err(Unspawned::Failed).and_then(looked);
    let spawned = spawned.and_then(|()| command.spawn().map_err(Unspawned::Failed));
    (command, spawned)
}

/// `closed_above_2` marks every descriptor above 2 of the child close-on-exec, so the program
/// starts with descriptors 0, 1 and 2 alone. The standard library's pipe that carries an `execve`
/// error to the parent is close-on-exec already and stays open until the `execve`.
pub(crate) fn closed_above_2(command: &mut Command) {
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
pub(crate) fn nonblocking(end: BorrowedFd<'_>) -> io::Result<()> {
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

/// `supervised` waits for the leader while the wait's check runs [`Capture::turn`] and decides the
/// end through [`concluded`]. For `Some(outcome)`, [`finished`] stops the leader's group. A leader
/// that another waiter reaped yields [`Ended::Stopped`] with no signal: the leader's id may already
/// identify another process.
///
/// When [`concluded`] returns `Some(outcome)`, `supervised` takes the streams for `Ok(())` and calls
/// [`Capture::cancelled`] before [`finished`] stops the group. On both paths, `supervised` calls
/// [`Capture::joined`] and passes its result and `ended` to [`merged`].
fn supervised(
    child: &mut Child,
    mut capture: Capture<'_>,
    bounds: Bounds,
    cutoff: Instant,
    interrupt: &Interrupt,
) -> Ended {
    let pid = child.id();
    let turning = RefCell::new(&mut capture);
    let ended = || turning.borrow_mut().turn(interrupt, cutoff);
    let waited = process::leader_left_by(pid, Some(cutoff), SLEEP, &ended);
    let reread = || process::leader(pid);
    let ended = match concluded(waited, reread, &mut capture, interrupt, bounds) {
        Some(outcome) => {
            let outcome = outcome.map(|()| capture.streams());
            capture.cancelled();
            finished(child, outcome, interrupt)
        }
        None => Ended::Stopped(format!("{ELSEWHERE}, so the session may still run")),
    };
    merged(capture.joined(), ended)
}

/// `merged` returns `ended` where `left`, the result of [`Capture::joined`], is `None`. A reader
/// that the join left turns a clean end into [`Ended::Stopped`] with the join's reason. For other
/// ends, `merged` appends `; ` and the join's reason to the original reason.
fn merged(left: Option<String>, ended: Ended) -> Ended {
    match (left, ended) {
        (None, ended) => ended,
        (Some(left), Ended::Clean { .. }) => Ended::Stopped(left),
        (Some(left), Ended::Stopped(reason)) => Ended::Stopped(format!("{reason}; {left}")),
        (Some(left), Ended::Refused(reason)) => Ended::Refused(format!("{reason}; {left}")),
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
        Ok(GroupStopped::Reaped(status)) => return ended(status, outcome),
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

fn ended(status: ExitStatus, outcome: Result<(Vec<u8>, Vec<u8>), String>) -> Ended {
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
    /// After the leader's exit: the reason of a failed count of the pipe's bytes, of
    /// [`writerless`], or of [`held`] for a read that shows a writer.
    Held(String),
}

/// The state that the readers and the calling thread share. `exited` tells the readers that the
/// leader exited, and `stopped` that the capture is cancelled. A reader stores its finding in
/// `found` at its stream's index and then writes one byte to `wake`, whose peer the calling thread
/// polls. The calling thread closes that peer once `stopped` holds, and a reader's poll of `wake`
/// then reports `POLLHUP`.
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

/// `judged` reads `polled`, one poll answer of the read end of the tool's stream `name`, and
/// returns `Ok(())` when the poll reports `POLLHUP`, clears both `POLLERR` and `POLLNVAL`, and
/// either `ended` is false or `POLLIN` is clear: a read end reports `POLLHUP` once the last
/// writer has closed. With `ended`, the stream's reader has reported its end, and `POLLIN` in the
/// same answer is a writer's byte behind that end.
///
/// # Errors
///
/// `judged` returns `Err(held(name))` when a poll with both error flags clear lacks `POLLHUP` or
/// reports `POLLIN` with `ended` set. The error names the poll when the poll failed or reports
/// `POLLERR` or `POLLNVAL`.
fn judged(polled: io::Result<libc::c_short>, name: &str, ended: bool) -> Result<(), String> {
    match polled {
        Ok(events) if events & (libc::POLLERR | libc::POLLNVAL) != 0 => {
            Err(format!("a poll of the tool's {name} reported an error"))
        }
        Ok(events) if events & libc::POLLHUP == 0 => Err(held(name)),
        Ok(events) if ended && events & libc::POLLIN != 0 => Err(held(name)),
        Ok(_) => Ok(()),
        Err(error) => Err(format!("a poll of the tool's {name} failed: {error}")),
    }
}

/// `writerless` passes the result of polling `pipe`, the read end of an open stream, to
/// [`judged`] with `ended` set to `false`. The poll returns while a writer holds the pipe's lock.
fn writerless(pipe: BorrowedFd<'_>, name: &str) -> Result<(), String> {
    judged(polled(pipe), name, false)
}

fn silent(pipe: BorrowedFd<'_>, name: &str) -> Result<(), String> {
    judged(polled(pipe), name, true)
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
    Ok(unsigned(count))
}

/// The kernel sums a pipe's bytes as an unsigned count of the width of a C `int`, so `unsigned`
/// reads the bits that `FIONREAD` wrote as unsigned before it widens them: a count of 2^31 bytes
/// or more, whose sign bit is set, keeps its value.
fn unsigned(count: libc::c_int) -> usize {
    usize::try_from(count.cast_unsigned()).expect("a `usize` of Linux holds a count of 32 bits")
}

/// `ready` polls the descriptors of `fds`, each for its events, for `timeout`, or with no bound
/// for `None`, and skips a `None` entry. It rounds `timeout.as_micros()` up to whole milliseconds
/// and caps the result at `libc::c_int::MAX`. An interrupted poll returns `Ok(())`.
fn ready(
    fds: [Option<(BorrowedFd<'_>, libc::c_short)>; 2],
    timeout: Option<Duration>,
) -> io::Result<()> {
    let mut entries = fds.map(|entry| libc::pollfd {
        fd: entry.map_or(-1, |(fd, _)| fd.as_raw_fd()),
        events: entry.map_or(0, |(_, events)| events),
        revents: 0,
    });
    let millis = timeout.map_or(-1, |timeout| {
        libc::c_int::try_from(timeout.as_micros().div_ceil(1000)).unwrap_or(libc::c_int::MAX)
    });
    // SAFETY: `entries` holds two initialized entries, which `poll` writes only during the call,
    // and `poll` skips an entry whose descriptor is negative.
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
/// `None` until [`queued`] succeeds after the leader's exit, and then the count of bytes that the
/// pipe may still give ahead of its end. Each read takes at most `chunk.len()` bytes.
struct Reader {
    shared: Arc<Shared>,
    pipe: Arc<File>,
    at: usize,
    bound: usize,
    bytes: Vec<u8>,
    chunk: Vec<u8>,
    tries: usize,
    due: Option<usize>,
}

enum Watch {
    /// A read returned `WouldBlock` while the leader runs.
    Idle,
    /// The watch used its reads without a finding, or found [`Shared::stopped`] set.
    Busy,
    Found(Found),
}

impl Reader {
    /// The reader thread watches until a watch gives a finding or its poll fails, and reports
    /// that once. It returns once [`Shared::stopped`] holds. After an idle watch it waits in
    /// `poll`, with no timeout, for the pipe's bytes or hangup and for the hangup of `wake`, which
    /// follows `stopped`; after its report it waits for that hangup alone. The thread keeps its
    /// handle of the pipe until it returns, so the calling thread can drop its handle and leave
    /// the pipe open.
    fn run(mut self) {
        let shared = Arc::clone(&self.shared);
        let mut reported = false;
        while !shared.stopped.load(Ordering::SeqCst) {
            if !reported {
                match self.watch() {
                    Watch::Busy => continue,
                    Watch::Idle => {}
                    Watch::Found(found) => {
                        shared.report(self.at, found);
                        reported = true;
                    }
                }
            }
            let pipe = (!reported).then(|| (self.pipe.as_fd(), libc::POLLIN));
            match ready([pipe, Some((shared.wake.as_fd(), 0))], None) {
                Ok(()) => {}
                Err(_) if reported => thread::sleep(POLL),
                Err(error) => {
                    shared.report(self.at, Found::Cut(Cut::Poll(error)));
                    reported = true;
                }
            }
        }
    }

    /// After the leader's exit, `watch` calls [`Reader::counted`] and then [`writerless`] ahead
    /// of its reads, and an error of either is its finding. The count comes first, so a writer
    /// that adds bytes between the count and the poll can leave more than `due` bytes for a later
    /// read. If the writer stays open, [`writerless`] reports it before the read.
    fn watch(&mut self) -> Watch {
        let exited = self.shared.exited.load(Ordering::SeqCst);
        if exited {
            let name = NAMES[self.at];
            let counted = self.counted();
            if let Err(reason) = counted.and_then(|()| writerless(self.pipe.as_fd(), name)) {
                return Watch::Found(Found::Held(reason));
            }
        }
        self.reads(exited)
    }

    /// `counted` sets `due` to the count of [`queued`] while `due` is `None`, and keeps a count it
    /// has set. [`Reader::watch`] calls `counted` ahead of [`writerless`], so a byte that a writer
    /// adds between the count and the poll is a byte past the count. The count bounds the bytes
    /// `reads` keeps after the leader's exit; a writer that
    /// came and left ahead of the count is beyond its reach.
    fn counted(&mut self) -> Result<(), String> {
        if self.due.is_none() {
            let name = NAMES[self.at];
            let count = queued(self.pipe.as_fd())
                .map_err(|error| format!("the count of the tool's {name} failed: {error}"))?;
            self.due = Some(count);
        }
        Ok(())
    }

    /// `reads` makes up to `tries` reads of the pipe and returns at the first finding: the pipe's
    /// end, a [`Cut`] from [`Reader::kept`], a read error other than `WouldBlock` or
    /// `Interrupted`, or `tries` interrupted reads. It returns [`Watch::Busy`] where it finds
    /// [`Shared::stopped`] set ahead of a read or behind one, whose bytes it then drops.
    ///
    /// A pipe whose writers are gone gives the bytes it holds and then its end. So while `due` is
    /// `Some`, `reads` keeps at most `due` bytes of a read, and a read of more bytes shows a
    /// writer; with `exited` a read that returns `WouldBlock` shows one. `reads` returns the
    /// reason of [`held`] for each. A [`Cut`] of the kept bytes comes first.
    fn reads(&mut self, exited: bool) -> Watch {
        let name = NAMES[self.at];
        let mut interrupted = 0;
        for _ in 0..self.tries {
            if self.shared.stopped.load(Ordering::SeqCst) {
                break;
            }
            let room = self.bound.saturating_add(1) - self.bytes.len();
            let room = room.min(self.chunk.len());
            let error = match (&*self.pipe).read(&mut self.chunk[..room]) {
                Ok(0) => return Watch::Found(Found::End(std::mem::take(&mut self.bytes))),
                Ok(_) if self.shared.stopped.load(Ordering::SeqCst) => break,
                Ok(count) => {
                    let counted = self.due.map_or(count, |due| due.min(count));
                    if let Some(cut) = self.kept(counted) {
                        return Watch::Found(Found::Cut(cut));
                    }
                    if counted < count {
                        return Watch::Found(Found::Held(held(name)));
                    }
                    self.due = self.due.map(|due| due - counted);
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
    /// `kept` requests the larger of twice the capacity and `bytes.len() + count`, capped at the
    /// bound. For standard error, `kept` returns `Cut::Lines` if any byte follows the first
    /// newline; otherwise it returns `Cut::Long` if `bytes.len()` exceeds `bound`.
    fn kept(&mut self, count: usize) -> Option<Cut> {
        let bytes = &mut self.bytes;
        if self.at == 0 {
            if bytes.len() + count > self.bound {
                return Some(Cut::Output);
            }
            if bytes.capacity() - bytes.len() < count {
                let doubled = bytes.capacity().saturating_mul(2).max(bytes.len() + count);
                if bytes
                    .try_reserve_exact(doubled.min(self.bound) - bytes.len())
                    .is_err()
                {
                    return Some(Cut::Read(io::ErrorKind::OutOfMemory.into()));
                }
            }
        }
        bytes.extend_from_slice(&self.chunk[..count]);
        if self.at == 0 {
            return None;
        }
        let first = bytes.iter().position(|&byte| byte == b'\n');
        if first.is_some_and(|first| bytes.len() > first + 1) {
            return Some(Cut::Lines);
        }
        (bytes.len() > self.bound).then_some(Cut::Long)
    }
}

/// The calling thread's side of the capture. `spare` holds each stream's buffers from
/// [`Capture::reserved`] until [`Capture::reading`] hands them to that stream's reader. `open`
/// holds a stream's pipe from its reader's start until the calling thread takes the reader's
/// finding of the pipe's end, whose bytes go to `read`. `cut` retains the first [`Cut`] that stops
/// the capture, and `held` the first [`Found::Held`] reason. `woken` is the peer of
/// [`Shared::wake`] until [`Capture::cancelled`] closes it. Behind [`Capture::reserved`], `tries`
/// is [`TRIES`], `window` is [`WINDOW`], `drain` is [`DRAIN`] and `join` is [`JOIN`].
struct Capture<'a> {
    shared: Arc<Shared>,
    woken: Option<UnixStream>,
    spare: [Option<(Vec<u8>, Vec<u8>)>; 2],
    open: [Option<Arc<File>>; 2],
    ended: [Option<Arc<File>>; 2],
    closer: Option<thread::JoinHandle<()>>,
    spent: Option<mpsc::Sender<Command>>,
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
            woken: Some(woken),
            spare,
            open: [None, None],
            ended: [None, None],
            closer: None,
            spent: None,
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

    /// `piped` makes the tool's two pipes ahead of the spawn, starts a reader on each read end
    /// through [`Capture::reading`], and returns the write ends of standard output and standard
    /// error for the command. It also starts the thread that drops the command, and with it this
    /// process's copies of the write ends, once `start` sends it behind the spawn.
    ///
    /// # Errors
    ///
    /// `piped` returns `Err` with a string containing the I/O error message if pipe creation
    /// fails, or propagates the error from [`Capture::reading`]. The caller then calls
    /// [`Capture::joined`] for a reader that started.
    fn piped(&mut self) -> Result<[OwnedFd; 2], String> {
        let mut piped = |at: usize| {
            let (reader, writer) = io::pipe()
                .map_err(|error| format!("a pipe for the tool's output cannot be made: {error}"))?;
            self.reading(at, OwnedFd::from(reader))?;
            Ok::<_, String>(OwnedFd::from(writer))
        };
        let piped = [piped(0)?, piped(1)?];
        let (spent, taken) = mpsc::channel::<Command>();
        let closes = move || drop(taken.recv());
        match process::blocked(|| thread::Builder::new().spawn(closes)) {
            Ok(Ok(closer)) => (self.closer, self.spent) = (Some(closer), Some(spent)),
            Ok(Err(error)) | Err(error) => {
                return Err(format!(
                    "the closer of the tool's write ends cannot start: {error}"
                ));
            }
        }
        Ok(piped)
    }

    /// `reading` sets `stream`, the read end of the pipe of stream `at`, nonblocking and starts
    /// its reader's thread inside [`process::blocked`], so the thread starts with SIGINT, SIGTERM
    /// and SIGHUP blocked. `reading` retains the thread handle for [`Capture::joined`] even if the
    /// mask's restoration fails.
    ///
    /// # Errors
    ///
    /// `reading` reports a failure to set the pipe nonblocking. It reports both thread-spawn and
    /// signal-mask errors as reader-start failures.
    ///
    /// # Panics
    ///
    /// After setting the pipe nonblocking, `reading` panics if `at` is out of bounds or a prior
    /// call took the buffers that [`Capture::reserved`] holds for stream `at`.
    fn reading(&mut self, at: usize, stream: OwnedFd) -> Result<(), String> {
        nonblocking(stream.as_fd()).map_err(|error| {
            format!("the tool's output cannot be read without blocking: {error}")
        })?;
        let pipe = Arc::new(File::from(stream));
        let (bytes, chunk) = self.spare[at].take().expect("a stream is read once");
        let reader = Reader {
            shared: Arc::clone(&self.shared),
            pipe: Arc::clone(&pipe),
            at,
            bound: self.bound(at),
            bytes,
            chunk,
            tries: self.tries,
            due: None,
        };
        let mut spawned = None;
        let masked = process::blocked(|| {
            spawned = Some(thread::Builder::new().spawn(move || reader.run()));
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

    /// `taken` returns immediately when `woken` is `None`. Otherwise it attempts one read for the
    /// wake bytes that the readers write (two at most, into an eight-byte buffer). After a
    /// successful read, `WouldBlock`, or `Interrupted`, `taken` takes each finding from
    /// [`Shared::found`]: an end moves its bytes to `read` and its pipe's handle from `open` to
    /// `ended`, and `cut` and `held` each keep their first value, standard output's
    /// ahead of standard error's. Any other error of the read is [`Cut::Wake`].
    fn taken(&mut self) {
        let Some(mut woken) = self.woken.as_ref() else {
            return;
        };
        match woken.read(&mut [0; 8]) {
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) => {}
            Err(error) => return self.cut = Some(Cut::Wake(error)),
        }
        let mut found = self.shared.found.lock();
        let found = found
            .as_deref_mut()
            .unwrap_or_else(|poisoned| poisoned.get_mut());
        for (at, found) in found.iter_mut().enumerate() {
            match found.take() {
                None => {}
                Some(Found::End(bytes)) => {
                    self.read[at] = bytes;
                    self.ended[at] = self.open[at].take();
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
    /// at a cut, at a signal `interrupt` records, or once the clock reads `cutoff`. `turn` returns
    /// `false` when the window ends or a stream ends, so the caller immediately rechecks whether
    /// the leader has exited.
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
        let woken = self
            .woken
            .as_ref()
            .map(|woken| (woken.as_fd(), libc::POLLIN));
        ready([Some((self.requester, libc::POLLIN)), woken], Some(timeout))
    }

    /// After the leader exits, `drained` waits in `SLEEP` intervals until it observes that `drain`
    /// has elapsed or the closer has dropped the command, and then publishes the exit to the
    /// readers in [`Shared::exited`]. Each pause of that wait and each later turn runs
    /// [`Capture::watch`] and returns `Ok(())` at a cut or at a signal that `interrupt` records,
    /// which leaves the exit unpublished only if `drained` returns during the initial wait.
    /// Otherwise, if `held` contains a
    /// reader's [`Found::Held`] reason, `drained` returns `Err(reason)`. If `held` is empty,
    /// `drained` checks [`silent`] for each ended stream and [`writerless`] for each open pipe,
    /// and returns `Ok(())` if neither pipe is open and every [`silent`] check succeeds.
    /// A turn then waits in [`Capture::awaited`] with a timeout of `window` or less. The turns end
    /// with a reason that names an open stream once `drain` has passed since the call. A turn
    /// takes the readers' findings ahead of its look at the clock, so an end that both readers
    /// have reported by a turn is clean whatever the clock reads.
    fn drained(&mut self, interrupt: &Interrupt) -> Result<(), String> {
        let begun = Instant::now();
        let closing = |closer: &thread::JoinHandle<()>| !closer.is_finished();
        while self.closer.as_ref().is_some_and(closing) && begun.elapsed() < self.drain {
            if self.watch() || interrupt.recorded().is_some() {
                return Ok(());
            }
            thread::sleep(SLEEP);
        }
        self.shared.exited.store(true, Ordering::SeqCst);
        loop {
            if self.watch() || interrupt.recorded().is_some() {
                return Ok(());
            }
            if let Some(reason) = self.held.take() {
                return Err(reason);
            }
            for (pipe, name) in self.ended.iter().zip(NAMES) {
                if let Some(pipe) = pipe {
                    silent(pipe.as_fd(), name)?;
                }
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

    /// `cancelled` drops the calling thread's handles of the pipes and its sender to the closer,
    /// sets [`Shared::stopped`] and
    /// closes `woken`, in that order. Each reader still holds its own handle when the calling
    /// thread drops its one, so the close that releases a pipe runs on a reader's thread.
    fn cancelled(&mut self) {
        (self.open, self.ended, self.spent) = ([None, None], [None, None], None);
        self.shared.stopped.store(true, Ordering::SeqCst);
        self.woken = None;
    }

    /// `joined` calls [`Capture::cancelled`] and uses one `join` deadline for both readers and the
    /// closer. It
    /// polls at pauses of [`SLEEP`] for each reader's thread to finish and joins each finished
    /// thread. It returns the reasons, joined by `; `, of each reader that is unfinished at the
    /// check after its wait loop or that panicked. `joined` detaches readers still unfinished at
    /// that check. It returns `None` if every present reader joins successfully.
    fn joined(mut self) -> Option<String> {
        self.cancelled();
        let begun = Instant::now();
        let mut left = Vec::new();
        let readers = NAMES.map(|name| format!("reader of the tool's {name}"));
        let closer = (
            self.closer.take(),
            "closer of the tool's write ends".to_owned(),
        );
        for (reader, name) in self.readers.into_iter().zip(readers).chain([closer]) {
            let Some(reader) = reader else {
                continue;
            };
            while !reader.is_finished() && begun.elapsed() < self.join {
                thread::sleep(SLEEP);
            }
            if !reader.is_finished() {
                left.push(format!(
                    "the {name} did not end within {} seconds",
                    self.join.as_secs()
                ));
            } else if reader.join().is_err() {
                left.push(format!("the {name} panicked"));
            }
        }
        (!left.is_empty()).then(|| left.join("; "))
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
