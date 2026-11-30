//! A child that [`bounded`] starts leads a process group of its own and gets `SIGKILL` when the
//! thread that started it ends. The calling thread is the child's one waiter from the start to the
//! return: it reads both streams itself, holds the child unreaped while it signals the child's
//! group, and reaps the child before it returns or panics. The calling thread determines the
//! child's state solely through `waitpid`. The integration tests and the library's unit tests both
//! include this file, so it names the standard library and `libc` alone.

use std::fmt;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{ChildStderr, ChildStdout, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

/// The longest pause between two looks at the child.
const PAUSE: Duration = Duration::from_millis(10);

/// The longest wait for the end of a child whose group got `SIGKILL`.
const REAP: Duration = Duration::from_secs(10);

/// `bounded` starts `command` as a process-group leader and returns its output. The child must
/// exit and close both streams within `limit` of the monotonic clock reading taken before the
/// start. The child gets `SIGKILL` when the thread that started it ends; that signal reaches the
/// direct child alone. When the clock reads past the deadline, `bounded` sends `SIGKILL` to the
/// child's process group.
///
/// # Panics
///
/// `bounded` panics before it starts the child where [`waitable`] fails: the kernel would reap the
/// child, and the group's number could pass to other processes before the kill. It panics where
/// the child cannot start, where a stream cannot be read, and past the limit. Each panic behind the
/// start first sends `SIGKILL` to the child's group while the child stands unreaped, waits up to
/// [`REAP`] for the child's end, closes both streams, and says what that cleanup did.
pub(crate) fn bounded(command: Command, limit: Duration) -> Output {
    bounded_by(command, limit, &Instant::now)
}

/// `bounded_by` is [`bounded`] with `now` as its clock for the limit. It reads `now` once before it
/// starts the child. If `checked_add(limit)` yields a deadline, `bounded_by` reads `now` after each
/// turn's stream read and any child probe. `bounded_by` returns a probed exit status when the
/// deadline is unrepresentable or the turn's reading is at or before the deadline. The wait for a
/// killed child's end runs on the monotonic clock.
pub(crate) fn bounded_by(
    mut command: Command,
    limit: Duration,
    now: &dyn Fn() -> Instant,
) -> Output {
    let shown = format!("{command:?}");
    if let Err(reason) = waitable() {
        panic!("{shown} is not started: {reason}");
    }
    let deadline = now().checked_add(limit);
    let (mut held, mut streams) = Held::start(&mut command);
    loop {
        let looked = streams.read(PAUSE).and_then(|()| match streams.ended() {
            true => held.probe(),
            false => Ok(None),
        });
        let late = deadline.is_some_and(|deadline| now() > deadline);
        let reason = match (looked, late) {
            (Err(error), _) => format!("was not read to its end: {error}"),
            (Ok(_), true) => format!("ran past {limit:?}"),
            (Ok(Some(status)), false) => {
                return Output {
                    status,
                    stdout: streams.stdout,
                    stderr: streams.stderr,
                };
            }
            (Ok(None), false) => continue,
        };
        let cleanup = held.stop();
        drop(streams);
        panic!("{shown} {reason}; {cleanup}");
    }
}

/// `at_parent_death` makes the child that `command` starts get `SIGKILL` when the thread that
/// starts it ends. A child whose parent is no longer the process that started it fails its start.
fn at_parent_death(command: &mut Command) {
    let parent = libc::pid_t::try_from(std::process::id()).expect("a process id fits");
    // `prctl` reads its four variadic operands as `unsigned long` values.
    let death = libc::c_ulong::try_from(libc::SIGKILL).expect("a signal number fits");
    let unused: libc::c_ulong = 0;
    // SAFETY: Between fork and exec, the closure uses the system calls `prctl` and `getppid`,
    // which are async-signal-safe and touch no memory of the parent.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, death, unused, unused, unused) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
}

/// Only the starting thread waits for the child by PID. The id names the child, and its negation
/// the child's group, until [`Held::probe`] reads the child's end. Dropping a `Held` that neither
/// ended nor was stopped runs [`Held::stop`], so a panic between the start and the return triggers
/// an attempt to send `SIGKILL` to the child's group.
struct Held {
    id: libc::pid_t,
    ended: Option<ExitStatus>,
    stopped: bool,
}

impl Held {
    /// `start` starts `command` as the leader of a new process group with standard input connected
    /// to `/dev/null` and both output streams piped.
    ///
    /// # Panics
    ///
    /// The child cannot start.
    fn start(command: &mut Command) -> (Self, Streams) {
        at_parent_death(command);
        let mut child = command
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the binary starts");
        let held = Self {
            id: libc::pid_t::try_from(child.id()).expect("a process id fits"),
            ended: None,
            stopped: false,
        };
        let streams = Streams {
            out: child.stdout.take(),
            err: child.stderr.take(),
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        (held, streams)
    }

    /// `probe` returns the cached exit status if present. Otherwise, it polls `waitpid` once. A
    /// report of an exit or of a death by signal reaps the child and is its end. A report of a stop
    /// or of a continuation, which a traced child gives, leaves the child standing and returns
    /// `None`.
    ///
    /// # Errors
    ///
    /// `waitpid` fails with an error other than `EINTR`.
    fn probe(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.ended.is_some() {
            return Ok(self.ended);
        }
        let mut report = 0;
        // SAFETY: `waitpid` writes the report into a local of this frame, and `id` names this
        // thread's unreaped child.
        let reported = unsafe { libc::waitpid(self.id, &mut report, libc::WNOHANG) };
        if reported == -1 {
            let error = io::Error::last_os_error();
            return match error.kind() {
                io::ErrorKind::Interrupted => Ok(None),
                _ => Err(error),
            };
        }
        if reported == self.id {
            let status = ExitStatus::from_raw(report);
            if status.code().is_some() || status.signal().is_some() {
                self.ended = Some(status);
            }
        }
        Ok(self.ended)
    }

    /// `stop` sends `SIGKILL` to the child's group while the child stands unreaped, then probes the
    /// child immediately. Each `Ok(None)` probe triggers a [`PAUSE`] sleep and another probe if
    /// elapsed time is below [`REAP`]. Otherwise, `stop` records the probe result.
    fn stop(&mut self) -> Cleanup {
        self.stopped = true;
        if let Some(status) = self.ended {
            return Cleanup {
                killed: None,
                reaped: Ok(Some(status)),
            };
        }
        // SAFETY: `kill` takes a process group and a signal number and touches no memory of this
        // process. The group's leader stands unreaped and SIGCHLD was waitable at the start, so
        // the group is this child's while this thread is the leader's one waiter.
        let killed = match unsafe { libc::kill(-self.id, libc::SIGKILL) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        };
        let begun = Instant::now();
        let reaped = loop {
            match self.probe() {
                Ok(None) if begun.elapsed() < REAP => std::thread::sleep(PAUSE),
                probed => break probed,
            }
        };
        Cleanup {
            killed: Some(killed),
            reaped,
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if self.ended.is_none() && !self.stopped {
            let _ = self.stop();
        }
    }
}

/// A stream is `None` once a read of it returned 0 bytes, and dropping a `Streams` closes each
/// stream that stands open.
struct Streams {
    out: Option<ChildStdout>,
    err: Option<ChildStderr>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// The most polls of one [`Streams::read`].
const ROUNDS: usize = 64;

impl Streams {
    fn ended(&self) -> bool {
        self.out.is_none() && self.err.is_none()
    }

    /// `read` polls the open streams, for up to `pause` in its first round and without waiting in
    /// each later one, and reads once from each stream a poll reports, so a read returns at once.
    /// It returns after a poll that reports neither stream, after [`ROUNDS`] polls, or once both
    /// streams have ended; where both had ended at the call it sleeps for `pause` first.
    ///
    /// # Errors
    ///
    /// A poll or a read fails with an error other than `EINTR`.
    fn read(&mut self, pause: Duration) -> io::Result<()> {
        if self.ended() {
            std::thread::sleep(pause);
            return Ok(());
        }
        let mut wait = libc::c_int::try_from(pause.as_millis()).unwrap_or(libc::c_int::MAX);
        for _ in 0..ROUNDS {
            let entry = |descriptor: Option<i32>| libc::pollfd {
                fd: descriptor.unwrap_or(-1),
                events: libc::POLLIN,
                revents: 0,
            };
            let mut polled = [
                entry(self.out.as_ref().map(AsRawFd::as_raw_fd)),
                entry(self.err.as_ref().map(AsRawFd::as_raw_fd)),
            ];
            // SAFETY: `polled` holds two initialized records and outlives the call, which writes
            // each record's `revents` alone. `poll` skips a record whose descriptor is negative.
            if unsafe { libc::poll(polled.as_mut_ptr(), 2, wait) } == -1 {
                let error = io::Error::last_os_error();
                return match error.kind() {
                    io::ErrorKind::Interrupted => Ok(()),
                    _ => Err(error),
                };
            }
            if polled[0].revents != 0 {
                read_once(&mut self.out, &mut self.stdout)?;
            }
            if polled[1].revents != 0 {
                read_once(&mut self.err, &mut self.stderr)?;
            }
            if self.ended() || (polled[0].revents == 0 && polled[1].revents == 0) {
                break;
            }
            wait = 0;
        }
        Ok(())
    }
}

/// `read_once` appends the bytes of one read of `stream` to `bytes`, and sets `stream` to `None`
/// where the read returned 0 bytes.
fn read_once(stream: &mut Option<impl Read>, bytes: &mut Vec<u8>) -> io::Result<()> {
    let Some(open) = stream else {
        return Ok(());
    };
    let mut chunk = [0; 8192];
    match open.read(&mut chunk) {
        Ok(0) => *stream = None,
        Ok(count) => bytes.extend_from_slice(&chunk[..count]),
        Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

/// What [`Held::stop`] did. `killed` is `None` where the child had ended before the stop and no
/// signal was sent, else the result of the `SIGKILL` to the child's group. `reaped` is the last
/// probe of the child: its end, `None` for a child that still stood once [`REAP`] had passed, or
/// the error of a failed wait.
pub(crate) struct Cleanup {
    pub(crate) killed: Option<io::Result<()>>,
    pub(crate) reaped: io::Result<Option<ExitStatus>>,
}

impl fmt::Display for Cleanup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.killed {
            None => write!(f, "its group got no signal")?,
            Some(Ok(())) => write!(f, "its group got SIGKILL")?,
            Some(Err(error)) => write!(f, "the SIGKILL to its group failed ({error})")?,
        }
        match &self.reaped {
            Ok(Some(status)) => write!(f, ", and the child was reaped: {status}"),
            Ok(None) => write!(f, ", and the child stood unreaped after {REAP:?}"),
            Err(error) => write!(f, ", and the wait for the child failed: {error}"),
        }
    }
}

/// `waitable` rejects a `SIGCHLD` action with handler `SIG_IGN` or flag `SA_NOCLDWAIT` because the
/// kernel reaps children on exit in either case.
pub(crate) fn waitable() -> Result<(), String> {
    // SAFETY: all-zero bytes are a valid `sigaction`. With a null new action, `sigaction` preserves
    // the installed action and copies it into `current`, a local owned by the block.
    let current = unsafe {
        let mut current: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut current) != 0 {
            let error = io::Error::last_os_error();
            return Err(format!("the action of SIGCHLD cannot be read: {error}"));
        }
        current
    };
    if current.sa_sigaction == libc::SIG_IGN {
        Err("SIGCHLD is ignored, so the kernel reaps the child".to_owned())
    } else if current.sa_flags & libc::SA_NOCLDWAIT != 0 {
        Err("SIGCHLD carries SA_NOCLDWAIT, so the kernel reaps the child".to_owned())
    } else {
        Ok(())
    }
}
