//! Runs one child under a time limit, with an optional input on its standard input and both output
//! streams captured whole.

use std::collections::TryReserveError;
use std::ffi::OsStr;
use std::fmt;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::path::Path;
use std::process::{
    Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Output, Stdio,
};
use std::thread;
use std::time::{Duration, Instant};

use crate::environ::{self, Environ};
use crate::hit_gate::Refusal;
use crate::process::{Overlong, refuse_ignored_sigchld};
use crate::text::{text, try_format, try_text};

/// `Ended` is the outcome of one start under a limit.
#[derive(Debug)]
pub(crate) enum Ended {
    /// Both output streams reached their end and a look at the child's status found it ended, each
    /// before a clock reading reached the limit. The child can exit after the deadline because the
    /// wait checks its status before reading the clock.
    Exited(Output),
    /// The variant carries the spawn error, or the `InvalidInput` error of `environ::check` for a
    /// name that contains `=` after its first byte.
    Unstarted(io::Error),
    /// A clock reading reached the limit while a stream was open or before a look found the child
    /// ended. The variant carries the status that `stopped` returned.
    Passed(#[cfg_attr(not(test), expect(dead_code))] ExitStatus),
}

#[cfg(test)]
type Look = Box<dyn FnMut(u32) -> Option<io::Error>>;

#[cfg(test)]
thread_local! {
    /// `ended` calls the installed hook on its own thread with the child's process id before
    /// `waitid`. When the hook returns an error, `ended` returns it; otherwise `ended` calls `waitid`.
    pub(super) static LOOKING: std::cell::RefCell<Option<Look>> =
        const { std::cell::RefCell::new(None) };
}

/// Linux's `PIPE_BUF`: a pipe whose poll reports room takes a write of this size whole.
const SLICE: usize = libc::PIPE_BUF;

const CHUNK: usize = 32 * 1024;

const FIRST_PAUSE: Duration = Duration::from_micros(500);
const LAST_PAUSE: Duration = Duration::from_millis(50);

/// `output_within` starts `program` with `args` in `directory`, using only the variables in `environ`.
/// With `input` the child's standard input is a pipe that takes those bytes and
/// then closes; with `None`, the null device. Both output streams are pipes read to their end.
///
/// The limit counts on [`Instant`] from the instant the spawn returns and covers the write of the input,
/// the end of both streams and the child's exit, so a descendant that holds a stream open holds the call
/// until the limit, also when the child itself has exited: the call then returns [`Ended::Passed`]
/// with the child's exit status. At the limit the call closes its pipes. If `ended` reports a running
/// child or an error other than `ECHILD`, `killed` attempts to send SIGKILL to the child alone and waits for
/// it with no bound. A write that fails because the child closed its input or exited ends the input, and
/// the call goes on reading. Once both streams have ended, each turn of the wait asks whether the child
/// has ended before it reads the clock, so an exit seen in the turn that reaches the limit is returned
/// as [`Ended::Exited`].
///
/// Signaling the child by its process id requires the call to be the child's one waiter. When
/// `environ::check` returns an error, the call returns [`Ended::Unstarted`] before the spawn, and when
/// `refuse_ignored_sigchld` does, a [`Refusal::fault`]. That check reads SIGCHLD's action once,
/// directly before the spawn: until the child is reaped, the caller keeps SIGCHLD at its default
/// disposition or at a handler, and keeps `SA_NOCLDWAIT` clear in both cases. A write to a closed input returns an error when the
/// process ignores SIGPIPE (Rust's default before `main`).
///
/// If adding `limit` to the first clock reading overflows [`Instant`], the call runs without a deadline.
///
/// # Errors
///
/// After the spawn, the call returns a [`Refusal::fault`] when a pipe cannot be set nonblocking, for a
/// failed poll or read of a pipe, for a failed write of the input unless the child closed its input
/// or exited, for output that cannot be held in memory, for a failed kill, and for a failed look at
/// the child's status or a failed wait. A look that fails with `ECHILD` returns its fault
/// immediately.
pub(crate) fn output_within<S: AsRef<OsStr>>(
    program: &OsStr,
    args: &[S],
    directory: &Path,
    environ: &Environ,
    input: Option<&[u8]>,
    limit: Duration,
) -> Result<Ended, Refusal> {
    within(
        program,
        args,
        directory,
        environ,
        input,
        limit,
        Instant::now,
    )
}

/// `within` is [`output_within`] on the clock `now`, read first after the spawn returns.
fn within<S: AsRef<OsStr>>(
    program: &OsStr,
    args: &[S],
    directory: &Path,
    environ: &Environ,
    input: Option<&[u8]>,
    limit: Duration,
    now: impl FnMut() -> Instant,
) -> Result<Ended, Refusal> {
    if let Err(error) = environ::check(environ) {
        return Ok(Ended::Unstarted(error));
    }
    let start = |streams: &dyn Fn(&mut Command)| {
        crate::process::spawned(program, environ, Overlong::Refused, &mut |command| {
            streams(command.args(args).current_dir(directory));
            Ok(())
        })
    };
    run(start, program, input, limit, now)
}

/// `command_within` applies the stream and deadline handling of [`output_within`] to `git args`,
/// started through `git::git_spawned` in `environ` and the caller's working directory, and gives
/// the child the null device as its standard input. The caller must maintain the conditions of
/// [`output_within`] until the call returns: the call is the child's one waiter, and SIGCHLD
/// stays at its default disposition or at a handler, with `SA_NOCLDWAIT` clear in both cases. The
/// caller also checks the names of `environ`, as `environ::check` does for [`output_within`].
///
/// # Errors
///
/// `command_within` returns the same faults as [`output_within`]. Each fault names the program `git`.
pub(crate) fn command_within<S: AsRef<OsStr>>(
    environ: &Environ,
    args: &[S],
    limit: Duration,
) -> Result<Ended, Refusal> {
    let start = |streams: &dyn Fn(&mut Command)| {
        crate::git::git_spawned(environ, |git| {
            streams(git.args(args));
            Ok(())
        })
    };
    run(start, OsStr::new("git"), None, limit, Instant::now)
}

/// The runner calls `startable` to check SIGCHLD before it starts `program`.
///
/// # Errors
///
/// Under a disposition `refuse_ignored_sigchld` refuses, `startable` returns a fault naming
/// `program` with that function's sentence, because the runner cannot read the child's exit status.
pub(super) fn startable(program: &OsStr) -> Result<(), Refusal> {
    refuse_ignored_sigchld()
        .map_err(|reason| Refusal::fault(text!("`", program, "` is not started: ", reason)))
}

fn run(
    start: impl FnOnce(&dyn Fn(&mut Command)) -> io::Result<Child>,
    program: &OsStr,
    input: Option<&[u8]>,
    limit: Duration,
    mut now: impl FnMut() -> Instant,
) -> Result<Ended, Refusal> {
    let streams = |command: &mut Command| {
        command
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    };
    startable(program)?;
    let mut child = match start(&streams) {
        Ok(child) => child,
        Err(error) => return Ok(Ended::Unstarted(error)),
    };
    let deadline = now().checked_add(limit);
    let pipes = Pipes::of(&mut child, input.unwrap_or_default());
    let drained = match pipes.nonblocking() {
        Ok(()) => pipes.drain(program, deadline, &mut now),
        Err(error) => {
            drop(pipes);
            Drained::Failed(fault(
                program,
                "its pipes cannot be set nonblocking",
                &error,
            ))
        }
    };
    let (stdout, stderr) = match drained {
        Drained::Ended(stdout, stderr) => (stdout, stderr),
        Drained::Passed => return stopped(&mut child, program).map(Ended::Passed),
        Drained::Failed(fault) => {
            return Err(match stopped(&mut child, program) {
                Ok(_) => fault,
                Err(stop) => joined(&fault, &stop),
            });
        }
    };
    let mut pause = FIRST_PAUSE;
    loop {
        match ended(&child) {
            Ok(true) => {
                let status = child.wait().map_err(|error| unwaited(program, &error))?;
                return Ok(Ended::Exited(Output {
                    status,
                    stdout,
                    stderr,
                }));
            }
            Ok(false) => {}
            Err(error) => return Err(unlooked(&mut child, program, &error)),
        }
        let left = deadline.map(|deadline| deadline.saturating_duration_since(now()));
        if left == Some(Duration::ZERO) {
            return stopped(&mut child, program).map(Ended::Passed);
        }
        thread::sleep(left.map_or(pause, |left| pause.min(left)));
        pause = (pause * 2).min(LAST_PAUSE);
    }
}

fn stopped(child: &mut Child, program: &OsStr) -> Result<ExitStatus, Refusal> {
    match ended(child) {
        Ok(true) => child.wait().map_err(|error| unwaited(program, &error)),
        Ok(false) => killed(child, program),
        Err(error) => Err(unlooked(child, program, &error)),
    }
}

/// `killed` sends SIGKILL, then waits with no timeout, whether or not the kill succeeded.
fn killed(child: &mut Child, program: &OsStr) -> Result<ExitStatus, Refusal> {
    let killed = child
        .kill()
        .map_err(|error| fault(program, "it cannot be killed", &error));
    let waited = child.wait().map_err(|error| unwaited(program, &error));
    match (killed, waited) {
        (Ok(()), waited) => waited,
        (Err(kill), Ok(_)) => Err(kill),
        (Err(kill), Err(wait)) => Err(joined(&kill, &wait)),
    }
}

/// `unlooked` reports `error` as a child-status fault. On `ECHILD`, `unlooked` returns the status
/// fault immediately because the process ID is outside the caller's set of waitable children. After
/// any other error the child may still run, so `unlooked` calls `killed` and appends any fault it
/// returns.
fn unlooked(child: &mut Child, program: &OsStr, error: &io::Error) -> Refusal {
    let look = unwaited(program, error);
    if error.raw_os_error() == Some(libc::ECHILD) {
        return look;
    }
    match killed(child, program) {
        Ok(_) => look,
        Err(stop) => joined(&look, &stop),
    }
}

fn joined(first: &Refusal, then: &Refusal) -> Refusal {
    Refusal::fault(text!(first.sentence(), "; ", then.sentence()))
}

/// `ended` reports whether the child has exited or died by a signal and leaves it unreaped, so `Child`
/// reaps it only after its end. A child that a signal stopped reads as running.
fn ended(child: &Child) -> io::Result<bool> {
    #[cfg(test)]
    if let Some(error) =
        LOOKING.with_borrow_mut(|hook| hook.as_mut().and_then(|hook| hook(child.id())))
    {
        return Err(error);
    }
    loop {
        // SAFETY: all-zero bytes are a valid `siginfo_t`, and `info` outlives the call.
        let (found, info) = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            let found = libc::waitid(libc::P_PID, child.id(), &mut info, options);
            (found, info)
        };
        if found == 0 {
            let ends = [libc::CLD_EXITED, libc::CLD_KILLED, libc::CLD_DUMPED];
            return Ok(info.si_signo != 0 && ends.contains(&info.si_code));
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn unwaited(program: &OsStr, error: &io::Error) -> Refusal {
    fault(program, "it cannot be waited for", error)
}

fn fault(program: &OsStr, what: &str, error: &dyn fmt::Display) -> Refusal {
    Refusal::fault(text!("`", program, "`: ", what, ": ", error.to_string()))
}

/// The fault of output that the allocator refuses room for, `` `<program>`: its output cannot be
/// held: <error> ``, built with fallible reservations alone: it is [`Refusal::unfit`] where the
/// allocator refuses the sentence as well.
fn unheld(program: &OsStr, error: &TryReserveError) -> Refusal {
    let sentence = try_format(format_args!("{error}"))
        .and_then(|error| try_text!("`", program, "`: its output cannot be held: ", error));
    Refusal::unreserved(sentence)
}

enum Drained {
    Ended(Vec<u8>, Vec<u8>),
    Passed,
    Failed(Refusal),
}

struct Pipes<'a> {
    stdin: Option<ChildStdin>,
    input: &'a [u8],
    stdout: Option<ChildStdout>,
    stderr: Option<ChildStderr>,
    out: Vec<u8>,
    err: Vec<u8>,
}

impl<'a> Pipes<'a> {
    fn of(child: &mut Child, input: &'a [u8]) -> Self {
        Self {
            stdin: child.stdin.take().filter(|_| !input.is_empty()),
            input,
            stdout: child.stdout.take(),
            stderr: child.stderr.take(),
            out: Vec::new(),
            err: Vec::new(),
        }
    }

    /// `nonblocking` sets `O_NONBLOCK` on this call's end of each pipe. If a read or a write would block
    /// after `poll` reports readiness, it returns `WouldBlock`, and `drain` checks the deadline on its next
    /// iteration.
    fn nonblocking(&self) -> io::Result<()> {
        let ends = [
            self.stdin.as_ref().map(AsFd::as_fd),
            self.stdout.as_ref().map(AsFd::as_fd),
            self.stderr.as_ref().map(AsFd::as_fd),
        ];
        ends.into_iter().flatten().try_for_each(nonblocking)
    }

    /// `drain` takes `self` by value, so each pipe still open closes when it returns.
    fn drain(
        mut self,
        program: &OsStr,
        deadline: Option<Instant>,
        now: &mut impl FnMut() -> Instant,
    ) -> Drained {
        let mut chunk = Vec::new();
        if let Err(error) = chunk.try_reserve_exact(CHUNK) {
            return Drained::Failed(unheld(program, &error));
        }
        chunk.resize(CHUNK, 0);
        while self.stdin.is_some() || self.stdout.is_some() || self.stderr.is_some() {
            let left = deadline.map(|deadline| deadline.saturating_duration_since(now()));
            if left == Some(Duration::ZERO) {
                return Drained::Passed;
            }
            let mut polled = [
                watched(self.stdin.as_ref().map(AsRawFd::as_raw_fd), libc::POLLOUT),
                watched(self.stdout.as_ref().map(AsRawFd::as_raw_fd), libc::POLLIN),
                watched(self.stderr.as_ref().map(AsRawFd::as_raw_fd), libc::POLLIN),
            ];
            let timeout = left.map_or(-1, milliseconds);
            // SAFETY: `polled` is an initialized array of three `pollfd` that outlives the call, and the
            // count passed is its length.
            let ready = unsafe { libc::poll(polled.as_mut_ptr(), 3, timeout) };
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Drained::Failed(fault(program, "its pipes cannot be polled", &error));
            }
            if deadline.is_some_and(|deadline| now() >= deadline) {
                return Drained::Passed;
            }
            let step = self
                .write(polled[0].revents)
                .map_err(|error| fault(program, "its input cannot be written", &error))
                .and_then(|()| {
                    let into = &mut self.out;
                    read(
                        &mut self.stdout,
                        into,
                        polled[1].revents,
                        program,
                        &mut chunk,
                    )
                })
                .and_then(|()| {
                    let into = &mut self.err;
                    read(
                        &mut self.stderr,
                        into,
                        polled[2].revents,
                        program,
                        &mut chunk,
                    )
                });
            if let Err(fault) = step {
                return Drained::Failed(fault);
            }
        }
        Drained::Ended(self.out, self.err)
    }

    fn write(&mut self, revents: libc::c_short) -> io::Result<()> {
        let Some(stdin) = self.stdin.as_mut().filter(|_| revents != 0) else {
            return Ok(());
        };
        let slice = &self.input[..self.input.len().min(SLICE)];
        match stdin.write(slice) {
            Ok(written) => self.input = &self.input[written..],
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => self.input = &[],
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) => {}
            Err(error) => return Err(error),
        }
        if self.input.is_empty() {
            self.stdin = None;
        }
        Ok(())
    }
}

fn read(
    stream: &mut Option<impl Read>,
    into: &mut Vec<u8>,
    revents: libc::c_short,
    program: &OsStr,
    chunk: &mut [u8],
) -> Result<(), Refusal> {
    let Some(reader) = stream.as_mut().filter(|_| revents != 0) else {
        return Ok(());
    };
    match reader.read(chunk) {
        Ok(0) => *stream = None,
        Ok(count) => {
            into.try_reserve(count)
                .map_err(|error| unheld(program, &error))?;
            into.extend_from_slice(&chunk[..count]);
        }
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
            ) => {}
        Err(error) => return Err(fault(program, "its output cannot be read", &error)),
    }
    Ok(())
}

fn nonblocking(end: BorrowedFd<'_>) -> io::Result<()> {
    let fd = end.as_raw_fd();
    // SAFETY: `end` borrows an open descriptor for the whole call, and `F_GETFL` returns its flags as an
    // integer.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `end` keeps `fd` open, and `F_SETFL` takes its flags as an integer.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// A descriptor of `-1` makes `poll` pass the entry over, which stands for a pipe already closed.
fn watched(descriptor: Option<i32>, events: libc::c_short) -> libc::pollfd {
    libc::pollfd {
        fd: descriptor.unwrap_or(-1),
        events,
        revents: 0,
    }
}

fn milliseconds(left: Duration) -> libc::c_int {
    libc::c_int::try_from(left.as_nanos().div_ceil(1_000_000)).unwrap_or(libc::c_int::MAX)
}

#[cfg(test)]
#[path = "child_tests.rs"]
pub(super) mod tests;
