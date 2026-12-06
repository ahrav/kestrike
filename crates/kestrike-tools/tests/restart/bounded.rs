//! A child that [`bounded`] starts leads a process group of its own and gets `SIGKILL` when the
//! thread that started it ends. The calling thread is the child's one waiter from the start to the
//! return: it reads both streams itself, holds the child unreaped while it signals the child's
//! group, and reaps the child before it returns or panics. The calling thread determines the
//! child's state solely through `waitid` and `waitpid`. The integration tests and the library's
//! unit tests both include this file and `sigchld.rs`.

use std::fmt;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use super::sigchld::waitable;

/// The longest pause between two looks at the child.
const PAUSE: Duration = Duration::from_millis(10);

/// The longest wait for the end of a child whose group got `SIGKILL`.
const REAP: Duration = Duration::from_secs(10);

/// `bounded` starts `command` as a process-group leader and returns its output. The child must
/// exit and close both streams within `limit` of the monotonic clock reading taken before the
/// start. The child gets `SIGKILL` when the thread that started it ends; that signal reaches the
/// direct child alone. When the clock reads past the deadline, `bounded` stops the run through
/// [`Held::kill`]. `bounded` compares the clock with the deadline once `spawn` has returned, so a
/// start that stays inside `spawn` runs without a bound. `bounded` needs a kernel that opens a
/// process descriptor for the child (`pidfd_open`) and looks at the child through it (`waitid`
/// with `P_PIDFD`).
///
/// # Panics
///
/// `bounded` panics before it starts the child where [`waitable`] fails: the kernel would reap the
/// child, and the group's number could pass to other processes before the kill. It panics before
/// the start where the clock cannot represent the deadline, and where the child cannot start. It
/// panics where a stream cannot be read, where a wait for the child fails, and past the limit.
/// It panics where the child's process descriptor cannot be opened, a full descriptor table
/// (`EMFILE`, `ENFILE`) included, and where a look through it fails with an error other than
/// `ECHILD`: it then stops the child and its group by the child's id. Each of these panics says
/// what [`Held::kill`] and [`Held::reaped_within`] did.
pub(crate) fn bounded(command: Command, limit: Duration) -> Output {
    bounded_by(command, limit, &Instant::now)
}

/// `bounded_by` is [`bounded`] with `now` as its clock for the limit. It reads `now` once before it
/// starts the child. A stream error or recorded wait failure ends the loop before its clock check.
/// After a successful read, the loop checks whether the child has exited only if both streams have
/// ended, then reads `now` if the wait check recorded no failure. A turn whose reading is at or
/// before the deadline returns output only if both streams have ended, the child has exited, and
/// `held.reap()` yields a status. When the clock reads past the deadline, `bounded_by` calls
/// [`Held::kill`], closes both streams and then calls [`Held::reaped_within`] with [`REAP`].
pub(crate) fn bounded_by(command: Command, limit: Duration, now: &dyn Fn() -> Instant) -> Output {
    bounded_with(command, limit, now, &watch)
}

/// `bounded_with` is [`bounded_by`] with `open` as the call that opens the child's pidfd. Where
/// `open` fails, or a look through the descriptor it returned fails with an error other than
/// `ECHILD`, the run ends at once: [`Held::kill`] and [`Held::reaped_within`] stop the child by
/// its id, and the panic names the error.
pub(super) fn bounded_with(
    mut command: Command,
    limit: Duration,
    now: &dyn Fn() -> Instant,
    open: &dyn Fn(libc::pid_t) -> io::Result<OwnedFd>,
) -> Output {
    let shown = format!("{command:?}");
    if let Err(reason) = waitable() {
        panic!("{shown} is not started: {reason}");
    }
    let Some(deadline) = now().checked_add(limit) else {
        panic!("{shown} is not started: the clock cannot represent a deadline {limit:?} ahead");
    };
    let (mut held, mut streams) = Held::start(&mut command, open);
    let mut unread = streams.nonblocking().err();
    let unwatched = |held: &Held| {
        let gave = held.watch.as_ref().err();
        gave.map(|error| format!("is not supervised: its process descriptor gave {error}"))
    };
    let reason = loop {
        if let Some(reason) = unwatched(&held) {
            break reason;
        }
        if let Some(error) = unread.take().or_else(|| streams.read(PAUSE).err()) {
            break format!("was not read to its end: {error}");
        }
        let ended = streams.ended() && held.ended();
        if held.lost.is_some() {
            break "was not waited for".to_owned();
        }
        if now() > deadline {
            break format!("ran past {limit:?}");
        }
        if ended && let Some(status) = held.reap() {
            return Output {
                status,
                stdout: streams.stdout,
                stderr: streams.stderr,
            };
        }
    };
    let killed = held.kill();
    drop(streams);
    let reaped = held.reaped_within(REAP);
    let reason = unwatched(&held).unwrap_or(reason);
    panic!("{shown} {reason}; {}", Cleanup { killed, reaped });
}

/// `watch` opens a pidfd for the process `id`. The kernel sets close-on-exec on it. Between
/// `spawn` and this open the calling thread is the child's one waiter and [`waitable`] has held
/// that SIGCHLD keeps the child's status, so the child stands unreaped and the id names it.
pub(super) fn watch(id: libc::pid_t) -> io::Result<OwnedFd> {
    // SAFETY: `pidfd_open` takes a process id and a flags word and touches no memory.
    let opened = unsafe { libc::syscall(libc::SYS_pidfd_open, id, 0) };
    match i32::try_from(opened) {
        // SAFETY: the call returned a descriptor that this value alone owns.
        Ok(descriptor) if descriptor >= 0 => Ok(unsafe { OwnedFd::from_raw_fd(descriptor) }),
        _ => Err(io::Error::last_os_error()),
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
/// the child's group, while the child stands unreaped and no wait for it has failed. `lost` holds
/// the error of a failed wait: from then on the id may name another process, so `Held` sends no
/// signal and waits no more. `watch` is a pidfd opened while the child stood unreaped, so it names
/// the child whatever process the id comes to name. Where the open failed, or a look through the
/// pidfd failed with an error other than `ECHILD`, `watch` holds the error, and the stop that
/// ends such a run goes by the child's id. Dropping a `Held` runs [`Held::kill`], and [`Held::reaped_within`] where that sent
/// its signals, so a panic between the start and the return stops a child that the recheck of
/// [`Held::kill`] reads unreaped. The `Held` owns the child before `open` runs, so a panic of
/// `open` stops the child by its id.
struct Held {
    child: Child,
    watch: io::Result<OwnedFd>,
    done: bool,
    lost: Option<io::Error>,
}

impl Held {
    /// `start` starts `command` as the leader of a new process group with standard input connected
    /// to `/dev/null` and both output streams piped, and takes the child's pidfd from `open`.
    ///
    /// # Panics
    ///
    /// The child cannot start.
    fn start(
        command: &mut Command,
        open: &dyn Fn(libc::pid_t) -> io::Result<OwnedFd>,
    ) -> (Self, Streams) {
        at_parent_death(command);
        let mut child = command
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the binary starts");
        let streams = Streams {
            out: child.stdout.take(),
            err: child.stderr.take(),
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        let mut held = Self {
            child,
            watch: Err(io::ErrorKind::Unsupported.into()),
            done: false,
            lost: None,
        };
        held.watch = open(held.id());
        (held, streams)
    }

    fn id(&self) -> libc::pid_t {
        libc::pid_t::try_from(self.child.id()).expect("a process id fits")
    }

    fn failed(&mut self, error: io::Error) {
        if error.kind() != io::ErrorKind::Interrupted {
            self.done = true;
            self.lost = Some(error);
        }
    }

    /// `ended` returns `true` where the child has exited or died by a signal and stands unreaped.
    /// `WNOWAIT` keeps that report for [`Held::reap`]. A report of a stop or of a continuation,
    /// which a traced child gives, returns `false`, and so does a child that is `done`. The look
    /// goes through `watch` where it holds a pidfd, and by the child's id otherwise. A look
    /// through the pidfd that fails with an error other than `ECHILD` puts the error into `watch`.
    fn ended(&mut self) -> bool {
        if self.done {
            return false;
        }
        let (kind, id) = match &self.watch {
            Ok(watch) => (libc::P_PIDFD, watch.as_raw_fd()),
            Err(_) => (libc::P_PID, self.id()),
        };
        let id = libc::id_t::try_from(id).expect("a process id or a descriptor is positive");
        let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        let (waited, reported, code) = loop {
            // SAFETY: all-zero bytes are a valid `siginfo_t`, a local that `waitid` fills, and
            // `si_pid` reads the field that `waitid` sets to 0 where it has no report.
            let looked = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                let waited = libc::waitid(kind, id, &raw mut info, options);
                (waited, info.si_pid(), info.si_code)
            };
            let interrupted = io::Error::last_os_error().kind() == io::ErrorKind::Interrupted;
            if !(looked.0 == -1 && interrupted) {
                break looked;
            }
        };
        if waited == -1 {
            let error = io::Error::last_os_error();
            if self.watch.is_err() || error.raw_os_error() == Some(libc::ECHILD) {
                self.failed(error);
            } else {
                self.watch = Err(error);
            }
            return false;
        }
        reported != 0 && matches!(code, libc::CLD_EXITED | libc::CLD_KILLED | libc::CLD_DUMPED)
    }

    /// `reap` waits for the child, which [`Held::ended`] found ended, and returns its status. It
    /// retries interrupted waits. On any other wait error, `reap` stores the error in `lost` and
    /// returns `None`.
    fn reap(&mut self) -> Option<ExitStatus> {
        loop {
            let mut report = 0;
            // SAFETY: `waitpid` writes the report into a local of this frame, and `id` names this
            // thread's unreaped child.
            let reported = unsafe { libc::waitpid(self.id(), &raw mut report, 0) };
            if reported == -1 {
                self.failed(io::Error::last_os_error());
                if self.done {
                    return None;
                }
                continue;
            }
            let status = ExitStatus::from_raw(report);
            if status.code().is_some() || status.signal().is_some() {
                self.done = true;
                return Some(status);
            }
        }
    }

    /// `kill` rechecks the child's wait state with [`Held::ended`] before attempting `SIGKILL`,
    /// and once more by the child's id where the recheck through the pidfd put an error into
    /// `watch`.
    /// For an unreaped child, `kill` signals the original process group by its number, and the
    /// child itself through `watch`, or by the child's id where `watch` holds no pidfd. The
    /// child's own signal reaches it even if it changed groups. `kill` sends no signal and
    /// returns `None` when `done` is set after the recheck: the child was reaped, or a wait for
    /// it failed. While this thread is the child's one waiter, a leader that the recheck read
    /// unreaped keeps its group's number, so the group's signal reaches the group the child led.
    fn kill(&mut self) -> Option<Sent> {
        let watched = self.watch.is_ok();
        let _ = self.ended();
        if watched && self.watch.is_err() {
            let _ = self.ended();
        }
        if self.done {
            return None;
        }
        let id = self.id();
        let send = |target: libc::pid_t| {
            // SAFETY: `kill` receives a process or group id and a signal number by value. The
            // recheck found the child unreaped and SIGCHLD was waitable at the start, so the id
            // names this child, and its negation the group the child led, while this thread is
            // the child's one waiter.
            match unsafe { libc::kill(target, libc::SIGKILL) } {
                0 => Ok(()),
                _ => Err(io::Error::last_os_error()),
            }
        };
        let through = |watch: &OwnedFd| {
            let (call, none) = (
                libc::SYS_pidfd_send_signal,
                std::ptr::null::<libc::siginfo_t>(),
            );
            // SAFETY: `pidfd_send_signal` receives the descriptor, the signal number, a null
            // `siginfo_t` pointer and the flags word by value.
            match unsafe { libc::syscall(call, watch.as_raw_fd(), libc::SIGKILL, none, 0) } {
                0 => Ok(()),
                _ => Err(io::Error::last_os_error()),
            }
        };
        Some(Sent {
            group: send(-id),
            child: self.watch.as_ref().map_or_else(|_| send(id), through),
        })
    }

    /// If `done` is set on entry, `reaped_within` takes `lost` and returns `Err(error)` or
    /// `Ok(None)`. Otherwise it polls `waitpid`. It retries `EINTR` immediately, returns other
    /// wait errors, and returns `Ok(Some(status))` for an exit or fatal signal. After a successful
    /// poll without a terminal status, it returns `Ok(None)` if elapsed time is at least `limit`;
    /// otherwise it sleeps for [`PAUSE`]. Every return leaves `done` set.
    fn reaped_within(&mut self, limit: Duration) -> io::Result<Option<ExitStatus>> {
        let begun = Instant::now();
        while !self.done {
            let mut report = 0;
            // SAFETY: `waitpid` writes the report into a local of this frame, and `id` names this
            // thread's unreaped child.
            let reported = unsafe { libc::waitpid(self.id(), &raw mut report, libc::WNOHANG) };
            let status = ExitStatus::from_raw(report);
            if reported == -1 {
                self.failed(io::Error::last_os_error());
            } else if reported != 0 && (status.code().is_some() || status.signal().is_some()) {
                self.done = true;
                return Ok(Some(status));
            } else if begun.elapsed() >= limit {
                self.done = true;
            } else {
                std::thread::sleep(PAUSE);
            }
        }
        self.lost.take().map_or(Ok(None), Err)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if self.kill().is_some() {
            let _ = self.reaped_within(REAP);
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

/// `nonblocking` adds `O_NONBLOCK` to the status flags of `stream`'s open file description.
pub(crate) fn nonblocking(stream: &impl AsRawFd) -> io::Result<()> {
    let descriptor = stream.as_raw_fd();
    // SAFETY: `F_GETFL` requires only the descriptor; `F_SETFL` also takes integer flags. Each
    // call touches no memory of this process.
    let set = unsafe {
        let flags = libc::fcntl(descriptor, libc::F_GETFL);
        flags != -1 && libc::fcntl(descriptor, libc::F_SETFL, flags | libc::O_NONBLOCK) != -1
    };
    if set {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

impl Streams {
    fn ended(&self) -> bool {
        self.out.is_none() && self.err.is_none()
    }

    /// `nonblocking` sets `O_NONBLOCK` on this process's end of each stream. The child's ends are
    /// other open file descriptions and keep their flags.
    fn nonblocking(&self) -> io::Result<()> {
        self.out.as_ref().map_or(Ok(()), nonblocking)?;
        self.err.as_ref().map_or(Ok(()), nonblocking)
    }

    /// `read` polls the open streams, for up to `pause` in its first round and without waiting in
    /// each later one, and reads once from each stream a poll reports. It returns after a poll
    /// that reports neither stream, after [`ROUNDS`] polls, or once both streams have ended;
    /// where both had ended at the call it sleeps for `pause` first.
    ///
    /// # Errors
    ///
    /// `read` propagates poll errors except `Interrupted` and read errors except `Interrupted`
    /// and `WouldBlock`.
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
/// where the read returned 0 bytes. A read that fails with `EINTR` or `EAGAIN` changes neither.
pub(crate) fn read_once(stream: &mut Option<impl Read>, bytes: &mut Vec<u8>) -> io::Result<()> {
    let Some(open) = stream else {
        return Ok(());
    };
    let mut chunk = [0; 8192];
    match open.read(&mut chunk) {
        Ok(0) => *stream = None,
        Ok(count) => bytes.extend_from_slice(&chunk[..count]),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
            ) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

/// `group` and `child` report separate `SIGKILL` attempts against the child's original process
/// group and the child itself.
pub(crate) struct Sent {
    pub(crate) group: io::Result<()>,
    pub(crate) child: io::Result<()>,
}

/// `killed` is `None` when `done` is true after the recheck of [`Held::kill`]; otherwise it holds
/// the [`Sent`] results. `reaped` is `Ok(Some(status))` when [`Held::reaped_within`] obtains the
/// child's exit status, `Ok(None)` when [`REAP`] expires before the wait yields a status, and
/// the error of a failed wait.
pub(crate) struct Cleanup {
    pub(crate) killed: Option<Sent>,
    pub(crate) reaped: io::Result<Option<ExitStatus>>,
}

impl fmt::Display for Cleanup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.killed {
            None => write!(f, "no signal was sent")?,
            Some(sent) => {
                match &sent.group {
                    Ok(()) => write!(f, "its group got SIGKILL")?,
                    Err(error) => write!(f, "the SIGKILL to its group failed ({error})")?,
                }
                match &sent.child {
                    Ok(()) if sent.group.is_ok() => {}
                    Ok(()) => write!(f, ", the child got SIGKILL")?,
                    Err(error) => write!(f, ", the SIGKILL to the child failed ({error})")?,
                }
            }
        }
        match &self.reaped {
            Ok(Some(status)) => write!(f, ", and the child was reaped: {status}"),
            Ok(None) => write!(f, ", and the child stood unreaped after {REAP:?}"),
            Err(error) => write!(f, ", and the wait for the child failed: {error}"),
        }
    }
}
