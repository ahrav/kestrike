//! [`start`] runs a program in a session of its own, with its standard input on the null device and
//! each output stream on a pipe to this process, under a limit on the monotonic clock, a bound on
//! standard output and a bound of one line on standard error, and returns at the first [`Ended`]
//! condition. [`report`] writes the outcome to this process's streams.
//!
//! The supervisor holds the leader's `Child` unreaped, as its only waiter, from the spawn to the reap
//! that [`process::stop_group`] makes, so the leader's id names its process group whenever the stop
//! signals it. Every end that follows a spawn goes through that stop: SIGTERM and then SIGKILL to the
//! group in immediate succession, and a reap bounded by [`REAP`]. A descendant that moved to a group
//! or a session of its own is outside the stop.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use crate::json::Integer;
use crate::process::{self, Environment, GroupStop, GroupStopped, Interrupt, Leader, POLL};
use crate::stream::Unbuffered;

/// The exit of every end other than a clean one.
pub const REFUSED: u8 = 125;

/// The opening of the supervisor's line, which tells its exit 125 from a tool's own.
pub const PREFIX: &str = "bounded-start: ";

/// The most bytes of the one line a clean end passes on from standard error, and of the
/// supervisor's own line, each counted with its line feed.
pub const LINE: usize = 4096;

/// The longest wait for the leader's reap behind the group's SIGKILL.
pub const REAP: Duration = Duration::from_secs(10);

const CHUNK: usize = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// The leader exited by itself inside the limit, both streams reached their end inside their
    /// bounds, and the stop reaped the leader.
    Clean {
        code: u8,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    /// A refusal ahead of the spawn, or a spawn that failed: no process of the start is left.
    Refused(String),
    /// Every other end behind a spawn, after the stop of the leader's group.
    Stopped(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bounds {
    /// `None` is a count of seconds past `u64`, which no reading of the clock can take.
    seconds: Option<u64>,
    shown: String,
    bytes: u64,
}

impl Bounds {
    /// `new` takes the limit in whole seconds and the most bytes of standard output. A byte bound
    /// past `u64` is `u64::MAX`.
    ///
    /// # Errors
    ///
    /// `new` returns an error when `seconds <= 0` or `bytes < 0`.
    pub fn new(seconds: &Integer, bytes: &Integer) -> Result<Self, String> {
        let shown = seconds.to_string();
        let seconds = match counted(seconds) {
            Some(Some(0)) | None => return Err(format!("--seconds {shown} is not above zero")),
            Some(seconds) => seconds,
        };
        let Some(bytes) = counted(bytes) else {
            return Err(format!("--bytes {bytes} is below zero"));
        };
        Ok(Self {
            seconds,
            shown,
            bytes: bytes.unwrap_or(u64::MAX),
        })
    }
}

/// `counted` is `None` for a negative value, `Some(None)` for one past `u64`.
fn counted(value: &Integer) -> Option<Option<u64>> {
    let text = value.to_string();
    (!text.starts_with('-')).then(|| text.parse().ok())
}

/// A `Cut` records why the reader stopped ahead of both streams' end.
#[derive(Debug)]
enum Cut {
    Output,
    Lines,
    Long,
    Requester,
    Fault(io::Error),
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
            Self::Fault(error) => format!("a read of the tool's output failed: {error}"),
        }
    }
}

/// `start` runs `program` with `args` in its own session under `bounds`, while `requester` stays
/// open and sends nothing and `interrupt` records no signal. The child keeps this process's
/// environment, working directory and resource limits.
///
/// Ahead of the spawn it refuses an ignored SIGCHLD, a limit that the monotonic clock cannot add to
/// its reading, and a `requester` that polls readable, as at its end or on the null device. That
/// reading starts the limit. [`process::leader_left_by`] waits for the leader until that reading
/// plus the limit, at pauses of at most [`POLL`], and returns early once the reader thread records a
/// [`Cut`] or `interrupt` records a signal.
pub fn start(
    program: &Path,
    args: &[OsString],
    bounds: &Bounds,
    requester: BorrowedFd<'_>,
    interrupt: &Interrupt,
) -> Ended {
    if let Err(reason) = process::refuse_ignored_sigchld() {
        return Ended::Refused(reason);
    }
    let limit = bounds.seconds.map(Duration::from_secs);
    let Some(cutoff) = limit.and_then(|limit| Instant::now().checked_add(limit)) else {
        let shown = &bounds.shown;
        return Ended::Refused(format!(
            "--seconds {shown} lies past the range of the monotonic clock"
        ));
    };
    let mut requested = [watched(requester.as_raw_fd())];
    let polled = loop {
        if let Some(found) = readable(&mut requested, 0).transpose() {
            break found;
        }
    };
    match polled {
        Ok(0) => {}
        Ok(_) => {
            return Ended::Refused("standard input is at its end or holds a byte".to_owned());
        }
        Err(error) => {
            return Ended::Refused(format!("standard input cannot be watched: {error}"));
        }
    }
    match spawned(program, args) {
        Ok(mut child) => supervised(&mut child, bounds, cutoff, requester, interrupt),
        Err(error) => Ended::Refused(format!("the start failed: {error}")),
    }
}

/// `spawned` registers [`process::session`], then [`closed_above_2`], then [`process::exec_last`]
/// directly ahead of the spawn, so the child's last hook runs `execve` on `program`.
fn spawned(program: &Path, args: &[OsString]) -> io::Result<Child> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process::session(&mut command);
    closed_above_2(&mut command);
    process::exec_last(&mut command, Environment::Inherited)?;
    command.spawn()
}

/// `closed_above_2` marks every descriptor above 2 of the child close-on-exec, so the program
/// starts with descriptors 0, 1 and 2 alone. The standard library's pipe that carries an `execve`
/// error to the parent is close-on-exec already and stays open until the `execve`.
fn closed_above_2(command: &mut Command) {
    // SAFETY: the hook runs in the forked child before `exec` and makes one `close_range` system
    // call, which takes three integers, touches no memory and is async-signal-safe; the error path
    // reads `errno` alone.
    unsafe {
        command.pre_exec(|| {
            if libc::close_range(
                3,
                libc::c_uint::MAX,
                libc::CLOSE_RANGE_CLOEXEC as libc::c_int,
            ) == -1
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

fn watched(fd: libc::c_int) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    }
}

/// `readable` polls `fds` once for `timeout` milliseconds, `-1` for none, and returns the count of
/// entries with events, or `None` where a signal interrupted the call. An entry whose descriptor is
/// negative takes no part.
fn readable(fds: &mut [libc::pollfd], timeout: libc::c_int) -> io::Result<Option<usize>> {
    let count = libc::nfds_t::try_from(fds.len()).map_err(io::Error::other)?;
    // SAFETY: `fds` holds `count` initialized entries, which `poll` writes only during the call.
    let found = unsafe { libc::poll(fds.as_mut_ptr(), count, timeout) };
    if let Ok(found) = usize::try_from(found) {
        return Ok(Some(found));
    }
    let error = io::Error::last_os_error();
    if error.kind() == io::ErrorKind::Interrupted {
        return Ok(None);
    }
    Err(error)
}

/// `supervised` reads both streams on a reader thread, waits for the leader on the calling thread,
/// and passes the outcome to [`finished`], which stops the leader's group.
fn supervised(
    child: &mut Child,
    bounds: &Bounds,
    cutoff: Instant,
    requester: BorrowedFd<'_>,
    interrupt: &Interrupt,
) -> Ended {
    let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else {
        return finished(child, Err("the tool's output has no pipe".to_owned()));
    };
    let (out, err) = (
        File::from(OwnedFd::from(out)),
        File::from(OwnedFd::from(err)),
    );
    let (stop, stopper) = match io::pipe() {
        Ok(pipe) => pipe,
        Err(error) => {
            return finished(
                child,
                Err(format!("the reader's stop pipe failed: {error}")),
            );
        }
    };
    let cut = OnceLock::new();
    let streams = Streams {
        out: &out,
        err: &err,
        requester,
        stop: stop.as_fd(),
        bytes: bounds.bytes,
        cut: &cut,
    };
    thread::scope(|scope| {
        let reader = match thread::Builder::new().spawn_scoped(scope, move || streams.read()) {
            Ok(reader) => reader,
            Err(error) => return finished(child, Err(format!("the reader cannot start: {error}"))),
        };
        let ended = || cut.get().is_some() || interrupt.recorded().is_some();
        let waited = process::leader_left_by(child.id(), Some(cutoff), POLL, &ended);
        let outcome = match judged(interrupt, &cut, bounds, waited, [&out, &err]) {
            Some(reason) => Err(reason),
            None => match reader.join() {
                Ok(Some(read)) => Ok(read),
                Ok(None) => Err(cut.get().map_or_else(
                    || "the reader stopped".to_owned(),
                    |cut| cut.reason(bounds.bytes),
                )),
                Err(_) => Err("the reader thread panicked".to_owned()),
            },
        };
        let ended = finished(child, outcome);
        drop(stopper);
        ended
    })
}

/// `judged` takes a signal recorded in `interrupt` first, then a [`Cut`], then the result of the
/// leader's wait, and returns `None` for a leader that exited while both `pipes` poll hung up, as a
/// pipe does once no process holds its write end.
fn judged(
    interrupt: &Interrupt,
    cut: &OnceLock<Cut>,
    bounds: &Bounds,
    waited: io::Result<Leader>,
    pipes: [&File; 2],
) -> Option<String> {
    if let Some(signal) = interrupt.recorded() {
        return Some(format!("took signal {signal}"));
    }
    if let Some(cut) = cut.get() {
        return Some(cut.reason(bounds.bytes));
    }
    match waited {
        Err(error) => Some(format!("the wait for the tool failed: {error}")),
        Ok(Leader::Running) => Some(format!("the limit of {} seconds passed", bounds.shown)),
        Ok(Leader::Reaped) => Some("another waiter reaped the tool".to_owned()),
        Ok(Leader::Exited) => match held_open(pipes) {
            Ok(None) => None,
            Ok(Some(name)) => Some(format!(
                "the tool exited and a process it started holds its {name} open"
            )),
            Err(error) => Some(format!("a read of the tool's output failed: {error}")),
        },
    }
}

/// `held_open` takes the standard output's pipe, then the standard error's, and returns `Ok(None)`
/// when both report that their last writer has closed.
fn held_open(pipes: [&File; 2]) -> io::Result<Option<&'static str>> {
    let mut fds = pipes.map(|pipe| watched(pipe.as_raw_fd()));
    while readable(&mut fds, 0)?.is_none() {}
    let names = ["standard output", "standard error"];
    let open = fds
        .iter()
        .zip(names)
        .find(|(fd, _)| fd.revents & libc::POLLHUP == 0);
    Ok(open.map(|(_, name)| name))
}

/// `finished` stops the leader's group through [`process::stop_group`], whose grace of zero sends
/// the group SIGKILL immediately after SIGTERM. A clean `outcome` is [`Ended::Clean`] only where
/// the reap gives an exit code.
fn finished(child: &mut Child, outcome: Result<(Vec<u8>, Vec<u8>), String>) -> Ended {
    let stop = GroupStop::new(Duration::ZERO, None, Some(REAP), POLL);
    let stopped = process::stop_group(child, &stop);
    let left = match stopped {
        Ok(GroupStopped::Reaped(status)) => return reaped(status, outcome),
        Ok(GroupStopped::Running) => format!(
            "the leader stayed unreaped {} seconds behind the kill",
            REAP.as_secs()
        ),
        Ok(GroupStopped::ReapedElsewhere) => "another waiter reaped the leader".to_owned(),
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

/// The reader's view of the two pipes, the requester's descriptor and the read end of the stop pipe,
/// which polls readable once the supervisor drops the write end.
struct Streams<'a> {
    out: &'a File,
    err: &'a File,
    requester: BorrowedFd<'a>,
    stop: BorrowedFd<'a>,
    bytes: u64,
    cut: &'a OnceLock<Cut>,
}

impl Streams<'_> {
    /// `read` returns both streams once each reached its end inside its bound. It returns `None`
    /// once the stop pipe polls readable, and behind the [`Cut`] it records where the requester's
    /// descriptor polls readable, a stream exceeds its bound, polling or `try_reserve` fails, or a
    /// read returns an error other than `ErrorKind::Interrupted`.
    fn read(self) -> Option<(Vec<u8>, Vec<u8>)> {
        let mut read = [Vec::new(), Vec::new()];
        let mut open = [true, true];
        let mut chunk = vec![0; CHUNK];
        let pipes = [self.out, self.err];
        while open.contains(&true) {
            let pipe = |at: usize| watched(if open[at] { pipes[at].as_raw_fd() } else { -1 });
            let requester = watched(self.requester.as_raw_fd());
            let mut fds = [pipe(0), pipe(1), requester, watched(self.stop.as_raw_fd())];
            match readable(&mut fds, -1) {
                Ok(None) => continue,
                Ok(Some(_)) => {}
                Err(error) => return self.cutting(Cut::Fault(error)),
            }
            if fds[3].revents != 0 {
                return None;
            }
            if fds[2].revents != 0 {
                return self.cutting(Cut::Requester);
            }
            for at in [0, 1] {
                if fds[at].revents == 0 {
                    continue;
                }
                let room = self.room(at, read[at].len()).min(CHUNK);
                let mut stream = pipes[at];
                match stream.read(&mut chunk[..room]) {
                    Ok(0) => open[at] = false,
                    Ok(count) => {
                        if read[at].try_reserve(count).is_err() {
                            let error = io::Error::other("the tool's output cannot be held");
                            return self.cutting(Cut::Fault(error));
                        }
                        read[at].extend_from_slice(&chunk[..count]);
                        if let Some(cut) = self.over(at, &read[at]) {
                            return self.cutting(cut);
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => return self.cutting(Cut::Fault(error)),
                }
            }
        }
        let [stdout, stderr] = read;
        Some((stdout, stderr))
    }

    fn room(&self, at: usize, held: usize) -> usize {
        let bound = if at == 0 {
            usize::try_from(self.bytes).unwrap_or(usize::MAX)
        } else {
            LINE
        };
        bound.saturating_add(1).saturating_sub(held)
    }

    fn over(&self, at: usize, held: &[u8]) -> Option<Cut> {
        if at == 0 {
            let count = u64::try_from(held.len()).unwrap_or(u64::MAX);
            return (count > self.bytes).then_some(Cut::Output);
        }
        let first = held.iter().position(|&byte| byte == b'\n');
        if first.is_some_and(|first| held.len() > first + 1) {
            return Some(Cut::Lines);
        }
        (held.len() > LINE).then_some(Cut::Long)
    }

    fn cutting<T>(&self, cut: Cut) -> Option<T> {
        let _ = self.cut.set(cut);
        None
    }
}

/// `report` writes a clean end's standard error to `err` before its standard output to `out`, and
/// returns the tool's exit code where both writes succeed. For [`Ended::Refused`], [`Ended::Stopped`]
/// or a failed write of a clean end, `report` attempts to write one line of at most [`LINE`] bytes
/// beginning with [`PREFIX`] to `err` and returns [`REFUSED`].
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
